//! [Réseau QN-7] Câblage Bevy du mouvement -- suite de `net::world::movement`
//! (payload/paquet, déjà fait) : ici, la ressource qui garde une connexion
//! monde active (`WorldConnection`), le drain des `WorldEvent` (`WorldStatus`,
//! un statut affiché, et les `ObjectUpdate` des *autres* entités mis de
//! côté dans `PendingObjectUpdates` pour `net_entities::
//! apply_object_updates_system`, voir tickets/TSK-079.md) et l'envoi
//! périodique de la position du joueur local, lue depuis l'`Avatar`
//! (mode Follow) ou la caméra elle-même (mode Fps) selon le mode courant.
//! Le mode Orbit n'a pas de notion de "joueur qui marche", mais renvoie
//! quand même la dernière position connue en boucle (TSK-107/TSK-108) : sans
//! aucun paquet de mouvement sortant, le serveur AzerothCore ne réévalue
//! jamais la visibilité de grille au-delà du snapshot de login, et les
//! créatures qui finissent de charger juste après n'arrivent jamais.

use bevy::prelude::*;

use crate::camera_follow::Avatar;
pub use crate::net_shared::{LocalPlayerGuid, PlayerWorldPos, WorldConnection, WorldStatus, WorldStatusRes};

use crate::coords::to_world;
use crate::menu::SpawnConfig;
use quest3d_net::world::movement::{drapeaux, MovementInfo, Saut};
use quest3d_net::world::{self, WorldCommand, WorldEvent};
use crate::net_entities::{
    GossipUiEvent, NameCache, PendingCombatEvents, PendingGossipEvents, PendingInventoryErrors,
    PendingObjectUpdates, QuestLog, QuestgiverStatuses,
};
use crate::tiles::WorldOrigin;
use crate::{AppState, CameraMode};




/// Lance la connexion monde en tâche de fond (le handshake lui-même est
/// déjà asynchrone côté `net::world::spawn`) et la range dans la ressource
/// -- appelé depuis le bouton "Rejoindre" de `connection.rs` une fois
/// authentifié.
pub fn connect_world(
    world_conn: &WorldConnection,
    host: String,
    port: u16,
    username: String,
    session_key: Vec<u8>,
    realm_id: u32,
) {
    // TSK-991 : la session 2 de l'ecran partage rejoint le meme royaume (AzerothCore a plusieurs royaumes).
    crate::sessions::noter_le_royaume_principal(realm_id, &host, port);
    let handle = world::spawn(host, port, username, session_key, realm_id);
    *world_conn.handle.lock().unwrap() = Some(handle);
}



/// TSK-145 -- dernier résultat de `CMSG_CHAR_CREATE` (`WorldEvent::
/// CharCreateResult`), affiché par l'écran de création (`connection.rs`).
/// Ressource séparée de `WorldStatus` : la création peut échouer (nom pris,
/// etc.) sans quitter `SelectingCharacter`, donc pas un état de `WorldStatus`.
#[derive(Resource, Default)]
pub struct CharCreateStatusRes(pub Option<world::CharCreateResult>);

/// TSK-418 -- dernier résultat de `CMSG_CHAR_DELETE` (`WorldEvent::
/// CharDeleteResult`), affiché par l'écran de sélection (`connection.rs`).
#[derive(Resource, Default)]
pub struct CharDeleteStatusRes(pub Option<world::CharDeleteResult>);

/// TSK-998 : dernier resultat d'un service de personnage (selection) ou des noms declines (en jeu).
#[derive(Resource, Default)]
pub struct ServicePersonnageRes(pub Option<quest3d_net::world::personnage::EvenementPersonnage>);

/// Position réelle renvoyée par SMSG_LOGIN_VERIFY_WORLD (`WorldEvent::
/// Connected.entry`), consommée par `main::sync_login_position_system` pour
/// repositionner la scène dessus. Jusqu'ici cette position n'était utilisée
/// nulle part : l'avatar/caméra démarraient sur le point choisi dans le
/// menu (`SpawnConfig`), sans aucun lien avec la vraie position du
/// personnage côté serveur -- le premier `MSG_MOVE_HEARTBEAT` envoyé
/// "téléportait" donc le joueur vers un point arbitraire, expliquant que
/// les créatures proches de la vraie position de login n'étaient jamais
/// reçues (TSK-108).
///
/// Ressource plutôt qu'`Event` : la connexion (bouton "Rejoindre") peut
/// aboutir alors qu'on est encore dans le menu principal, avant même
/// d'entrer en jeu (`AppState::InGame`) -- un `Event` (2 frames de durée
/// de vie par défaut) serait perdu avant que `sync_login_position_system`
/// (qui ne tourne qu'en `InGame`) ait la moindre chance de le lire.
/// `applied` évite de réappliquer à chaque frame une fois fait.
#[derive(Resource, Default)]
pub struct ServerLoginPos {
    pub pos: Option<(f32, f32, f32)>,
    /// TSK-760 : orientation serveur (radians) fournie par `SMSG_NEW_WORLD`.
    pub orientation: Option<f32>,
    pub applied: bool,
    /// TSK-958 : derniere position rejouee (x, y, z, orientation serveur), consommee par `replay.rs`.
    pub rejouee: Option<(f32, f32, f32, f32)>,
}

/// TSK-124 -- race/genre du personnage local, extraits de `CharacterSummary`
/// (déjà parsés du wire mais jusqu'ici jetés) au moment de `WorldEvent::
/// TSK-124 / TSK-169 / TSK-347 -- informations d'identité, apparence et personnalisation du joueur local
#[derive(Resource, Clone, Debug)]
pub struct LocalPlayerAppearance {
    pub race: u8,
    pub class: u8,
    pub gender: u8,
    pub skin: u8,
    pub face: u8,
    pub hair_style: u8,
    pub hair_color: u8,
    pub facial_hair: u8,
    pub name: String,
    pub initial_equipment: [(u32, u8); 23],
}

impl Default for LocalPlayerAppearance {
    fn default() -> Self {
        Self {
            race: 1,
            class: 1,
            gender: 0,
            skin: 0,
            face: 0,
            hair_style: 0,
            hair_color: 0,
            facial_hair: 0,
            name: "Héros inconnu".to_string(),
            initial_equipment: [(0, 0); 23],
        }
    }
}



/// Draine les `WorldEvent` reçus depuis le thread réseau vers le statut
use bevy::ecs::system::SystemParam;

/// TSK-989 suite 2 : `GAMEOBJECT_TYPE_TEXT` (livre, pancarte) : `Data0` page, `Data1` support.
const GAMEOBJECT_TYPE_TEXT: u32 = 9;

#[derive(SystemParam)]
pub struct GameplayEventsParams<'w> {
    /// TSK-919 : projection recue, a appliquer par `follow_camera_system`.
    pub projection_en_attente: Option<ResMut<'w, ProjectionEnAttente>>,
    /// Archives du client : dossier de carte des instances a tuiles ADT (`Map.dbc`, TSK-823).
    pub cache_m2: Option<Res<'w, crate::m2_loader::M2ModelCache>>,
    pub combat_pending: ResMut<'w, PendingCombatEvents>,
    /// TSK-760 C01 -- entités détruites sur mort, retirées après l'effet de mort.
    pub morts_detruits: ResMut<'w, crate::net_entities::MortsDetruits>,
    pub gossip_pending: ResMut<'w, PendingGossipEvents>,
    pub loot_pending: ResMut<'w, crate::loot_ui::PendingLootEvents>,
    /// TSK-688 -- pages de livre et refus de lecture, pour `livre_lua`.
    pub livre_pending: ResMut<'w, crate::livre_lua::LivreHote>,
    pub spellbook: ResMut<'w, crate::spell_ui::Spellbook>,
    pub trainer_state: ResMut<'w, crate::spell_ui::TrainerWindowState>,
    /// TSK-757 -- gabarits d'objets de jeu (noeuds de recolte).
    pub gabarits_objets: ResMut<'w, crate::noeuds_recolte::GabaritsObjets>,
    pub vendor_state: ResMut<'w, crate::vendor_ui::VendorWindowState>,
    pub mail_state: ResMut<'w, crate::mail_ui::MailWindowState>,
    pub bank_state: ResMut<'w, crate::bank_ui::BankWindowState>,
    pub guild_bank_state: ResMut<'w, crate::bank_ui::GuildBankWindowState>,
    pub combat_log: ResMut<'w, crate::net_entities::CombatLog>,
    /// TSK-921 -- proposition de resurrection en attente de la boite FrameXML.
    pub resurrection: ResMut<'w, crate::resurrect::ResurrectionProposee>,
    pub world_db: Option<Res<'w, crate::world_db::WorldDatabase>>,
    pub weather: Option<ResMut<'w, crate::sky::WeatherState>>,
    pub factions: Option<Res<'w, crate::factions::FactionIndex>>,
    /// TSK-1300 : monnaies Cata (identifiant -> quantite).
    pub monnaies_cata: Option<ResMut<'w, crate::hud_cata::MonnaiesCata>>,
    /// TSK-760 : recharges initiales de `SMSG_INITIAL_SPELLS`.
    pub recharges: Option<ResMut<'w, crate::spell_mechanics::SpellCooldowns>>,
    pub game_time: Option<ResMut<'w, crate::sky::GameTimeState>>,
    pub chat_log: Option<ResMut<'w, crate::chat_ui::ChatLog>>,
    pub chat_bubbles: Option<ResMut<'w, crate::chat_ui::ChatBubbles>>,
    pub server_speeds: Option<ResMut<'w, crate::settings::VitessesServeur>>,
    pub unit_speeds: Option<ResMut<'w, crate::settings::VitessesDesUnites>>,
    pub unit_states: Option<ResMut<'w, crate::settings::EtatsDesUnites>>,
    pub player_control: Option<ResMut<'w, crate::settings::ControleDuJoueur>>,
    /// TSK-941 : l'avatar passager d'un vehicule.
    pub avatar_vehicule: Option<ResMut<'w, crate::vehicules::AvatarSurVehicule>>,
    /// TSK-951 : messages d'information et d'erreur du client, titres de quete.
    pub infos_ui: Option<ResMut<'w, crate::echecs_de_sort::InfosUi>>,
    pub erreurs_ui: Option<ResMut<'w, crate::echecs_de_sort::ErreursUi>>,
    pub quest_titles: Option<Res<'w, crate::net_entities::QuestTitles>>,
    /// TSK-942 : sons, musique et lumiere demandes par le serveur ; textes d'emote.
    pub ambiance_serveur: Option<ResMut<'w, crate::ambiance_serveur::AmbianceDuServeur>>,
    /// TSK-989 : animations des objets de jeu et degats des batiments.
    pub gameobjects: Option<ResMut<'w, crate::gameobjects_animes::EvenementsDeGameobject>>,
    /// TSK-990 : qui voit quelle entite, pour l'arbitrage entre sessions.
    pub possession: ResMut<'w, crate::sessions::Possession>,
    pub textes_d_emotes: Option<Res<'w, crate::ambiance_serveur::TextesDEmotes>>,
    pub player_auras: Option<ResMut<'w, crate::auras::PlayerAuras>>,
    pub auras_des_unites: Option<ResMut<'w, crate::auras::AurasDesUnites>>,
    pub textes_des_pnj: Option<ResMut<'w, crate::dialogue_lua::TextesDesPnj>>,
    pub fiches_de_quete: Option<ResMut<'w, crate::journal_lua::FichesDeQuete>>,
    /// TSK-744 : quêtes complétées par le joueur (AzerothCore 0x500/0x501).
    pub completed_quests: Option<ResMut<'w, crate::quest_tracker::CompletedQuests>>,
    pub reponses_de_courrier: Option<ResMut<'w, crate::courrier_lua::ReponsesDeCourrier>>,
    pub infos_lfg: Option<ResMut<'w, crate::donjons_lfg::InfosLfgRecues>>,
    pub cycle_lfg: Option<ResMut<'w, crate::donjons_lfg::EvenementsLfgRecus>>,
    pub guilde: Option<ResMut<'w, crate::guilde::EvenementsGuilde>>,
    /// TSK-984 lot A : voix des PNJ a l'ouverture et a la fermeture d'un dialogue, sons d'emote.
    pub apparences: Option<ResMut<'w, crate::ambiance_sonore::ApparencesDesUnites>>,
    pub sons: MessageWriter<'w, crate::sound_system::SoundEvent>,
    /// TSK-984 lot V : film demande par le serveur (`SMSG_TRIGGER_MOVIE`).
    pub demande_de_film: Option<ResMut<'w, crate::movie_player::DemandeDeFilm>>,
    pub calendrier: Option<ResMut<'w, crate::guilde::EvenementsCalendrier>>,
    pub hauts_faits: Option<ResMut<'w, crate::guilde::EvenementsHautsFaits>>,
    pub player_stats: Option<ResMut<'w, crate::net_entities::PlayerStats>>,
    pub breath: Option<ResMut<'w, crate::water::PlayerBreathState>>,
    /// TSK-503 : état réseau des canalisations en cours (MSG_CHANNEL_START/UPDATE).
    pub active_channels: Option<ResMut<'w, crate::spell_mechanics::ActiveChannels>>,
    /// TSK-628 : standings de réputation, indexés par `ReputationListID`.
    pub reputations: ResMut<'w, crate::factions::PlayerReputations>,
    /// TSK-645 : talents appris et points libres, tels que le serveur les
    /// annonce (`SMSG_TALENTS_INFO`).
    pub talents: Option<ResMut<'w, crate::talent_catalog::PlayerTalents>>,
    /// Evenements des familles Echange/Inspection/JcJ/HV/Vol, que
    /// `familles_reseau` porte jusqu'au Lua (ils etaient jetes ici).
    pub familles: Option<ResMut<'w, crate::familles_reseau::EvenementsDesFamilles>>,
    /// TSK-995 : secousse de camera.
    pub secousse: Option<ResMut<'w, crate::camera_follow::SecousseDeCamera>>,
    /// TSK-995 suite 2 : etats diffuses et projections des autres unites.
    pub etats_distants: Option<ResMut<'w, crate::net_entities::EtatsVisuelsDistants>>,
    /// TSK-997 : tir automatique, pour le minuteur a distance remis.
    pub tir_auto: Option<ResMut<'w, crate::spell_mechanics::TirAutomatique>>,
    /// TSK-658 : amis, ignores, recherche « Qui ».
    pub sociaux: Option<ResMut<'w, crate::social::EvenementsSociaux>>,
    /// TSK-998 : resultat d'un service de personnage ou des noms declines.
    pub service_personnage: Option<ResMut<'w, ServicePersonnageRes>>,
}

fn familles(gameplay: &mut GameplayEventsParams, evenement: crate::familles_reseau::EvenementFamille) {
    if let Some(file) = gameplay.familles.as_mut() {
        file.0.push(evenement);
    }
}

/// affiché (`Connected`/`ConnectFailed`/`Disconnected`) et met de côté les
/// `Object(update)` (spawn/mouvement des *autres* entités) dans
/// `PendingObjectUpdates` -- appliqués à l'ECS par
/// `net_entities::apply_object_updates_system`, voir tickets/TSK-079.md.
///
/// ATTENTION DEADLOCK (TSK-736 / TSK-744) :
/// Cette fonction maintient le verrou `world_conn.handle.lock()` pendant toute sa boucle.
/// Le Mutex n'étant PAS réentrant, il est STRICTEMENT INTERDIT d'appeler `world_conn.send(...)`
/// à l'intérieur de `world_events_system` (cela bloquerait l'ensemble de l'ECS sur lui-même).
/// Pour envoyer une commande réseau ici, TOUJOURS utiliser `let _ = handle.commands_tx.send(...)`.
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn world_events_system(
    world_conn: Res<WorldConnection>,
    mut status: ResMut<WorldStatusRes>,
    mut pending: ResMut<PendingObjectUpdates>,
    mut gameplay: GameplayEventsParams,
    mut questgiver_statuses: ResMut<QuestgiverStatuses>,
    mut quest_log: ResMut<QuestLog>,
    mut name_cache: ResMut<NameCache>,
    mut appearance: ResMut<LocalPlayerAppearance>,
    mut local_guid: ResMut<LocalPlayerGuid>,
    mut login_pos: ResMut<ServerLoginPos>,
    mut spawn_config: ResMut<SpawnConfig>,
    mut next_state: ResMut<NextState<AppState>>,
    mut char_create: ResMut<CharCreateStatusRes>,
    mut char_delete: ResMut<CharDeleteStatusRes>,
    mut inventory_errors: ResMut<PendingInventoryErrors>,
    mut role_icons: ResMut<crate::role_icons::RoleIconState>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("world_events_system");
    if let Some(index) = gameplay.factions.as_deref() {
        if gameplay.reputations.ranger_par_identifiant(index) {
            info!("[Réputation] liste 4.4 rangée : {} cases", gameplay.reputations.standings.len());
        }
    }
    let Ok(guard) = world_conn.handle.lock() else {
        return;
    };
    let Some(handle) = guard.as_ref() else {
        return;
    };
    let mut sorti_du_monde = false;
    // TSK-779 : les messages dont on attendait le nom de l'emetteur repassent
    // d'abord, puis ceux qui ont trop attendu partent avec leur nom de secours.
    {
        let nc = &mut *name_cache;
        for (m, restant) in nc.chat_en_attente.iter_mut() {
            *restant = restant.saturating_sub(1);
            if *restant == 0 {
                nc.noms_abandonnes.insert(m.sender_guid);
            }
        }
        let (prets, attente): (Vec<_>, Vec<_>) = std::mem::take(&mut nc.chat_en_attente)
            .into_iter()
            .partition(|(m, r)| *r == 0 || nc.players.contains_key(&m.sender_guid));
        nc.chat_en_attente = attente;
        nc.chat_a_rejouer.extend(prets.into_iter().map(|(m, _)| m));
    }
    loop {
        let event = if let Some(m) = name_cache.chat_a_rejouer.pop() {
            WorldEvent::ChatMessage(m)
        } else if let Ok(e) = handle.events_rx.try_recv() {
            e
        } else {
            break;
        };
        status.0 = match event {
            WorldEvent::LogoutResponse { result, instant } => {
                info!("[monde] SMSG_LOGOUT_RESPONSE : resultat {result}, immediat {instant}");
                continue;
            }
            // TSK-550 : le personnage a quitte le monde. Retour a l'avant-jeu ;
            // la session d'authentification reste valable, l'ecran des
            // personnages rejoint le royaume sans redemander le mot de passe.
            WorldEvent::LogoutComplete => {
                info!("[monde] SMSG_LOGOUT_COMPLETE : retour a la selection des personnages");
                sorti_du_monde = true;
                break;
            }
            // TSK-811 : talents et auras qui changent le coût des sorts. Rien ne change
            // l'état de connexion ; le total par bit va dans `PlayerStats`, que la
            // synchronisation Lua recopie.
            // TSK-813 : minuterie du souffle du serveur.
            WorldEvent::MirrorTimer(m) => {
                if let Some(breath) = gameplay.breath.as_mut() {
                    crate::water::appliquer_minuterie(breath, m);
                }
                // TSK-679 : et vers `MirrorTimer.xml` (souffle, fatigue, feu).
                familles(&mut gameplay, crate::familles_reseau::EvenementFamille::Minuterie(m));
                continue;
            }
            WorldEvent::SpellModifier(m) => {
                if let Some(stats) = gameplay.player_stats.as_mut() {
                    stats.couts.enregistrer_talent(m.flat, m.op, m.bit, m.value);
                }
                continue;
            }
            WorldEvent::Characters(characters) => WorldStatus::SelectingCharacter(characters),
            WorldEvent::Connected { entry, player_guid, characters } => {
                local_guid.0 = player_guid;
                info!(
                    "monde -- guid=0x{player_guid:X} map={} pos=({:.1},{:.1},{:.1})",
                    entry.map_id, entry.x, entry.y, entry.z
                );
                crate::smsg_log::log_smsg(&format!(
                    "CONNECTED guid=0x{player_guid:X} map={} pos=({:.1},{:.1},{:.1})",
                    entry.map_id, entry.x, entry.y, entry.z
                ));
                // TSK-124 -- l'avatar était toujours humain mâle, sans
                // lien avec le vrai personnage choisi (race/genre déjà
                // reçus via SMSG_CHAR_ENUM mais jusqu'ici jetés).
                if let Some(chosen) = characters.iter().find(|c| c.guid == player_guid) {
                    *appearance = LocalPlayerAppearance {
                        race: chosen.race,
                        class: chosen.class,
                        gender: chosen.gender,
                        skin: chosen.skin,
                        face: chosen.face,
                        hair_style: chosen.hair_style,
                        hair_color: chosen.hair_color,
                        facial_hair: chosen.facial_hair,
                        name: chosen.name.clone(),
                        initial_equipment: chosen.equipment,
                    };
                    // TSK-468 : `init_default_class_spells` existait déjà (testée
                    // unitairement) mais n'était appelée nulle part -- la barre
                    // d'action ne recevait donc que les sorts arrivant via
                    // `SMSG_LEARNED_SPELL` (`learn_spell`/`add_to_first_free_slot`),
                    // dans l'ordre d'arrivée serveur, sans lien avec la classe
                    // (langues, premiers soins, monte...), rendant les vrais sorts
                    // d'attaque introuvables. On pose maintenant les emplacements
                    // 0..4 (attaque auto + 3 sorts de classe) dès la connexion.
                    crate::spell_ui::init_default_class_spells(&mut gameplay.spellbook, chosen.class);
                }
                // Jusqu'ici seul le bouton "Lancer" du menu hors-ligne
                // (`menu.rs`) faisait entrer en `AppState::InGame` -- une
                // fois connecté au monde, rien ne quittait l'écran de
                // connexion ("écran gris" signalé par l'utilisateur, TSK-115
                // suite). Ce continent doit aussi être le bon *avant*
                // d'entrer en jeu : `tiles.rs` lit `spawn_config.continent`
                // en continu pour savoir quel dossier de données streamer.
                if let Some(dir) = continent_dir_for_map_id(entry.map_id) {
                    spawn_config.continent = dir;
                } else if let Some(dir) = gameplay.cache_m2.as_ref().and_then(|c| c.mpq_set.as_ref()).and_then(|m| dossier_d_instance_a_tuiles(m, entry.map_id)) {
                    // TSK-1353 : comme au changement de carte (TSK-823), une connexion sur une carte d'instance a tuiles
                    // (Gilneas, carte 654) streame son dossier ; sinon le continent precedent restait (Kalimdor).
                    info!("TSK-1353: connexion sur la carte {} -> dossier de tuiles {dir}", entry.map_id);
                    spawn_config.continent = dir;
                }
                let (tile_x, tile_y) = crate::coords::world_to_tile(entry.x, entry.y);
                spawn_config.tile_x = tile_x;
                spawn_config.tile_y = tile_y;
                let (ox, oy) = crate::coords::tile_center_world(tile_x, tile_y);
                let scene_pos = crate::coords::to_scene(entry.x, entry.y, entry.z, ox, oy);
                spawn_config.offset_x = scene_pos.x;
                spawn_config.offset_z = scene_pos.z;

                // TSK-744 : Récupération de l'historique des quêtes terminées auprès du serveur.
                // Envoi par `handle` : `world_conn.send` reprendrait le verrou déjà tenu
                // par cette boucle (Mutex non réentrant) et bloquerait le jeu à l'entrée en monde.
                let _ = handle.commands_tx.send(WorldCommand::QueryQuestsCompleted);
                // TSK-955 : horodatages des donnees de compte, puis les macros (types 4 et 5).
                let _ = handle.commands_tx.send(WorldCommand::Service(quest3d_net::world::services::OrdreService::PretPourLesHorodatages));

                // DEC-040 : le monde se monte masque (`Loading`) avant `InGame`.
                next_state.set(AppState::Loading);
                login_pos.pos = Some((entry.x, entry.y, entry.z));
                login_pos.applied = false;
                WorldStatus::InWorld { player_guid, map_id: entry.map_id }
            }
            WorldEvent::ConnectFailed(e) => WorldStatus::ConnectFailed(e),
            WorldEvent::Disconnected(e) => WorldStatus::Disconnected(e),
            WorldEvent::Object(update) => {
                // TSK-990 : la session principale est la session 0 de l'arbitrage.
                if let Some(u) = crate::sessions::arbitrer(0, *update, &mut gameplay.possession) {
                    pending.0.push_back(u);
                }
                continue;
            }
            WorldEvent::Combat(event) => {
                gameplay.combat_pending.0.push_back(*event);
                continue;
            }
            WorldEvent::Gossip(msg) => {
                // TSK-984 lot A : le PNJ salue (`NPCSounds`), et saluera au revoir a la fermeture.
                if let Some(a) = gameplay.apparences.as_mut() {
                    if let Some(&d) = a.guids.get(&msg.npc_guid) {
                        a.dernier_pnj = Some(d);
                        gameplay.sons.write(crate::sound_system::SoundEvent::Voix { display_id: d, voix: crate::ambiance_sonore::VoixDeCreature::Salut });
                    }
                }
                gameplay.gossip_pending.0.push_back(GossipUiEvent::Gossip(msg));
                continue;
            }
            WorldEvent::GossipComplete => {
                if let Some(d) = gameplay.apparences.as_mut().and_then(|a| a.dernier_pnj.take()) {
                    gameplay.sons.write(crate::sound_system::SoundEvent::Voix { display_id: d, voix: crate::ambiance_sonore::VoixDeCreature::AuRevoir });
                }
                gameplay.gossip_pending.0.push_back(GossipUiEvent::Complete);
                continue;
            }
            WorldEvent::QuestDetails(details) => {
                gameplay.gossip_pending.0.push_back(GossipUiEvent::QuestDetails(*details));
                continue;
            }
            WorldEvent::QuestOfferReward(offer) => {
                gameplay.gossip_pending.0.push_back(GossipUiEvent::OfferReward(*offer));
                continue;
            }
            WorldEvent::QuestComplete { quest_id, xp, money, honor, bonus_talents, arena_points } => {
                info!("TSK-760: quête {quest_id} terminée (xp={xp}, argent={money}, honneur={honor}, talents={bonus_talents}, arène={arena_points})");
                quest_log.remove_by_quest_id(quest_id);
                if let Some(ref mut comp) = gameplay.completed_quests {
                    comp.quest_ids.insert(quest_id);
                }
                if let Some(ref mut fiches) = gameplay.fiches_de_quete {
                    if !fiches.fiches.contains_key(&quest_id) && fiches.demandees.insert(quest_id) {
                        let _ = handle.commands_tx.send(WorldCommand::QuestQuery { quest_id });
                    }
                }
                continue;
            }
            WorldEvent::QuestsCompleted(ids) => {
                info!("TSK-744: Quêtes complétées reçues du serveur ({} quêtes)", ids.len());
                if let Some(ref mut comp) = gameplay.completed_quests {
                    comp.quest_ids.extend(ids.iter().copied());
                    comp.initial_query_sent = true;
                }
                if let Some(ref mut fiches) = gameplay.fiches_de_quete {
                    for qid in &ids {
                        if !fiches.fiches.contains_key(qid) && fiches.demandees.insert(*qid) {
                            let _ = handle.commands_tx.send(WorldCommand::QuestQuery { quest_id: *qid });
                        }
                    }
                }
                continue;
            }
            WorldEvent::QuestInvalid { reason } => {
                gameplay.combat_log.push(
                    format!("Quête refusée par le serveur (motif {reason})"),
                    crate::net_entities::CombatLogKind::Info,
                );
                gameplay.gossip_pending.0.push_back(GossipUiEvent::Invalid);
                continue;
            }
            WorldEvent::QuestRequestItems(req) => {
                gameplay.gossip_pending.0.push_back(GossipUiEvent::RequestItems(req));
                continue;
            }
            WorldEvent::QuestQueryResponse(fiche) => {
                if let Some(ref mut fiches) = gameplay.fiches_de_quete {
                    fiches.fiches.insert(fiche.quest_id, *fiche);
                }
                continue;
            }
            WorldEvent::NpcText { text_id, masculin, feminin } => {
                if let Some(ref mut textes) = gameplay.textes_des_pnj {
                    textes.0.insert(text_id, (masculin, feminin));
                }
                continue;
            }
            WorldEvent::QuestgiverStatus { npc_guid, status } => {
                questgiver_statuses.0.insert(npc_guid, status);
                continue;
            }
            WorldEvent::PlayerName { guid, name } => {
                name_cache.players.insert(guid, name);
                continue;
            }
            WorldEvent::PlayerClasse { guid, classe } => {
                name_cache.classes_joueurs.insert(guid, classe);
                continue;
            }
            WorldEvent::PlayerIdentite { guid, race, sexe } => {
                name_cache.identites_joueurs.insert(guid, (race, sexe));
                continue;
            }
            WorldEvent::CreatureName { entry, name } => {
                name_cache.creatures.insert(entry, name);
                continue;
            }
            WorldEvent::GameObjectInfo(info) => {
                gameplay.gabarits_objets.par_entree.insert(info.entry, *info);
                continue;
            }
            WorldEvent::ItemInfo(info) => {
                ranger_la_fiche_d_objet(&mut name_cache, *info, gameplay.world_db.as_deref());
                continue;
            }
            WorldEvent::Loot(loot) => {
                gameplay.loot_pending.0.push_back(crate::loot_ui::LootUiEvent::Open(loot));
                continue;
            }
            WorldEvent::PageDeTexte(page) => {
                gameplay.livre_pending.evenements.push_back(crate::livre_lua::EvenementLivre::Page(page));
                continue;
            }
            WorldEvent::TexteDObjet(texte) => {
                gameplay.livre_pending.evenements.push_back(crate::livre_lua::EvenementLivre::Lettre(texte));
                continue;
            }
            WorldEvent::LectureRefusee(guid) => {
                gameplay.livre_pending.evenements.push_back(crate::livre_lua::EvenementLivre::Refusee(guid));
                continue;
            }
            WorldEvent::LectureAcceptee(guid) => {
                info!("[livre] SMSG_READ_ITEM_OK guid=0x{guid:016X}");
                continue;
            }
            WorldEvent::LootRemoved(slot) => {
                gameplay.loot_pending.0.push_back(crate::loot_ui::LootUiEvent::Removed(slot));
                continue;
            }
            WorldEvent::InitialFactions(standings) => {
                info!(
                    "[Réputation] {} factions reçues à l'entrée en jeu",
                    standings.len()
                );
                gameplay.reputations.standings = standings;
                continue;
            }
            // TSK-1297 : liste 4.4 par identifiant, rangee par `ReputationListID` (`Faction`) comme en 3.3.5.
            // TSK-1297 : liste 4.4 par identifiant, rangee par `ReputationListID` des que `FactionIndex` est la.
            WorldEvent::FactionsParIdentifiant(liste) => {
                gameplay.reputations.en_attente_4_4 = liste;
                if let Some(index) = gameplay.factions.as_deref() {
                    gameplay.reputations.ranger_par_identifiant(index);
                }
                continue;
            }
            WorldEvent::FactionStandings(standings) => {
                for (rep_list_id, standing) in standings {
                    gameplay.reputations.set_standing(rep_list_id, standing);
                }
                continue;
            }
            WorldEvent::FactionVisible { rep_list_id, visible } => {
                gameplay.reputations.set_flag(
                    rep_list_id,
                    quest3d_net::world::factions::FACTION_FLAG_VISIBLE,
                    visible,
                );
                continue;
            }
            WorldEvent::FactionAtWar { rep_list_id, at_war } => {
                gameplay.reputations.set_flag(
                    rep_list_id,
                    quest3d_net::world::factions::FACTION_FLAG_AT_WAR,
                    at_war,
                );
                continue;
            }
            WorldEvent::ProposeRemiseAZero { npc_guid, cout } => {
                info!("[Talents] remise a zero proposee par 0x{npc_guid:X} : {cout} cuivre");
                name_cache.remise_a_zero_en_attente = Some((npc_guid, cout));
                continue;
            }
            WorldEvent::TalentsFamilier(info) => {
                info!("[Talents] familier : {} talents, {} points libres", info.talents.len(), info.unspent_points);
                if let Some(talents) = gameplay.talents.as_mut() {
                    talents.familier_points = info.unspent_points;
                    talents.familier_rangs = info.talents.iter().copied().collect();
                }
                continue;
            }
            WorldEvent::TalentsInfo(info) => {
                if let Some(talents) = gameplay.talents.as_mut() {
                    talents.appliquer(&info);
                    info!(
                        "[Talents] {} talents appris, {} points libres, groupe {}/{}",
                        talents.learned_ranks.len(),
                        talents.unspent_points,
                        talents.active_group,
                        talents.num_groups
                    );
                }
                continue;
            }
            WorldEvent::InitialSpells(spells) => {
                // TSK-1134 : la liste complete des sorts du personnage ; ceux du personnage precedent
                // (meme client, apres une deconnexion) ne restent pas (barre des formes, grimoire).
                gameplay.spellbook.known_spells.clear();
                for &spell_id in &spells {
                    gameplay.spellbook.add_spell(spell_id);
                }
                continue;
            }
            WorldEvent::InitialSpellCooldowns(cooldowns) => {
                if let Some(ref mut recharges) = gameplay.recharges {
                    for c in cooldowns.iter().filter(|c| !c.est_infinie()) {
                        let ms = c.cooldown_ms.max(c.category_cooldown_ms);
                        if ms > 0 {
                            recharges.trigger_cooldown(c.spell_id, ms as f32 / 1000.0, false);
                        }
                    }
                }
                info!("TSK-760: {} recharge(s) de sort reçue(s) à la connexion", cooldowns.len());
                continue;
            }
            WorldEvent::SpellCooldown { guid, paires } => {
                // Les recharges d'un familier ne sont pas celles du joueur (Firebolt n'est pas un sort du joueur).
                if guid != 0 && gameplay.player_stats.as_ref().and_then(|s| s.familier_guid()) == Some(guid) {
                    if let Some(file) = gameplay.sociaux.as_mut() {
                        file.0.push(crate::social::EvenementSocial::RechargesFamilier(paires));
                    }
                    continue;
                }
                if let Some(ref mut recharges) = gameplay.recharges {
                    for (spell, ms) in paires {
                        if ms > 0 {
                            recharges.trigger_cooldown(spell, ms as f32 / 1000.0, false);
                        }
                    }
                }
                continue;
            }
            WorldEvent::CooldownCleared(spell) => {
                if let Some(ref mut recharges) = gameplay.recharges {
                    recharges.cooldowns.remove(&spell);
                }
                continue;
            }
            // TSK-984 lot C : recharges effacees ou modifiees par le serveur, rang de sort remplace.
            WorldEvent::RechargeEffacee { spell_id, guid } => {
                if guid == local_guid.0 || guid == 0 {
                    if let Some(ref mut recharges) = gameplay.recharges {
                        recharges.cooldowns.remove(&spell_id);
                    }
                }
                continue;
            }
            WorldEvent::RechargeModifiee { spell_id, guid, delta_ms } => {
                if guid == local_guid.0 || guid == 0 {
                    if let Some(ref mut recharges) = gameplay.recharges {
                        if let Some((restant, total)) = recharges.cooldowns.get_mut(&spell_id) {
                            *restant = (*restant + delta_ms as f32 / 1000.0).max(0.0);
                            *total = total.max(*restant);
                        }
                    }
                }
                continue;
            }
            WorldEvent::SortRemplace { ancien, nouveau } => {
                info!("[sorts] rang remplace : {ancien} -> {nouveau}");
                let livre = &mut gameplay.spellbook;
                let connu = livre.known_spells.contains(&ancien);
                livre.known_spells.retain(|&id| id != ancien);
                if !livre.known_spells.contains(&nouveau) {
                    livre.known_spells.push(nouveau);
                }
                for bar in &mut livre.bars {
                    for slot in &mut bar.slots {
                        if *slot == Some(crate::spell_ui::ActionSlot::Spell(ancien)) {
                            *slot = Some(crate::spell_ui::ActionSlot::Spell(nouveau));
                        }
                    }
                }
                if !connu {
                    livre.add_to_first_free_slot(crate::spell_ui::ActionSlot::Spell(nouveau));
                }
                let (name, icon, _, _) = crate::spell_ui::spell_info(nouveau);
                gameplay.combat_log.push(format!("✨ Nouveau rang : {icon} {name}"), crate::net_entities::CombatLogKind::SpellCast);
                continue;
            }
            WorldEvent::ObjectDestroyed { guid, on_death } => {
                crate::smsg_log::log_smsg(&format!("DESTROY_OBJECT guid=0x{guid:X} on_death={on_death}"));
                if on_death {
                    gameplay.morts_detruits.0.push(guid);
                }
                continue;
            }
            WorldEvent::CreatureTemplate(template) => {
                // TSK-760 : décodé complet ; aucun consommateur ne réclame encore ces champs.
                bevy::log::debug!("template créature {} ({}) rang={} famille={}", template.entry, template.name, template.rank, template.family);
                if template.family != 0 {
                    name_cache.creature_families.insert(template.entry, template.family);
                }
                continue;
            }
            WorldEvent::ActionButtons(buttons) => {
                let applied = gameplay.spellbook.apply_server_action_buttons(&buttons);
                info!(
                    "[ActionButtons] {} boutons reçus du serveur, {applied} sorts posés sur la barre principale",
                    buttons.len()
                );
                continue;
            }
            // TSK-741 : le serveur envoie la cinematique d'arrivee au premier
            // passage d'un personnage. Elle n'est pas encore rendue ; sans
            // reponse le serveur garderait la vue distante du joueur sur la
            // camera. On acquitte donc comme le fait WoWee : debut puis fin.
            WorldEvent::TriggerCinematic(sequence) => {
                // TSK-745 : jouee par `cinematique_system` (survol de la camera M2),
                // qui acquitte au debut puis a la fin.
                info!("[cinematique] sequence {sequence} demandee par le serveur");
                crate::cinematique::demander(sequence);
                continue;
            }
            WorldEvent::TriggerMovie(film) => {
                // TSK-984 lot V : `Movie.dbc` puis le lecteur ; sans lecteur possible, acquitte tout de suite.
                match gameplay.demande_de_film.as_mut() {
                    Some(d) => {
                        info!("[cinematique] film {film} demande par le serveur");
                        d.0 = Some(film);
                    }
                    None => {
                        warn!("[cinematique] film {film} demande par le serveur : lecteur absent, acquitte");
                        let _ = handle.commands_tx.send(WorldCommand::MovieCompleted);
                    }
                }
                continue;
            }
            WorldEvent::LearnedSpell(spell_id) => {
                // TSK-1176 : le sort appris quitte la liste du formateur ouverte (filtre par defaut du
                // client) ; reste affiche, il paraissait encore disponible et le serveur le refusait.
                crate::trainer_native::retirer_le_sort_appris(&mut gameplay.trainer_state, spell_id);
                if !gameplay.spellbook.known_spells.contains(&spell_id) {
                    // TSK-1128 : le client 3.3.5a ne pose pas un sort appris sur la barre ; la barre du serveur fait foi
                    // (sans elle, ancien comportement : premiere case libre). Un rang superieur remplace l'ancien
                    // (`grimoire::monter_les_rangs_sur_les_barres_system`).
                    if gameplay.spellbook.server_buttons_received {
                        gameplay.spellbook.add_spell(spell_id);
                    } else {
                        gameplay.spellbook.learn_spell(spell_id);
                    }
                    let (name, icon, _, _) = crate::spell_ui::spell_info(spell_id);
                    gameplay.combat_log.push(
                        format!("✨ Vous avez appris un nouveau sort : {icon} {name} !"),
                        crate::net_entities::CombatLogKind::SpellCast,
                    );
                }
                continue;
            }
            WorldEvent::RemovedSpell(spell_id) => {
                gameplay.spellbook.remove_spell(spell_id);
                continue;
            }
            WorldEvent::TrainerList(list) => {
                // TSK-758 : memorise le metier/la classe du maitre ; une reponse a notre sonde
                // silencieuse n'ouvre pas la fenetre d'entraineur.
                if role_icons.sur_liste(&list) {
                    continue;
                }
                gameplay.trainer_state.open = true;
                // Comme le filtre par defaut du client : les sorts deja connus (etat 2) sont caches.
                // Affiches, ils paraissaient disponibles et le serveur refusait (« Impossible d'apprendre »).
                gameplay.trainer_state.complete = Some(list.clone());
                let mut list = list;
                list.spells.retain(|s| s.usable_state != 2);
                gameplay.trainer_state.data = Some(list);
                continue;
            }
            WorldEvent::VendorList(list) => {
                gameplay.vendor_state.open = true;
                gameplay.vendor_state.data = Some(list);
                continue;
            }
            WorldEvent::ShowMailbox(mailbox_guid) => {
                gameplay.mail_state.open = true;
                gameplay.mail_state.mailbox_guid = mailbox_guid;
                gameplay.mail_state.data = None;
                if let Ok(guard) = world_conn.handle.lock() {
                    if let Some(handle) = guard.as_ref() {
                        let _ = handle.commands_tx.send(WorldCommand::GetMailList(mailbox_guid));
                    }
                }
                continue;
            }
            WorldEvent::MailList(list) => {
                gameplay.mail_state.data = Some(list);
                continue;
            }
            WorldEvent::SendMailResult { mail_id, action, error, equip_error, item_taken } => {
                info!("Courrier : courrier {mail_id}, action {action}, erreur {error}, erreur d'inventaire {equip_error:?}, objet pris {item_taken:?}");
                if let Some(ref mut reponses) = gameplay.reponses_de_courrier {
                    reponses.0.push((mail_id, action, error));
                }
                continue;
            }
            WorldEvent::LfgInfosJoueur(infos) => {
                info!(
                    "[lfd] SMSG_LFG_PLAYER_INFO : {} aleatoire(s) {:?}, {} verrou(s)",
                    infos.aleatoires.len(),
                    infos.aleatoires.iter().map(|a| a.donjon).collect::<Vec<_>>(),
                    infos.verrous.len()
                );
                if let Some(ref mut recues) = gameplay.infos_lfg {
                    recues.0.push(infos);
                }
                continue;
            }
            WorldEvent::Requete(e) => {
                info!("[requetes] {e:?}");
                familles(&mut gameplay, crate::familles_reseau::EvenementFamille::Requete(e));
                continue;
            }
            WorldEvent::Lfg(e) => {
                info!("[lfd] {e:?}");
                if let Some(ref mut recus) = gameplay.cycle_lfg {
                    recus.0.push(e);
                }
                continue;
            }
            WorldEvent::ShowBank(banker_guid) => {
                gameplay.bank_state.open = true;
                gameplay.bank_state.banker_guid = banker_guid;
                continue;
            }
            WorldEvent::BuyBankSlotResult(result) => {
                info!("Achat d'emplacement de banque : résultat serveur = {result}");
                continue;
            }
            WorldEvent::GuildBankList(list) => {
                gameplay.guild_bank_state.open = true;
                gameplay.guild_bank_state.merge_list(list);
                continue;
            }
            WorldEvent::CharCreateResult(result) => {
                // Un refus de creation n'etait visible nulle part : l'ecran de
                // connexion l'affiche, mais le harnais E2E, lui, attendait la
                // liste rafraichie jusqu'au timeout sans jamais dire pourquoi.
                if result != world::CharCreateResult::Success {
                    warn!("creation de personnage refusee par le serveur : {result:?}");
                }
                char_create.0 = Some(result);
                continue;
            }
            WorldEvent::CharDeleteResult(result) => {
                char_delete.0 = Some(result);
                continue;
            }
            WorldEvent::Personnage(e) => {
                // TSK-998 : en jeu, les noms declines poses se confirment au chat ; a la selection,
                // l'ecran de connexion lit le resultat.
                if let quest3d_net::world::personnage::EvenementPersonnage::NomsDeclinesPoses { resultat, .. } = &e {
                    if let Some(ref mut log) = gameplay.chat_log {
                        log.push_system(if *resultat == 0 { "Declinaisons du nom enregistrees." } else { "Declinaisons du nom refusees." });
                    }
                }
                if let Some(ref mut s) = gameplay.service_personnage {
                    s.0 = Some(e);
                }
                continue;
            }
            // TSK-1353 : phases Cata : les cartes visibles remplacent le terrain des tuiles qu'elles possedent.
            WorldEvent::PhasesCata { phases, cartes_visibles, phases_de_carte } => {
                let mpq = gameplay.cache_m2.as_ref().and_then(|c| c.mpq_set.clone());
                // `QUEST3D_SANS_PHASES=1` : terrain de base seul (comparaison).
                let sans = quest3d_plateforme::env::var("QUEST3D_SANS_PHASES").is_ok_and(|v| v.trim() == "1");
                let base = crate::adt_loader::nom_wdt_mpq(spawn_config.continent).to_string();
                let dossiers: Vec<(String, String)> = cartes_visibles
                    .iter()
                    .filter(|_| !sans)
                    .filter_map(|&c| mpq.as_deref().and_then(|m| crate::wdt_instance::dossier_de_la_carte(m, u32::from(c))))
                    .map(|d| (d, base.clone()))
                    .collect();
                let change = crate::phases_cata::definir_les_remplacements(dossiers.clone());
                info!("[phases] phases {phases:?}, cartes visibles {cartes_visibles:?} -> {dossiers:?}, carte du monde {phases_de_carte:?}{}", if change { " (terrain change)" } else { "" });
                continue;
            }
            WorldEvent::Weather { weather_type, grade, abrupt } => {
                if let Some(ref mut w) = gameplay.weather {
                    w.weather_type = crate::sky::type_depuis_etat_du_serveur(weather_type);
                    w.target_grade = grade;
                    // `Abrupt` : changement immédiat, sans transition progressive.
                    if abrupt {
                        w.current_grade = grade;
                    }
                    info!("Météo mise à jour : etat serveur={weather_type}, grade={grade:.2}, abrupt={abrupt}");
                }
                continue;
            }
            WorldEvent::GameTime { game_time: gt, speed } => {
                // TSK-993 : comme le client, l'heure Unix et la separation de royaume sont demandees a l'entree.
                let _ = handle.commands_tx.send(WorldCommand::QueryTime);
                // TSK-997 : la barre du familier se redemande a l'entree, comme le client.
                let _ = handle.commands_tx.send(WorldCommand::RequestPetInfo);
                // TSK-1000 : l'etat LFG se redemande a l'entree (`CMSG_LFG_GET_STATUS`).
                let _ = handle.commands_tx.send(WorldCommand::LfgGetStatus);
                let _ = handle.commands_tx.send(WorldCommand::RealmSplit(0xFFFF_FFFF));
                // TSK-572 : l'heure est une date compactee (minutes sur 6 bits,
                // heures sur les 5 suivants), pas des secondes -- cf. WoWee
                // `handleLoginSetTimeSpeed`. La vitesse est en minutes de jeu
                // par seconde reelle (1/60 : temps reel).
                if let Some(ref mut time_res) = gameplay.game_time {
                    let (heure, minute) = ((gt >> 6) & 0x1F, gt & 0x3F);
                    time_res.time_of_day_secs = (heure * 3600 + minute * 60) as f32;
                    time_res.time_speed = speed * 60.0;
                    info!("Heure serveur synchronisée : {heure}h{minute:02} ({speed} min/s)");
                }
                continue;
            }
            WorldEvent::ChatMessage(msg) => {
                // TSK-1000 : un chuchotement d'un joueur ignore est rejete, et le serveur le lui dit.
                // TSK-783 : ses autres messages (dire, crier, groupe, canal...) sont masques : le serveur les
                // transmet (pas de filtre d'ignore dans `Player::Talk`), c'est au client de les taire.
                if crate::social::message_d_un_ignore(msg.chat_type, msg.sender_guid, &name_cache.ignores) {
                    if msg.chat_type == quest3d_net::world::chat::CHAT_MSG_WHISPER {
                        let _ = handle.commands_tx.send(WorldCommand::ChatIgnored(msg.sender_guid));
                    }
                    continue;
                }
                // Un joueur inconnu : on demande son nom et on garde le message
                // (une seconde environ) plutot que d'afficher « Entite_12 ».
                let joueur_inconnu = msg.sender_guid != local_guid.0
                    && msg.sender_guid != 0
                    && (msg.sender_guid >> 48) & 0xFFFF == 0
                    && msg.sender_name.as_deref().is_none_or(str::is_empty)
                    && !name_cache.players.contains_key(&msg.sender_guid)
                    && !name_cache.noms_abandonnes.contains(&msg.sender_guid);
                if joueur_inconnu {
                    let _ = handle.commands_tx.send(WorldCommand::QueryPlayerName(msg.sender_guid));
                    name_cache.chat_en_attente.push((msg, 90));
                    continue;
                }
                let sender_name = if msg.sender_guid == local_guid.0 {
                    appearance.name.clone()
                } else {
                    crate::chat_ui::nom_de_l_emetteur(
                        msg.sender_guid,
                        msg.sender_name.as_deref(),
                        &name_cache.players,
                        &name_cache.creatures,
                    )
                };

                let color = crate::chat_ui::color_for_chat_type(msg.chat_type);
                let secs = quest3d_plateforme::time::SystemTime::now()
                    .duration_since(quest3d_plateforme::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let timestamp = format!("{:02}:{:02}", (secs / 3600) % 24, (secs / 60) % 60);

                if let Some(ref mut log) = gameplay.chat_log {
                    log.push(crate::chat_ui::ChatMessageEntry {
                        sender_name: sender_name.clone(),
                        sender_guid: msg.sender_guid,
                        channel_name: msg.channel_name,
                        text: msg.text.clone(),
                        chat_type: msg.chat_type,
                        color,
                        timestamp,
                    });
                }

                if let Some(ref mut bubbles) = gameplay.chat_bubbles {
                    bubbles.0.push(crate::chat_ui::ChatBubbleItem {
                        sender_guid: msg.sender_guid,
                        text: msg.text,
                        color,
                        timer: Timer::from_seconds(7.0, TimerMode::Once),
                    });
                }
                continue;
            }
            // TSK-541 : chaque unite garde ses auras ; seules celles du
            // joueur vont a son bandeau.
            WorldEvent::Aura(update) => {
                // TSK-937 : la case avant / apres donne la ligne du journal de combat
                // (`SPELL_AURA_APPLIED`, `_REMOVED`, `_APPLIED_DOSE`...).
                let cible = update.target_guid;
                let avant = if cible == local_guid.0 {
                    gameplay.player_auras.as_ref().and_then(|a| a.auras.iter().find(|a| a.slot == update.slot).cloned())
                } else {
                    gameplay.auras_des_unites.as_ref().and_then(|u| u.0.get(&cible)).and_then(|l| l.iter().find(|a| a.slot == update.slot).cloned())
                };
                for ligne in crate::journal_de_combat::changements_d_aura(cible, avant.as_ref(), update.aura.as_ref()) {
                    gameplay.combat_pending.0.push_back(ligne);
                }
                if update.target_guid == local_guid.0 {
                    if let Some(ref mut auras) = gameplay.player_auras {
                        auras.apply_update(update);
                    }
                } else if let Some(ref mut unites) = gameplay.auras_des_unites {
                    crate::auras::appliquer_aura(unites.0.entry(update.target_guid).or_default(), update);
                }
                continue;
            }
            WorldEvent::AurasCompletes(guid, liste) => {
                if guid == local_guid.0 {
                    if let Some(ref mut auras) = gameplay.player_auras {
                        auras.auras = liste;
                    }
                } else if let Some(ref mut unites) = gameplay.auras_des_unites {
                    unites.0.insert(guid, liste);
                }
                continue;
            }
            WorldEvent::ChannelStart(start) => {
                if let Some(ref mut channels) = gameplay.active_channels {
                    channels.0.insert(start.caster_guid, crate::spell_mechanics::ChannelState {
                        spell_id: start.spell_id,
                        duration_ms: start.duration_ms,
                        remaining_ms: start.duration_ms,
                    });
                }
                continue;
            }
            WorldEvent::ChannelUpdate(update) => {
                if let Some(ref mut channels) = gameplay.active_channels {
                    if update.remaining_ms == 0 {
                        channels.0.remove(&update.caster_guid);
                    } else if let Some(state) = channels.0.get_mut(&update.caster_guid) {
                        state.remaining_ms = update.remaining_ms;
                    }
                }
                continue;
            }
            WorldEvent::InventoryChangeFailure { error_code, detail } => {
                info!("TSK-760: SMSG_INVENTORY_CHANGE_FAILURE code={error_code} detail={detail:?}");
                noter_l_echec_d_inventaire(&detail, &mut inventory_errors, gameplay.erreurs_ui.as_deref_mut());
                continue;
            }
            WorldEvent::BinderConfirm(guid) => {
                name_cache.binder_en_attente = Some(guid);
                continue;
            }
            WorldEvent::BindPointUpdate { x, y, z, map_id, zone_id } => {
                if let Some(ref mut stats) = gameplay.player_stats {
                    stats.bind_point = Some(crate::net_entities::BindPoint { x, y, z, map_id, zone_id });
                }
                gameplay.combat_log.push(
                    format!("🏠 [Auberge] Votre foyer est désormais lié à cette auberge (Zone #{zone_id}) !"),
                    crate::net_entities::CombatLogKind::Info,
                );
                info!("TSK-382: Bind point auberge mis à jour -> ({x:.2}, {y:.2}, {z:.2}), map={map_id}, zone={zone_id}");
                continue;
            }
            WorldEvent::TeleportNewWorld { map_id, x, y, z, orientation } => {
                info!("TSK-382: SMSG_NEW_WORLD reçu -> map={map_id}, pos=({x:.2}, {y:.2}, {z:.2}), o={orientation:.2}");
                match status.0 {
                    WorldStatus::InWorld { player_guid, .. } => {
                        let sortie = gameplay.possession.quitter_la_carte(0, player_guid);
                        let n = match &sortie { Some(quest3d_net::world::update_object::ObjectUpdate::OutOfRange(g)) => g.len(), _ => 0 };
                        // TSK-1111 : tout ce qui attend encore concerne l'ancienne carte. La file ne se vide pas toujours
                        // (un serveur charge envoie plus vite qu'elle n'est appliquee) : la sortie, placee en queue,
                        // n'etait jamais atteinte et la cible de l'ancienne carte restait choisie.
                        info!("TSK-1142: changement de carte : {n} objet(s) de l'ancienne carte retires, {} mise(s) a jour en attente abandonnee(s)", pending.0.len());
                        pending.0.clear();
                        if let Some(sortie) = sortie {
                            pending.0.push_front(sortie);
                        }
                    }
                    _ => info!("TSK-1142: changement de carte hors InWorld : rien retire"),
                }
                // TSK-760 : AzerothCore n'achève le transfert qu'après ce
                // MSG_MOVE_WORLDPORT_ACK ; sous le verrou de `world_events_system`,
                // on passe par la file de commandes, jamais par `world_conn.send`.
                let _ = handle.commands_tx.send(WorldCommand::WorldportAck);
                // Comme a l'entree en jeu : `tiles.rs` streame le dossier de
                // `spawn_config.continent` (sinon Kalimdor est cherche dans Azeroth).
                if let Some(dir) = continent_dir_for_map_id(map_id) {
                    spawn_config.continent = dir;
                } else if let Some(dir) = gameplay.cache_m2.as_ref().and_then(|c| c.mpq_set.as_ref()).and_then(|m| dossier_d_instance_a_tuiles(m, map_id)) {
                    // TSK-823 : instance a tuiles ADT (Mortemines...) : le dossier vient de `Map.dbc`.
                    info!("TSK-823: carte d'instance {map_id} -> dossier de tuiles {dir}");
                    spawn_config.continent = dir;
                }
                login_pos.pos = Some((x, y, z));
                login_pos.orientation = Some(orientation);
                login_pos.applied = false;
                if let WorldStatus::InWorld { map_id: carte, .. } = &mut status.0 {
                    *carte = map_id;
                }
                gameplay.combat_log.push(
                    format!("Téléportation vers ({x:.1}, {y:.1}, {z:.1}) (Map #{map_id})"),
                    crate::net_entities::CombatLogKind::SpellCast,
                );
                continue;
            }
            WorldEvent::ForcedTeleport { guid, counter, move_time, x, y, z, orientation: _ } => {
                // TSK-428 -- le serveur bloque tout mouvement du joueur (sémaphore de
                // téléportation côté serveur) tant que cet accusé n'est pas renvoyé :
                // sans lui, les heartbeats suivants (`send_movement_system`) sont
                // silencieusement ignorés et aucun mob/PNJ ne stream à l'arrivée.
                info!(
                    "TSK-428: MSG_MOVE_TELEPORT reçu -> guid=0x{guid:X}, pos=({x:.2}, {y:.2}, {z:.2})"
                );
                // Un autre joueur teleporte pres de nous ne doit jamais deplacer notre avatar.
                if let WorldStatus::InWorld { player_guid, .. } = &status.0 {
                    if *player_guid != guid {
                        continue;
                    }
                }
                let _ = handle.commands_tx.send(WorldCommand::TeleportAck { guid, counter, move_time });
                login_pos.pos = Some((x, y, z));
                login_pos.applied = false;
                continue;
            }
            WorldEvent::ShowTaxiNodes(nodes_data) => {
                info!("TSK-662: SMSG_SHOWTAXINODES reçu pour guid=0x{:X}", nodes_data.npc_guid);
                familles(&mut gameplay, crate::familles_reseau::EvenementFamille::Vols(nodes_data));
                continue;
            }
            WorldEvent::ActivateTaxiReply(reply) => {
                info!("TSK-662: SMSG_ACTIVATETAXIREPLY reçu -> result={reply}");
                familles(&mut gameplay, crate::familles_reseau::EvenementFamille::VolReponse(reply));
                continue;
            }
            WorldEvent::TaxiNodeStatus { guid, status } => {
                info!("TSK-662: SMSG_TAXINODE_STATUS reçu -> guid=0x{guid:X}, status={status}");
                continue;
            }
            WorldEvent::AuctionHello { guid, house_id, enabled } => {
                info!("TSK-661: MSG_AUCTION_HELLO reçu -> guid=0x{guid:X}, house={house_id}, enabled={enabled}");
                familles(&mut gameplay, crate::familles_reseau::EvenementFamille::HotelBonjour { guid, house_id, enabled });
                continue;
            }
            WorldEvent::AuctionList(res) => {
                info!("TSK-661: SMSG_AUCTION_LIST_RESULT reçu ({} items, {} total)", res.items.len(), res.total_count);
                familles(&mut gameplay, crate::familles_reseau::EvenementFamille::HotelListe(crate::familles_reseau::ListeDesVentes::Recherche, res));
                continue;
            }
            WorldEvent::AuctionOwnerList(res) => {
                info!("TSK-661: SMSG_AUCTION_OWNER_LIST_RESULT reçu ({} items)", res.items.len());
                familles(&mut gameplay, crate::familles_reseau::EvenementFamille::HotelListe(crate::familles_reseau::ListeDesVentes::MesVentes, res));
                continue;
            }
            WorldEvent::AuctionBidderList(res) => {
                info!("TSK-661: SMSG_AUCTION_BIDDER_LIST_RESULT reçu ({} items)", res.items.len());
                familles(&mut gameplay, crate::familles_reseau::EvenementFamille::HotelListe(crate::familles_reseau::ListeDesVentes::MesEncheres, res));
                continue;
            }
            WorldEvent::AuctionCommandResult(cmd_res) => {
                info!("TSK-661: SMSG_AUCTION_COMMAND_RESULT reçu -> id={}, action={}, err={}", cmd_res.auction_id, cmd_res.action, cmd_res.error_code);
                if let Some(file) = gameplay.sociaux.as_mut() {
                    file.0.push(crate::social::EvenementSocial::Hotel(quest3d_net::world::auction::AvisHotel::Refus {
                        action: cmd_res.action,
                        erreur: cmd_res.error_code,
                    }));
                }
                familles(&mut gameplay, crate::familles_reseau::EvenementFamille::HotelResultat(cmd_res));
                continue;
            }
            WorldEvent::AvisHotel(avis) => {
                info!("TSK-661: avis de l'hotel des ventes -> {avis:?}");
                if let Some(file) = gameplay.sociaux.as_mut() {
                    file.0.push(crate::social::EvenementSocial::Hotel(avis));
                }
                continue;
            }
            WorldEvent::BattlefieldStatus(status) => {
                info!("TSK-656: SMSG_BATTLEFIELD_STATUS reçu -> {status:?}");
                familles(&mut gameplay, crate::familles_reseau::EvenementFamille::ChampDeBataille(status));
                continue;
            }
            WorldEvent::Pvp(e) => {
                familles(&mut gameplay, crate::familles_reseau::EvenementFamille::Pvp(e));
                continue;
            }
            WorldEvent::Service(e) => {
                familles(&mut gameplay, crate::familles_reseau::EvenementFamille::Service(e));
                continue;
            }
            WorldEvent::Vehicule(e) => {
                // TSK-941 : passager -> le clavier ne deplace plus l'avatar, qui suit le vehicule.
                let mut pilote = None;
                if let quest3d_net::world::vehicule::EvenementVehicule::Donnees { vehicule, id } = &e {
                    let en_vehicule = *id != 0;
                    if let Some(ref mut controle) = gameplay.player_control {
                        controle.en_vehicule = en_vehicule;
                        if !en_vehicule {
                            controle.mover = None;
                        } else if controle.mover == Some(*vehicule) {
                            // TSK-943 : le controle est arrive avant les donnees du vehicule.
                            pilote = Some(true);
                        }
                    }
                    if !en_vehicule {
                        if let Some(ref mut sur) = gameplay.avatar_vehicule {
                            sur.0 = None;
                        }
                    }
                }
                familles(&mut gameplay, crate::familles_reseau::EvenementFamille::Vehicule(e));
                if let Some(pilote) = pilote {
                    familles(&mut gameplay, crate::familles_reseau::EvenementFamille::Vehicule(quest3d_net::world::vehicule::EvenementVehicule::Pilote(pilote)));
                }
                continue;
            }
            WorldEvent::Canal(e) => {
                familles(&mut gameplay, crate::familles_reseau::EvenementFamille::Canal(e));
                continue;
            }
            WorldEvent::Classe(e) => {
                familles(&mut gameplay, crate::familles_reseau::EvenementFamille::Classe(e));
                continue;
            }
            WorldEvent::Quete(e) => {
                use quest3d_net::world::suivi_de_quete::EvenementDeQuete as Q;
                let titre = |id: u32| gameplay.quest_titles.as_ref().and_then(|t| t.0.get(&id)).map(|t| t.title.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| format!("quete {id}"));
                let mut info = None;
                let mut erreur = None;
                match &e {
                    // TSK-951 : « Loup des bois : 3/10 », comme le cadre jaune du client.
                    Q::Progres { entree, actuel, requis, .. } => {
                        let nom = if entree & 0x8000_0000 != 0 {
                            // Objet du monde : son nom n'est pas en cache par entree.
                            "Objet".to_string()
                        } else {
                            name_cache.creatures.get(entree).cloned().unwrap_or_else(|| format!("Creature {entree}"))
                        };
                        info = Some(format!("{nom} : {actuel}/{requis}"));
                    }
                    Q::ProgresJcJ { actuel, requis, .. } => info = Some(format!("Joueurs tues : {actuel}/{requis}")),
                    Q::Terminee(id) => info = Some(format!("{} (Terminee)", titre(*id))),
                    Q::Echouee { quete, .. } => info = Some(format!("{} (Echouee)", titre(*quete))),
                    Q::MinuteurEchu(id) => info = Some(format!("{} (Temps ecoule)", titre(*id))),
                    Q::JournalPlein => erreur = Some("ERR_QUEST_LOG_FULL"),
                    Q::Retiree(id) => info = Some(format!("{} (Retiree)", titre(*id))),
                    Q::Statuts(liste) => {
                        for (guid, statut) in liste {
                            questgiver_statuses.0.insert(*guid, *statut);
                        }
                    }
                    Q::AchatRefuse { erreur: code, .. } => {
                        erreur = Some(match code {
                            2 => "ERR_NOT_ENOUGH_MONEY",
                            8 => "ERR_INV_FULL",
                            4 => "ERR_VENDOR_HATES_YOU",
                            5 => "ERR_VENDOR_TOO_FAR",
                            _ => "ERR_ITEM_NOT_FOUND",
                        });
                    }
                    Q::PointsDInteret(_) | Q::ObjetRecu { .. } => {}
                }
                if let (Some(texte), Some(ref mut infos)) = (info, gameplay.infos_ui.as_mut()) {
                    infos.0.push(texte);
                }
                if let (Some(nom), Some(ref mut erreurs)) = (erreur, gameplay.erreurs_ui.as_mut()) {
                    erreurs.0.push(nom.to_string());
                }
                if matches!(e, Q::PointsDInteret(_) | Q::ObjetRecu { .. }) {
                    familles(&mut gameplay, crate::familles_reseau::EvenementFamille::Quete(e));
                }
                continue;
            }
            WorldEvent::Gameobject(e) => {
                // TSK-989 suite 2 : `SMSG_GAMEOBJECT_PAGETEXT` : la page (Data0 d'un objet TEXT) est
                // demandee et le cadre de lecture s'ouvre au nom de l'objet.
                if let quest3d_net::world::gameobjects::EvenementGameobject::TexteDePage(guid) = &e {
                    let gabarit = name_cache.gameobject_guid_to_entry.get(guid).and_then(|entree| gameplay.gabarits_objets.par_entree.get(entree));
                    if let Some(g) = gabarit.filter(|g| g.go_type == GAMEOBJECT_TYPE_TEXT && g.data[0] != 0) {
                        let _ = handle.commands_tx.send(WorldCommand::QueryPageText { page_id: g.data[0], guid: *guid });
                        if let Some(file) = gameplay.sociaux.as_mut() {
                            file.0.push(crate::social::EvenementSocial::OuvrirPage { titre: g.name.clone(), matiere: g.data[1] });
                        }
                    }
                }
                if let Some(g) = gameplay.gameobjects.as_mut() {
                    g.0.push_back(e);
                }
                continue;
            }
            WorldEvent::Ambiance(e) => {
                use quest3d_net::world::ambiance::EvenementAmbiance as A;
                match e {
                    // TSK-942 : joues par l'hote.
                    A::Son(id) | A::SonDObjet { son: id, .. } => {
                        if let Some(ref mut a) = gameplay.ambiance_serveur {
                            a.sons.push(id);
                        }
                    }
                    A::Musique(id) => {
                        if let Some(ref mut a) = gameplay.ambiance_serveur {
                            a.musique = Some(id);
                        }
                    }
                    A::LumiereForcee { defaut, lumiere, fondu_ms } => {
                        info!("[ambiance] lumiere forcee {lumiere} (defaut {defaut}, fondu {fondu_ms} ms)");
                        if let Some(ref mut a) = gameplay.ambiance_serveur {
                            a.lumiere = Some((lumiere != defaut && lumiere != 0).then_some(lumiere));
                        }
                    }
                    // TSK-942 : l'emote textuelle devient un message `CHAT_MSG_TEXT_EMOTE`, rejoue par
                    // la voie du chat (nom de l'emetteur demande au serveur s'il est inconnu).
                    A::EmoteTexte { guid, emote_texte, cible, .. } => {
                        // TSK-984 lot A puis suite : le son de l'emote (`EmotesTextSound`), race et sexe du joueur
                        // local ou de l'autre joueur (reponse de nom), 0 tant qu'ils ne sont pas connus.
                        let (race, sexe) = if guid == local_guid.0 {
                            (u32::from(appearance.race), u32::from(appearance.gender) + 1)
                        } else {
                            name_cache.identites_joueurs.get(&guid).map_or((0, 0), |&(r, s)| (u32::from(r), u32::from(s) + 1))
                        };
                        gameplay.sons.write(crate::sound_system::SoundEvent::Emote { emote: emote_texte, race, sexe });
                        let texte = gameplay
                            .textes_d_emotes
                            .as_ref()
                            .map(|t| t.texte(emote_texte, &cible))
                            .unwrap_or_else(|| format!("fait un geste (emote {emote_texte})."));
                        name_cache.chat_a_rejouer.push(quest3d_net::world::chat::ChatMessage {
                            chat_type: quest3d_net::world::chat::CHAT_MSG_TEXT_EMOTE,
                            language: 0,
                            sender_guid: guid,
                            sender_name: None,
                            channel_name: None,
                            text: texte,
                            tag: 0,
                        });
                    }
                    autre => familles(&mut gameplay, crate::familles_reseau::EvenementFamille::Ambiance(autre)),
                }
                continue;
            }
            WorldEvent::Contacts(liste) => {
                info!("TSK-658: SMSG_CONTACT_LIST ({} contacts)", liste.contacts.len());
                // TSK-1000 : les ignores, pour rejeter leurs chuchotements.
                name_cache.ignores = liste.contacts.iter().filter(|c| c.drapeaux & 0x2 != 0).map(|c| c.guid).collect();
                if let Some(file) = gameplay.sociaux.as_mut() {
                    file.0.push(crate::social::EvenementSocial::Contacts(liste));
                }
                continue;
            }
            WorldEvent::StatutAmi(statut) => {
                info!("TSK-658: SMSG_FRIEND_STATUS -> {statut:?}");
                // TSK-783 : un ignore ajoute ou retire en cours de partie (pas seulement a la liste complete).
                crate::social::suivre_les_ignores(&mut name_cache.ignores, &statut);
                if let Some(file) = gameplay.sociaux.as_mut() {
                    file.0.push(crate::social::EvenementSocial::Statut(statut));
                }
                continue;
            }
            WorldEvent::Ticket(t) => {
                info!("TSK-660: ticket MJ -> {t:?}");
                if let Some(file) = gameplay.sociaux.as_mut() {
                    file.0.push(crate::social::EvenementSocial::Ticket(t));
                }
                continue;
            }
            WorldEvent::BarreFamilier(b) => {
                info!("TSK-807: barre du familier -> {b:?}");
                if let Some(file) = gameplay.sociaux.as_mut() {
                    file.0.push(crate::social::EvenementSocial::BarreFamilier(b));
                }
                continue;
            }
            WorldEvent::Ecurie(l) => {
                info!("TSK-807: ecurie -> {l:?}");
                // Les familiers en ecurie ne sont pas a l'ecran : leur famille (icone, regime) se demande par template.
                for f in &l.familiers {
                    if !name_cache.creature_families.contains_key(&f.creature) {
                        let _ = handle.commands_tx.send(WorldCommand::QueryCreatureName { entry: f.creature, guid: 0 });
                    }
                }
                if let Some(file) = gameplay.sociaux.as_mut() {
                    file.0.push(crate::social::EvenementSocial::Ecurie(l));
                }
                continue;
            }
            WorldEvent::ResultatEcurie(r) => {
                info!("TSK-807: resultat d'ecurie -> 0x{r:02X}");
                if let Some(file) = gameplay.sociaux.as_mut() {
                    file.0.push(crate::social::EvenementSocial::ResultatEcurie(r));
                }
                continue;
            }
            WorldEvent::InspectTalent(t) => {
                info!("TSK-996: inspection -> talents {} objets {}", t.talents.iter().map(Vec::len).sum::<usize>(), t.objets.len());
                familles(&mut gameplay, crate::familles_reseau::EvenementFamille::InspectionTalents(t));
                continue;
            }
            WorldEvent::Joueur(e) => {
                use quest3d_net::world::joueur::{EtatDeMouvement, EvenementJoueur as J};
                info!("TSK-995: joueur -> {e:?}");
                match &e {
                    J::EtatImpose { guid, compteur, etat, actif } if *guid == local_guid.0 => {
                        if let Some(ack) = etat.opcode_d_accuse(*actif) {
                            let _ = handle.commands_tx.send(WorldCommand::EtatDeMouvementAck { ack, guid: *guid, compteur: *compteur, actif: *actif });
                        }
                        if let Some(ref mut controle) = gameplay.player_control {
                            match etat {
                                EtatDeMouvement::MarcheSurLEau => controle.marche_sur_l_eau = *actif,
                                EtatDeMouvement::ChuteLente => controle.chute_lente = *actif,
                                EtatDeMouvement::VolStationnaire => controle.vol_stationnaire = *actif,
                                EtatDeMouvement::SansGravite => controle.sans_gravite = *actif,
                                EtatDeMouvement::Racine | EtatDeMouvement::PeutVoler => {}
                            }
                        }
                        continue;
                    }
                    J::HauteurDeCollision { guid, compteur, hauteur } if *guid == local_guid.0 => {
                        let _ = handle.commands_tx.send(WorldCommand::HauteurDeCollisionAck { guid: *guid, compteur: *compteur, hauteur: *hauteur });
                        if let Some(ref mut controle) = gameplay.player_control {
                            controle.hauteur_de_collision = *hauteur;
                        }
                        continue;
                    }
                    J::VieMiseAJour { guid, vie } => {
                        // La vie seule : le meme chemin que `UNIT_FIELD_HEALTH` d'un bloc de valeurs.
                        let fields = quest3d_net::world::update_object::UpdateFields {
                            health: Some(*vie),
                            ..Default::default()
                        };
                        pending.0.push_back(quest3d_net::world::update_object::ObjectUpdate::Values { guid: *guid, fields });
                        continue;
                    }
                    J::SortsDesappris(sorts) => {
                        for s in sorts {
                            gameplay.spellbook.remove_spell(*s);
                        }
                    }
                    J::MinuteurADistanceRemis(_) => {
                        // Le prochain tir automatique repart du debut : le tir en cours est reannonce.
                        if let Some(ref mut t) = gameplay.tir_auto {
                            t.annonce = None;
                        }
                    }
                    J::SecousseDeCamera { secousse, son } => {
                        if let Some(ref mut s) = gameplay.secousse {
                            s.declencher(*secousse);
                        }
                        if *son != 0 {
                            if let Some(ref mut a) = gameplay.ambiance_serveur {
                                a.sons.push(*son);
                            }
                        }
                        continue;
                    }
                    J::LieuDeLiberation { .. } | J::Cadavre(_) | J::DelaiDeRecuperation(_) => {
                        // Apres la liberation, la position du cadavre est demandee pour la minicarte.
                        if matches!(e, J::LieuDeLiberation { .. }) {
                            let _ = handle.commands_tx.send(WorldCommand::CorpseQuery);
                        }
                    }
                    // TSK-995 suite 2 : les etats diffuses des autres unites se voient sur leur modele.
                    J::EtatDiffuse { guid, etat, actif } if *guid != local_guid.0 => {
                        if let Some(ref mut etats) = gameplay.etats_distants {
                            etats.poser(*guid, *etat, *actif);
                        }
                    }
                    J::ProjectionDiffusee { guid } if *guid != local_guid.0 => {
                        if let Some(ref mut etats) = gameplay.etats_distants {
                            etats.projeter(*guid);
                        }
                    }
                    _ => {}
                }
                familles(&mut gameplay, crate::familles_reseau::EvenementFamille::Joueur(e));
                continue;
            }
            WorldEvent::Inventaire(e) => {
                info!("TSK-994: inventaire -> {e:?}");
                if let Some(file) = gameplay.sociaux.as_mut() {
                    // TSK-994 suite : le conteneur vise est l'un des quatre sacs equipes, sinon le sac a dos.
                    if let quest3d_net::world::inventaire::EvenementInventaire::OuvrirConteneur(guid) = &e {
                        let sac = gameplay.player_stats.as_ref().and_then(|ps| ps.bag_items.iter().position(|g| *g == Some(*guid))).map_or(0, |i| i as u32 + 1);
                        file.0.push(crate::social::EvenementSocial::OuvrirSac(sac));
                    } else {
                        file.0.push(crate::social::EvenementSocial::Inventaire(e));
                    }
                }
                continue;
            }
            WorldEvent::Systeme(e) => {
                info!("TSK-993: systeme -> {e:?}");
                if let Some(file) = gameplay.sociaux.as_mut() {
                    file.0.push(crate::social::EvenementSocial::Systeme(e));
                }
                continue;
            }
            WorldEvent::Familier(e) => {
                use quest3d_net::world::familier::EvenementFamilier as E;
                info!("TSK-992: familier -> {e:?}");
                match &e {
                    E::NomDuFamilier { numero, nom } => {
                        let guids: Vec<u64> = name_cache.familier_numero.iter().filter(|(_, n)| **n == *numero).map(|(g, _)| *g).collect();
                        for g in guids {
                            name_cache.familiers.insert(g, nom.clone());
                        }
                        name_cache.familiers_a_demander.retain(|(n, _)| n != numero);
                    }
                    E::SonDAction { guid, action } => {
                        if let Some(&d) = gameplay.apparences.as_ref().and_then(|a| a.guids.get(guid)) {
                            let voix = if *action == 0 { crate::ambiance_sonore::VoixDeCreature::Salut } else { crate::ambiance_sonore::VoixDeCreature::Agression };
                            gameplay.sons.write(crate::sound_system::SoundEvent::Voix { display_id: d, voix });
                        }
                    }
                    E::SonDeRenvoi { son, .. } => {
                        if let Some(ref mut a) = gameplay.ambiance_serveur {
                            a.sons.push(*son);
                        }
                    }
                    _ => {}
                }
                if let Some(file) = gameplay.sociaux.as_mut() {
                    file.0.push(crate::social::EvenementSocial::Familier(e));
                }
                continue;
            }
            WorldEvent::ModeFamilier(m) => {
                info!("TSK-807: mode du familier -> {m:?}");
                if let Some(file) = gameplay.sociaux.as_mut() {
                    file.0.push(crate::social::EvenementSocial::ModeFamilier(m));
                }
                continue;
            }
            WorldEvent::Groupe(g) => {
                info!("TSK-779: groupe -> {g:?}");
                if let Some(file) = gameplay.sociaux.as_mut() {
                    file.0.push(crate::social::EvenementSocial::Groupe(g));
                }
                continue;
            }
            WorldEvent::Declencheur(d) => {
                info!("TSK-786: declencheur -> {d:?}");
                if let Some(file) = gameplay.sociaux.as_mut() {
                    file.0.push(crate::social::EvenementSocial::Declencheur(d));
                }
                continue;
            }
            WorldEvent::Monnaies { tout, monnaies } => {
                // TSK-1300 : monnaies Cata ; noms et icones posees par `hud_cata`.
                if let Some(ref mut m) = gameplay.monnaies_cata {
                    if tout {
                        m.0.clear();
                    }
                    for (id, q) in monnaies {
                        m.0.insert(id, q);
                    }
                }
                continue;
            }
            WorldEvent::HautFait(h) => {
                info!("TSK-657: haut fait -> {h:?}");
                if let Some(ref mut file) = gameplay.hauts_faits {
                    file.0.push(h);
                }
                continue;
            }
            WorldEvent::Calendrier(c) => {
                info!("TSK-668: calendrier -> {c:?}");
                if let Some(ref mut file) = gameplay.calendrier {
                    file.0.push(c);
                }
                continue;
            }
            WorldEvent::Guilde(g) => {
                info!("TSK-659: guilde -> {g:?}");
                if let Some(ref mut file) = gameplay.guilde {
                    file.0.push(g);
                }
                continue;
            }
            WorldEvent::Instance(i) => {
                info!("TSK-788: instance -> {i:?}");
                if let Some(file) = gameplay.sociaux.as_mut() {
                    file.0.push(crate::social::EvenementSocial::Instance(i));
                }
                continue;
            }
            WorldEvent::ResultatQui(r) => {
                info!("TSK-658: SMSG_WHO ({} / {})", r.joueurs.len(), r.total);
                if let Some(file) = gameplay.sociaux.as_mut() {
                    file.0.push(crate::social::EvenementSocial::Qui(r));
                }
                continue;
            }
            WorldEvent::JoueurIntrouvable(nom) => {
                if let Some(file) = gameplay.sociaux.as_mut() {
                    file.0.push(crate::social::EvenementSocial::JoueurIntrouvable(nom));
                }
                continue;
            }
            WorldEvent::Whois(texte) => {
                if let Some(file) = gameplay.sociaux.as_mut() {
                    file.0.push(crate::social::EvenementSocial::Whois(texte));
                }
                continue;
            }
            WorldEvent::PingMinimap { guid, x, y } => {
                if let Some(file) = gameplay.sociaux.as_mut() {
                    file.0.push(crate::social::EvenementSocial::PingMinimap { guid, x, y });
                }
                continue;
            }
            WorldEvent::TradeStatus(status) => {
                info!("TSK-664: SMSG_TRADE_STATUS reçu -> {status:?}");
                familles(&mut gameplay, crate::familles_reseau::EvenementFamille::Echange(status));
                continue;
            }
            WorldEvent::TradeStatusExtended(ext) => {
                info!("TSK-664: SMSG_TRADE_STATUS_EXTENDED reçu -> partner={}, {} items, {} copper", ext.is_partner, ext.items.len(), ext.copper);
                familles(&mut gameplay, crate::familles_reseau::EvenementFamille::EchangeDetail(ext));
                continue;
            }
            WorldEvent::InspectHonorStats(honor) => {
                info!("TSK-663: MSG_INSPECT_HONOR_STATS reçu -> guid=0x{:X}, hk={}", honor.guid, honor.lifetime_kills);
                familles(&mut gameplay, crate::familles_reseau::EvenementFamille::InspectionHonneur(honor));
                continue;
            }
            WorldEvent::GainDXp(gain) => {
                // TSK-921 : journal de combat ; la barre d'experience suit `PLAYER_XP` des update fields.
                let texte = if gain.par_un_combat {
                    format!("Vous gagnez {} points d'expérience ({} de base).", gain.total, gain.base)
                } else {
                    format!("Vous gagnez {} points d'expérience.", gain.total)
                };
                gameplay.combat_log.push(texte, crate::net_entities::CombatLogKind::Info);
                continue;
            }
            WorldEvent::MonteeDeNiveau(montee) => {
                info!("TSK-921: niveau {} (+{} PV)", montee.niveau, montee.points_de_vie);
                gameplay.combat_log.push(
                    format!("Vous passez au niveau {} ! (+{} points de vie)", montee.niveau, montee.points_de_vie),
                    crate::net_entities::CombatLogKind::SpellCast,
                );
                continue;
            }
            WorldEvent::DemandeDeResurrection(demande) => {
                // TSK-921 : la boite StaticPopup RESURRECT du FrameXML decide
                // (`resurrect::proposer_la_resurrection_system`).
                info!("TSK-921: {} propose une resurrection (gardien : {})", demande.nom, demande.par_un_gardien);
                gameplay.resurrection.0 = Some(demande);
                continue;
            }
            WorldEvent::Projection(projection) => {
                // TSK-919 : pour le joueur local, l'impulsion est appliquee par `follow_camera_system`
                // (proprietaire du saut), qui renvoie aussi l'accuse avec le `MovementInfo` projete.
                if projection.guid == local_guid.0 {
                    info!("TSK-919: projection recue (xy={:.1}, z={:.1}, compteur {})", projection.vitesse_xy, projection.vitesse_z, projection.compteur);
                    if let Some(ref mut p) = gameplay.projection_en_attente {
                        p.0 = Some(projection);
                    }
                }
                continue;
            }
            WorldEvent::VolAutorise { guid, compteur, autorise } => {
                if guid == local_guid.0 {
                    // TSK-949 : accuse (`HandleMoveFlagChangeOpcode` d'AzerothCore : GUID packe,
                    // compteur, mouvement, applique), puis le vol s'ouvre ou se ferme pour le clavier.
                    info!("TSK-949: vol {} par le serveur (compteur {compteur})", if autorise { "accorde" } else { "retire" });
                    let _ = handle.commands_tx.send(WorldCommand::VolAck { guid, compteur, autorise });
                    if let Some(ref mut controle) = gameplay.player_control {
                        controle.vol_autorise = autorise;
                    }
                }
                continue;
            }
            WorldEvent::ForcedSpeedChange(changement) => {
                // TSK-762 C03 : AC attend l'accusé (et kicke une vitesse inférieure à la vraie).
                // `commands_tx` : le verrou du handle est déjà tenu ici.
                info!(
                    "TSK-762: vitesse {:?} imposée = {} (compteur {})",
                    changement.type_vitesse, changement.vitesse, changement.compteur
                );
                let _ = handle.commands_tx.send(WorldCommand::SpeedAck(changement));
                if let Some(ref mut vitesses) = gameplay.server_speeds {
                    vitesses.enregistrer(changement.type_vitesse, changement.vitesse);
                }
                continue;
            }
            WorldEvent::UnitSpeedChanged { guid, type_vitesse, vitesse } => {
                if let Some(ref mut vitesses) = gameplay.unit_speeds {
                    vitesses.enregistrer(guid, type_vitesse, vitesse);
                }
                continue;
            }
            WorldEvent::ClientControlUpdate { guid, allow_move } => {
                info!("TSK-762: SMSG_CLIENT_CONTROL_UPDATE guid=0x{guid:X} allow_move={allow_move}");
                // TSK-1001 : le client dit au serveur quelle unite il pilote (`CMSG_SET_ACTIVE_MOVER`)
                // et, quand il perd une autre unite, sa derniere pose (`CMSG_MOVE_NOT_ACTIVE_MOVER`).
                if allow_move {
                    let _ = handle.commands_tx.send(WorldCommand::SetActiveMover(guid));
                } else if guid != local_guid.0 {
                    // La pose : le thread ecrivain y met la derniere envoyee.
                    let _ = handle.commands_tx.send(WorldCommand::MoveNotActiveMover { guid, info: quest3d_net::world::movement::MovementInfo::default() });
                }
                let mut pilote = None;
                if let Some(ref mut controle) = gameplay.player_control {
                    if !controle.appliquer(guid, local_guid.0, allow_move) && controle.en_vehicule {
                        pilote = Some(controle.pilote() == Some(guid));
                    }
                }
                // TSK-943 : le controle d'un autre GUID pendant qu'on est passager : le vehicule pilote.
                if let Some(pilote) = pilote {
                    familles(&mut gameplay, crate::familles_reseau::EvenementFamille::Vehicule(quest3d_net::world::vehicule::EvenementVehicule::Pilote(pilote)));
                }
                continue;
            }
            WorldEvent::ForcedRoot { guid, counter, rooted } => {
                // TSK-762 C06 : AC attend l'accusé, qui rediffuse l'état aux autres joueurs.
                info!("TSK-762: {} imposé (compteur {counter})", if rooted { "root" } else { "unroot" });
                let _ = handle.commands_tx.send(WorldCommand::RootAck { guid, counter, rooted });
                if let Some(ref mut controle) = gameplay.player_control {
                    controle.enraciner(guid, local_guid.0, rooted);
                }
                continue;
            }
            WorldEvent::UnitMoveState { guid, etat, actif } => {
                if let Some(ref mut etats) = gameplay.unit_states {
                    etats.appliquer(guid, etat, actif);
                }
                continue;
            }
            WorldEvent::PositionRejouee { x, y, z, orientation } => {
                login_pos.rejouee = Some((x, y, z, orientation));
                continue;
            }
            WorldEvent::Pong { counter, latency_ms } => {
                // TSK-762 : latence mesurée ; pas encore exposée à l'interface (GetNetStats).
                debug!("TSK-762: SMSG_PONG #{counter}, latence {latency_ms} ms");
                continue;
            }
            WorldEvent::InspectArenaTeamStats(arena) => {
                info!("TSK-663: MSG_INSPECT_ARENA_TEAMS reçu -> player=0x{:X}, team_id={}, rating={}", arena.player_guid, arena.team_id, arena.rating);
                familles(&mut gameplay, crate::familles_reseau::EvenementFamille::InspectionArene(arena));
                continue;
            }
        };

    }
    drop(guard);
    if sorti_du_monde {
        if let Ok(mut g) = world_conn.handle.lock() {
            *g = None;
        }
        status.0 = WorldStatus::Idle;
        next_state.set(AppState::MainMenu);
    }
}

/// TSK-607 : le socket du monde s'est ferme pendant le chargement ou en jeu (`WorldEvent::Disconnected` :
/// serveur arrete, reseau coupe, renvoi). Avant, `WorldStatus::Disconnected` etait pose et rien d'autre :
/// le joueur restait dans un monde fige, entites et cible comprises, sans message. Retour a l'avant-jeu,
/// comme une deconnexion voulue : la session morte est lachee, le curseur rendu, et la sortie de
/// `InGame`/`Loading` fait le menage (`cleanup_in_game_system`, `oublier_la_session_system`). Le statut
/// reste `Disconnected(raison)` : l'ecran de connexion l'affiche dans sa boite d'etat (`glue_lua`).
pub fn revenir_au_menu_apres_coupure_system(
    world_conn: Res<WorldConnection>,
    status: Res<WorldStatusRes>,
    captured: Option<ResMut<crate::CursorCaptured>>,
    mut next_state: ResMut<NextState<AppState>>,
) {
    let WorldStatus::Disconnected(raison) = &status.0 else { return };
    let lachee = world_conn.handle.lock().ok().and_then(|mut g| g.take()).is_some();
    if !lachee {
        return;
    }
    warn!("[monde] connexion perdue en jeu ({raison}) : retour a l'ecran de connexion");
    if let Some(mut c) = captured {
        c.0 = false;
    }
    next_state.set(AppState::MainMenu);
}

/// TSK-607 : nombre de codes d'echec d'inventaire gardes pour le harnais (la file n'a pas d'autre lecteur).
const ECHECS_D_INVENTAIRE_GARDES: usize = 32;

/// TSK-607 : un refus d'inventaire du serveur : le message rouge du client (`UI_ERROR_MESSAGE`, il
/// n'etait jamais affiche) et le code pour le harnais, dans une file bornee (elle grandissait sans fin).
/// L'objet n'a rien a « revenir » : le sac du client ne bouge qu'a la reponse du serveur (TSK-622).
pub(crate) fn noter_l_echec_d_inventaire(
    echec: &quest3d_net::world::messages_p0::InventoryFailure,
    file: &mut PendingInventoryErrors,
    erreurs: Option<&mut crate::echecs_de_sort::ErreursUi>,
) {
    if echec.error_code == 0 {
        return;
    }
    file.0.push_back(echec.error_code);
    while file.0.len() > ECHECS_D_INVENTAIRE_GARDES {
        file.0.pop_front();
    }
    if let (Some(erreurs), Some(texte)) = (erreurs, crate::echecs_de_sort::texte_d_inventaire(echec)) {
        erreurs.0.push(texte);
    }
}

/// Cadence d'envoi du heartbeat de mouvement -- proche de celle du vrai
/// client (~500ms), suffisant pour garder le joueur "vivant" côté serveur
/// sans spammer la connexion à chaque frame.
/// Traduit le `map_id` renvoyé par SMSG_LOGIN_VERIFY_WORLD vers le dossier
/// de données correspondant (`spawn_points::CONTINENTS`) -- seuls les
/// continents outdoor sont couverts pour l'instant (pas de mapping instance
/// -> donjon, hors scope de la connexion réseau).
/// Dossier de tuiles d'une carte d'instance qui en a (`Map.dbc` colonne 1 + au moins un ADT), memorise pour toute la
/// session (`&'static str` : `SpawnConfig.continent`). TSK-823 : une carte a WMO global (Blackrock Depths) n'a pas
/// d'ADT ; son dossier est aussi rendu, et `world_source` y pose le WMO du WDT sur des tuiles sans terrain.
pub(crate) fn dossier_d_instance_a_tuiles(mpq: &quest3d_mpq::MpqSet, carte: u32) -> Option<&'static str> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static MEMOIRE: OnceLock<Mutex<HashMap<u32, Option<&'static str>>>> = OnceLock::new();
    let memoire = MEMOIRE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(r) = memoire.lock().ok()?.get(&carte) {
        return *r;
    }
    let trouve = crate::wdt_instance::dossier_de_la_carte(mpq, carte).filter(|d| {
        (28..40u32).any(|x| (28..40u32).any(|y| mpq.has_file(&format!(r"World\Maps\{d}\{d}_{x}_{y}.adt"))))
            || crate::wdt_instance::wmo_global_du_dossier(mpq, d).is_some()
    });
    let r = trouve.map(|d| &*Box::leak(d.into_boxed_str()));
    memoire.lock().ok()?.insert(carte, r);
    r
}

pub(crate) fn continent_dir_for_map_id(map_id: u32) -> Option<&'static str> {
    match map_id {
        0 => Some("Azeroth"),
        1 => Some("Kalimdor"),
        530 => Some("wotlk/Expansion01"),
        571 => Some("wotlk/Northrend"),
        _ => None,
    }
}

const MOVE_SEND_INTERVAL_SECS: f32 = 0.5;

/// Orientation WoW (radians, sens trigonométrique depuis +X monde, dans
/// [0, 2π)) d'une rotation de scène dont le lacet vaut orientation + `decalage`
/// (inverse de `net_entities.rs` : `from_rotation_y(orientation + M2_YAW_OFF)`).
pub(crate) fn orientation_serveur(rotation: Quat, decalage: f32) -> f32 {
    let (lacet, _, _) = rotation.to_euler(EulerRot::YXZ);
    (lacet - decalage).rem_euclid(std::f32::consts::TAU)
}

/// TSK-919 -- ce que le joueur local fait a cette image, ecrit par `follow_camera_system`
/// (proprietaire des entrees, du saut et de la nage) et lu par `send_movement_system`.
#[derive(Resource, Default, Clone, Copy, PartialEq)]
pub struct IntentionDeMouvement {
    pub avant: bool,
    pub arriere: bool,
    pub gauche: bool,
    pub droite: bool,
    pub marche: bool,
    pub nage: bool,
    pub en_l_air: bool,
    /// Vitesse horizontale (yd/s) et vitesse verticale (yd/s, vers le haut) de l'image.
    pub vitesse_xy: f32,
    pub vitesse_z: f32,
    /// TSK-995 suite : etats imposes par le serveur, repetes dans chaque mouvement envoye.
    pub marche_sur_l_eau: bool,
    pub chute_lente: bool,
    pub vol_stationnaire: bool,
    pub sans_gravite: bool,
    /// TSK-949 : le serveur autorise le vol (`CAN_FLY`), le joueur vole (`FLYING`), monte, descend.
    pub peut_voler: bool,
    pub vol: bool,
    pub monte: bool,
    pub descend: bool,
}

/// TSK-919 -- projection recue du serveur, a appliquer a l'avatar puis a accuser.
#[derive(Resource, Default)]
pub struct ProjectionEnAttente(pub Option<quest3d_net::world::movement::Projection>);

/// TSK-919 -- dernier etat annonce au serveur, pour n'envoyer que les transitions.
#[derive(Default)]
pub struct EtatAnnonce {
    intention: IntentionDeMouvement,
    chute_depuis: Option<f32>,
    orientation: f32,
    derniere_orientation_envoyee: f32,
    /// Direction du saut en cours (sin, cos de l'angle monde), gardee pour FALL_LAND.
    saut: Option<Saut>,
    /// TSK-819 : dernier compteur de montees/descentes vu (`ArrimageDuJoueur::changements`).
    changements_d_arrimage: u32,
}

impl EtatAnnonce {
    fn drapeaux(&self) -> u32 {
        let i = self.intention;
        let mut f = 0;
        if i.avant { f |= drapeaux::FORWARD; }
        if i.arriere { f |= drapeaux::BACKWARD; }
        if i.gauche { f |= drapeaux::STRAFE_LEFT; }
        if i.droite { f |= drapeaux::STRAFE_RIGHT; }
        if i.marche { f |= drapeaux::WALKING; }
        if i.nage { f |= drapeaux::SWIMMING; }
        if i.en_l_air && !i.nage && !i.vol { f |= drapeaux::FALLING; }
        if i.peut_voler { f |= drapeaux::CAN_FLY; }
        if i.vol { f |= drapeaux::FLYING; }
        if i.monte { f |= drapeaux::ASCENDING; }
        if i.descend { f |= drapeaux::DESCENDING; }
        if i.marche_sur_l_eau { f |= drapeaux::WATERWALKING; }
        if i.chute_lente { f |= drapeaux::FALLING_SLOW; }
        if i.vol_stationnaire { f |= drapeaux::HOVER; }
        if i.sans_gravite { f |= drapeaux::DISABLE_GRAVITY; }
        f
    }
}

/// Envoie la position du joueur local au serveur, une fois connecté : les transitions
/// (START/STOP, saut, atterrissage, nage) des qu'elles se produisent, et un battement toutes les
/// 0,5 s avec l'etat courant (TSK-919 ; jusqu'ici seul le battement partait, flags a 0).
/// Lit l'`Avatar` en mode Follow, la caméra elle-même en mode Fps ;
/// en mode Orbit (pas de déplacement réel), renvoie la dernière position
/// mondiale connue (`PlayerWorldPos`, figée) plutôt que de ne rien envoyer --
/// c'est ce paquet répété qui garde la visibilité de grille du serveur à
/// jour (TSK-107/TSK-108), même si le joueur reste bloqué en Orbit.
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn send_movement_system(
    time: Res<Time>,
    world_conn: Res<WorldConnection>,
    status: Res<WorldStatusRes>,
    mode: Res<CameraMode>,
    origin: Res<WorldOrigin>,
    intention: Option<Res<IntentionDeMouvement>>,
    avatar_query: Query<&Transform, (With<Avatar>, Without<Camera3d>)>,
    camera_query: Query<&Transform, (With<Camera3d>, Without<Avatar>, With<crate::split_screen::PrimaryCamera>)>,
    mut timer: Local<f32>,
    mut last_world_xy: Local<Option<(f32, f32)>>,
    mut last_orientation: Local<f32>,
    mut etat: Local<EtatAnnonce>,
    mut player_pos: ResMut<PlayerWorldPos>,
    // TSK-819 : `arrimage` (joueur sur un transport) partage le n-uplet : 16 parametres au plus par systeme.
    (controle, arrimage): (Option<Res<crate::settings::ControleDuJoueur>>, Option<Res<crate::transports::ArrimageDuJoueur>>),
    tracked: Option<Res<crate::net_entities::TrackedEntities>>,
    vehicules_query: Query<&Transform, (With<crate::net_entities::RemoteEntity>, Without<Avatar>, Without<Camera3d>)>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("send_movement_system");
    let WorldStatus::InWorld { .. } = status.0 else {
        return;
    };
    // TSK-944 : sur une trajectoire imposee, le serveur tient la position ; rien ne part
    // (`CMSG_MOVE_SPLINE_DONE` a l'arrivee, par `trajectoire_imposee`).
    if controle.as_ref().is_some_and(|c| c.en_trajectoire || c.en_cinematique) {
        return;
    }
    // TSK-943 : le joueur pilote un vehicule : la pose et le GUID envoyes sont ceux du vehicule.
    let mover = controle.as_ref().and_then(|c| c.pilote());
    let pose_du_mover = mover
        .and_then(|g| tracked.as_ref()?.0.get(&g).copied())
        .and_then(|e| vehicules_query.get(e).ok())
        .map(|t| {
            let (wx, wy) = to_world(t.translation.x, t.translation.z, origin.x, origin.y);
            (orientation_serveur(t.rotation, crate::camera_follow::M2_YAW_OFF), (wx, wy, t.translation.y))
        });
    if mover.is_some() && pose_du_mover.is_none() {
        return;
    }
    // TSK-715 : l'orientation vient de la rotation du personnage (de la caméra
    // en Fps). Déduite du dernier déplacement, elle restait figée quand le
    // joueur tourne sur place et pointait à l'opposé après un recul : le
    // serveur refusait alors les sorts (« cible pas en face », résultat 134).
    let mut facing = None;
    let world_pos = if let Some((o, pose)) = pose_du_mover {
        facing = Some(o);
        Some(pose)
    } else {
        match *mode {
        CameraMode::Follow | CameraMode::Cinema => avatar_query.single().ok().map(|t| {
            facing = Some(orientation_serveur(t.rotation, crate::camera_follow::M2_YAW_OFF));
            let (wx, wy) = to_world(t.translation.x, t.translation.z, origin.x, origin.y);
            (wx, wy, t.translation.y)
        }),
        CameraMode::Fps => camera_query.single().ok().map(|t| {
            facing = Some(orientation_serveur(t.rotation, 0.0));
            let (wx, wy) = to_world(t.translation.x, t.translation.z, origin.x, origin.y);
            (wx, wy, t.translation.y)
        }),
        CameraMode::Orbit => player_pos.0.map(|p| (p.x, p.y, p.z)),
        }
    };
    let Some((wx, wy, wz)) = world_pos else {
        return;
    };

    if let Some(o) = facing {
        *last_orientation = o;
    } else if let Some((prev_x, prev_y)) = *last_world_xy {
        let dx = wx - prev_x;
        let dy = wy - prev_y;
        if dx * dx + dy * dy > 0.01 {
            *last_orientation = dy.atan2(dx);
        }
    }

    let Ok(guard) = world_conn.handle.lock() else {
        return;
    };
    let Some(handle) = guard.as_ref() else {
        return;
    };

    // ---- TSK-919 : transitions d'etat, envoyees a l'image ou elles se produisent.
    let nouvelle = intention.as_deref().copied().unwrap_or_default();
    let ancienne = etat.intention;
    let maintenant = time.elapsed_secs();
    let mut transitions: Vec<u16> = Vec::new();
    if !matches!(*mode, CameraMode::Orbit | CameraMode::Cinema) {
        if nouvelle.avant && !ancienne.avant {
            transitions.push(world::opcodes::MSG_MOVE_START_FORWARD);
        } else if nouvelle.arriere && !ancienne.arriere {
            transitions.push(world::opcodes::MSG_MOVE_START_BACKWARD);
        } else if (ancienne.avant || ancienne.arriere) && !nouvelle.avant && !nouvelle.arriere {
            transitions.push(world::opcodes::MSG_MOVE_STOP);
        }
        if nouvelle.gauche && !ancienne.gauche {
            transitions.push(world::opcodes::MSG_MOVE_START_STRAFE_LEFT);
        } else if nouvelle.droite && !ancienne.droite {
            transitions.push(world::opcodes::MSG_MOVE_START_STRAFE_RIGHT);
        } else if (ancienne.gauche || ancienne.droite) && !nouvelle.gauche && !nouvelle.droite {
            transitions.push(world::opcodes::MSG_MOVE_STOP_STRAFE);
        }
        if nouvelle.nage && !ancienne.nage {
            // TSK-1001 : une chute qui finit dans l'eau est remise (`CMSG_MOVE_FALL_RESET`) avant la nage.
            if ancienne.en_l_air {
                transitions.push(world::opcodes::CMSG_MOVE_FALL_RESET);
            }
            transitions.push(world::opcodes::MSG_MOVE_START_SWIM);
        } else if ancienne.nage && !nouvelle.nage {
            transitions.push(world::opcodes::MSG_MOVE_STOP_SWIM);
        }
        // TSK-949 : decollage et atterrissage (`CMSG_MOVE_SET_FLY`), montee et descente en vol.
        if nouvelle.vol != ancienne.vol {
            transitions.push(world::opcodes::CMSG_MOVE_SET_FLY);
        }
        if nouvelle.monte && !ancienne.monte {
            transitions.push(world::opcodes::MSG_MOVE_START_ASCEND);
        } else if nouvelle.descend && !ancienne.descend {
            transitions.push(world::opcodes::MSG_MOVE_START_DESCEND);
        } else if (ancienne.monte || ancienne.descend) && !nouvelle.monte && !nouvelle.descend {
            transitions.push(world::opcodes::MSG_MOVE_STOP_ASCEND);
        }
        if nouvelle.en_l_air && !ancienne.en_l_air && !nouvelle.nage && !nouvelle.vol {
            etat.chute_depuis = Some(maintenant);
            etat.saut = Some(Saut {
                vitesse_z: nouvelle.vitesse_z,
                sin: last_orientation.sin(),
                cos: last_orientation.cos(),
                vitesse_xy: nouvelle.vitesse_xy,
            });
            transitions.push(world::opcodes::MSG_MOVE_JUMP);
        } else if ancienne.en_l_air && !nouvelle.en_l_air {
            transitions.push(world::opcodes::MSG_MOVE_FALL_LAND);
        }
        // Tourner sur place : l'orientation part aussi (sorts « cible pas en face », TSK-715).
        let immobile = !nouvelle.avant && !nouvelle.arriere && !nouvelle.gauche && !nouvelle.droite && !nouvelle.en_l_air;
        if immobile && transitions.is_empty() && (*last_orientation - etat.derniere_orientation_envoyee).abs() > 0.05 && *timer > 0.1 {
            transitions.push(world::opcodes::MSG_MOVE_SET_FACING);
        }
    }
    etat.intention = nouvelle;
    etat.orientation = *last_orientation;

    // TSK-819 : montee ou descente d'un transport : un battement part tout de suite (AzerothCore ajoute ou retire
    // le passager au premier paquet qui porte, ou ne porte plus, le drapeau).
    let bloc_de_transport = arrimage.as_ref().and_then(|a| a.envoi);
    let changements = arrimage.as_ref().map_or(0, |a| a.changements);
    if changements != etat.changements_d_arrimage {
        etat.changements_d_arrimage = changements;
        if transitions.is_empty() {
            transitions.push(world::opcodes::MSG_MOVE_HEARTBEAT);
        }
    }
    let chute_ms = etat.chute_depuis.map(|d| ((maintenant - d) * 1000.0) as u32).unwrap_or(0);
    let construire = |etat: &EtatAnnonce, flags: u32| MovementInfo {
        time_ms: 0, // horodate par le thread ecrivain (meme horloge que TIME_SYNC)
        x: wx,
        y: wy,
        z: wz,
        orientation: *last_orientation,
        // TSK-819 : passager d'un transport : MOVEMENTFLAG_ONTRANSPORT + GUID + pose locale (pas pour un vehicule pilote).
        transport: if mover.is_none() { bloc_de_transport } else { None },
        flags,
        fall_time_ms: chute_ms,
        saut: if flags & drapeaux::FALLING != 0 { etat.saut } else { None },
    };

    for opcode in &transitions {
        let flags = if *opcode == world::opcodes::MSG_MOVE_FALL_LAND { etat.drapeaux() & !drapeaux::FALLING } else { etat.drapeaux() };
        let info = construire(&etat, flags);
        let _ = handle.commands_tx.send(match mover {
            Some(guid) => WorldCommand::MouvementDuMover { guid, opcode: *opcode, info },
            None => WorldCommand::Mouvement { opcode: *opcode, info },
        });
        etat.derniere_orientation_envoyee = *last_orientation;
        *timer = 0.0;
    }
    if !nouvelle.en_l_air || nouvelle.nage {
        etat.chute_depuis = None;
        if !nouvelle.en_l_air {
            etat.saut = None;
        }
    }
    *last_world_xy = Some((wx, wy));

    // ---- Battement : l'etat courant toutes les 0,5 s (visibilite de grille, TSK-107/108).
    *timer += time.delta_secs();
    // TSK-1001 : une image qui a dure plus d'une seconde (gel, chargement) est un temps saute
    // (`CMSG_MOVE_TIME_SKIPPED`), que le serveur rediffuse.
    if time.delta_secs() > 1.0 {
        // GUID 0 : le thread ecrivain met celui du joueur.
        let _ = handle.commands_tx.send(WorldCommand::MoveTimeSkipped { guid: mover.unwrap_or(0), millisecondes: (time.delta_secs() * 1000.0) as u32 });
    }
    if *timer < MOVE_SEND_INTERVAL_SECS {
        return;
    }
    *timer = 0.0;

    // TSK-085 (diagnostic) : mis à jour même si aucun mouvement réel --
    // sert juste de référence pour la distance loguée à chaque spawn.
    player_pos.0 = Some(Vec3::new(wx, wy, wz));

    let info = construire(&etat, etat.drapeaux());
    etat.derniere_orientation_envoyee = *last_orientation;
    let _ = handle.commands_tx.send(match mover {
        Some(guid) => WorldCommand::MouvementDuMover { guid, opcode: world::opcodes::MSG_MOVE_HEARTBEAT, info },
        None => WorldCommand::Move(info),
    });
}

#[cfg(test)]
mod tsk715_orientation {
    use super::*;
    use crate::camera_follow::M2_YAW_OFF;

    /// Un personnage tourné vers une cible envoie l'orientation qui pointe sur
    /// elle, quel que soit le dernier déplacement.
    #[test]
    fn l_orientation_envoyee_est_celle_du_personnage() {
        let origine = (0.0, 0.0);
        for cible_monde in [(10.0f32, 0.0f32), (0.0, 10.0), (-7.0, -7.0), (3.0, -9.0)] {
            let attendu = cible_monde.1.atan2(cible_monde.0).rem_euclid(std::f32::consts::TAU);
            // Même formule que l'avatar qui marche vers un point de scène.
            let scene = quest3d_world::coords::to_scene(cible_monde.0, cible_monde.1, 0.0, origine.0, origine.1);
            let lacet = (-scene.x).atan2(-scene.z) + M2_YAW_OFF;
            let o = orientation_serveur(Quat::from_rotation_y(lacet), M2_YAW_OFF);
            let ecart = (o - attendu).abs().min(std::f32::consts::TAU - (o - attendu).abs());
            assert!(ecart < 1e-4, "cible {cible_monde:?} : {o} au lieu de {attendu}");
        }
    }
}

/// TSK-607 : coupure du socket en jeu puis reconnexion, de bout en bout : serveur local, fil reseau
/// du client (`quest3d_net::world::spawn`), `world_events_system` reel, retour au menu et menage de
/// sortie (`oublier_la_session_system`). Sans fenetre ni rendu.
#[cfg(test)]
mod tsk607_coupure {
    use super::*;
    use crate::net_entities::{PlayerStats, QuestLog, QuestgiverStatuses};
    use bevy::state::app::StatesPlugin;
    use quest3d_net::world::update_object::ObjectUpdate;
    use quest3d_net::world::{CharCreateRequest, CharCreateResult};
    use quest3d_serveur::{Config, Serveur};
    use std::path::Path;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    /// Etat du joueur local tenu comme `apply_object_updates_system` (file videe, champs du joueur
    /// fusionnes) ; `temoin` n'est jamais remis a zero (ce que faisait le client avant) ; `.1` compte
    /// les blocs de creation du joueur local qui ont passe l'arbitrage.
    #[derive(Resource, Default)]
    struct Temoin(PlayerStats, usize);

    fn fusionner_le_joueur(mut pending: ResMut<PendingObjectUpdates>, local: Res<LocalPlayerGuid>, mut stats: ResMut<PlayerStats>, mut temoin: ResMut<Temoin>) {
        for u in pending.0.drain(..) {
            if let ObjectUpdate::Create { guid, fields, .. } | ObjectUpdate::Values { guid, fields } = &u {
                if *guid == local.0 && local.0 != 0 {
                    stats.merge(fields);
                    temoin.0.merge(fields);
                    if matches!(u, ObjectUpdate::Create { .. }) {
                        temoin.1 += 1;
                    }
                }
            }
        }
    }

    fn application(handle: quest3d_net::world::WorldHandle) -> App {
        let mut app = App::new();
        app.add_plugins(StatesPlugin).init_state::<AppState>();
        app.add_message::<crate::sound_system::SoundEvent>();
        app.insert_resource(WorldConnection { handle: Mutex::new(Some(handle)) });
        app.insert_resource(crate::CursorCaptured(true));
        app.init_resource::<WorldStatusRes>()
            .init_resource::<PendingObjectUpdates>()
            .init_resource::<PendingCombatEvents>()
            .init_resource::<PendingGossipEvents>()
            .init_resource::<PendingInventoryErrors>()
            .init_resource::<crate::net_entities::MortsDetruits>()
            .init_resource::<crate::loot_ui::PendingLootEvents>()
            .init_resource::<crate::livre_lua::LivreHote>()
            .init_resource::<crate::spell_ui::Spellbook>()
            .init_resource::<crate::spell_ui::TrainerWindowState>()
            .init_resource::<crate::noeuds_recolte::GabaritsObjets>()
            .init_resource::<crate::vendor_ui::VendorWindowState>()
            .init_resource::<crate::mail_ui::MailWindowState>()
            .init_resource::<crate::bank_ui::BankWindowState>()
            .init_resource::<crate::bank_ui::GuildBankWindowState>()
            .init_resource::<crate::net_entities::CombatLog>()
            .init_resource::<crate::resurrect::ResurrectionProposee>()
            .init_resource::<crate::sessions::Possession>()
            .init_resource::<crate::factions::PlayerReputations>()
            .init_resource::<QuestgiverStatuses>()
            .init_resource::<QuestLog>()
            .init_resource::<NameCache>()
            .init_resource::<LocalPlayerAppearance>()
            .init_resource::<LocalPlayerGuid>()
            .init_resource::<ServerLoginPos>()
            .init_resource::<SpawnConfig>()
            .init_resource::<CharCreateStatusRes>()
            .init_resource::<CharDeleteStatusRes>()
            .init_resource::<crate::role_icons::RoleIconState>()
            .init_resource::<PlayerStats>()
            .init_resource::<crate::echecs_de_sort::ErreursUi>()
            .init_resource::<Temoin>();
        app.add_systems(Update, (world_events_system, fusionner_le_joueur, revenir_au_menu_apres_coupure_system.run_if(crate::monde_se_monte)).chain());
        app.add_systems(OnExit(AppState::InGame), crate::net_entities::oublier_la_session_system);
        app.add_systems(OnTransition { exited: AppState::Loading, entered: AppState::MainMenu }, crate::net_entities::oublier_la_session_system);
        app
    }

    fn tourner_jusqu_a(app: &mut App, quoi: &str, mut f: impl FnMut(&mut App) -> bool) {
        let fin = Instant::now() + Duration::from_secs(10);
        loop {
            app.update();
            if f(app) {
                return;
            }
            assert!(Instant::now() < fin, "jamais atteint : {quoi}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn ouvrir(serveur: &Serveur) -> quest3d_net::world::WorldHandle {
        let auth = quest3d_net::auth::handler::authenticate("127.0.0.1", serveur.port_auth(), "test", "SECRET").expect("authentification");
        quest3d_net::world::spawn("127.0.0.1".into(), serveur.port_monde(), "test".into(), auth.session_key, 1)
    }

    fn choisir(app: &mut App, nom: &str) -> u64 {
        let mut guid = 0;
        tourner_jusqu_a(app, "liste des personnages", |app| {
            if let WorldStatus::SelectingCharacter(liste) = &app.world().resource::<WorldStatusRes>().0 {
                guid = liste.iter().find(|c| c.name.eq_ignore_ascii_case(nom)).map(|c| c.guid).unwrap_or(0);
            }
            guid != 0
        });
        app.world().resource::<WorldConnection>().send(WorldCommand::SelectCharacter(guid));
        tourner_jusqu_a(app, "entree en jeu et bloc de creation du joueur", |app| {
            app.world().resource::<LocalPlayerGuid>().0 == guid && app.world().resource::<PlayerStats>().level.is_some()
        });
        guid
    }

    /// Le menage de sortie vide les files pas encore appliquees (le vrai `apply_object_updates_system`
    /// a un budget par image) et l'arbitrage ; il garde les noms.
    #[test]
    fn tsk607_le_menage_de_sortie_vide_les_files_et_l_arbitrage() {
        let mut app = App::new();
        app.init_resource::<PendingObjectUpdates>().init_resource::<PendingCombatEvents>().init_resource::<PendingInventoryErrors>().init_resource::<PlayerStats>().init_resource::<NameCache>().init_resource::<crate::sessions::Possession>();
        let w = app.world_mut();
        let fantome = ObjectUpdate::Create { guid: 0xF130_0000_0000_9999, object_type: quest3d_net::world::update_object::ObjectType::Unit, position: None, fields: Default::default() };
        w.resource_mut::<PendingObjectUpdates>().0.push_back(fantome);
        w.resource_mut::<PendingInventoryErrors>().0.push_back(3);
        w.resource_mut::<PlayerStats>().backpack_items[0] = Some(0x4000_0000_0000_0101);
        w.resource_mut::<crate::sessions::Possession>().0.insert(0xF130_0000_0000_9999, 1);
        w.resource_mut::<NameCache>().item_guid_to_entry.insert(0x4000_0000_0000_0101, 2589);
        w.resource_mut::<NameCache>().players.insert(7, "Ami".into());
        w.run_system_cached(crate::net_entities::oublier_la_session_system).unwrap();
        let w = app.world();
        assert!(w.resource::<PendingObjectUpdates>().0.is_empty());
        assert!(w.resource::<PendingInventoryErrors>().0.is_empty());
        assert_eq!(w.resource::<PlayerStats>().backpack_items, [None; 16]);
        assert!(w.resource::<crate::sessions::Possession>().0.is_empty());
        assert!(w.resource::<NameCache>().item_guid_to_entry.is_empty());
        assert_eq!(w.resource::<NameCache>().players.get(&7).map(String::as_str), Some("Ami"), "les noms restent");
        // La file des refus d'inventaire est bornee et produit le message rouge.
        let mut file = PendingInventoryErrors::default();
        let mut erreurs = crate::echecs_de_sort::ErreursUi::default();
        let refus = quest3d_net::world::messages_p0::InventoryFailure { error_code: 3, item_guid: 0, item2_guid: 0, bag_type_subclass: 0, detail: Default::default() };
        for _ in 0..100 {
            noter_l_echec_d_inventaire(&refus, &mut file, Some(&mut erreurs));
        }
        assert_eq!(file.0.len(), 32);
        assert_eq!(erreurs.0.len(), 100);
        assert!(erreurs.0.iter().all(|e| e == "ERR_WRONG_SLOT"));
    }

    #[test]
    fn tsk607_coupure_en_jeu_retour_au_menu_puis_reconnexion_sans_fantome() {
        // TSK-1450 : les bases AzerothCore se construisent chez le joueur (absentes du depot public).
        if !Path::new(env!("CARGO_MANIFEST_DIR")).join("tests_data/acore/elwynn.sqlite").exists() {
            eprintln!("tests_data/acore/elwynn.sqlite absent : test ignore");
            return;
        }
        let dossier = std::env::temp_dir().join(format!("quest3d-tsk607-client-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dossier);
        let config = Config {
            port_auth: 0,
            port_monde: 0,
            comptes: vec![("Test".into(), "secret".into())],
            fichier_des_personnages: dossier.join("personnages.json"),
            base: Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests_data/acore/elwynn.sqlite")),
            ..Config::default()
        };
        let serveur = Serveur::demarrer(config).expect("serveur");
        // Deux personnages du meme compte : un guerrier et un mage.
        {
            let auth = quest3d_net::auth::handler::authenticate("127.0.0.1", serveur.port_auth(), "test", "SECRET").expect("authentification");
            let mut en_attente = quest3d_net::world::socket::connect_and_enum("127.0.0.1", serveur.port_monde(), "test", &auth.session_key, 1).expect("monde");
            for (nom, class) in [("guerrier", 1u8), ("mage", 8u8)] {
                let demande = CharCreateRequest { name: nom.into(), race: 1, class, gender: 0, skin: 1, face: 2, hair_style: 3, hair_color: 4, facial_hair: 5 };
                assert_eq!(en_attente.create_character(&demande).expect("creation"), CharCreateResult::Success);
            }
        }

        // Session 1 : le guerrier, un objet dans le sac, en jeu.
        let mut app = application(ouvrir(&serveur));
        let guerrier = choisir(&mut app, "guerrier");
        tourner_jusqu_a(&mut app, "chargement apres l'entree en jeu", |app| *app.world().resource::<State<AppState>>().get() == AppState::Loading);
        app.world_mut().resource_mut::<NextState<AppState>>().set(AppState::InGame);
        app.world().resource::<WorldConnection>().send(WorldCommand::SendChatMessage { chat_type: 1, language: 7, target: None, text: ".additem 2589 3".into() });
        tourner_jusqu_a(&mut app, "objet dans la premiere case du sac", |app| app.world().resource::<PlayerStats>().backpack_items[0].is_some_and(|g| g != 0));
        assert_eq!(*app.world().resource::<State<AppState>>().get(), AppState::InGame);

        // Coupure brutale cote serveur : retour a l'avant-jeu, statut et menage.
        assert!(serveur.etat.couper_la_session(guerrier));
        tourner_jusqu_a(&mut app, "retour au menu apres la coupure", |app| *app.world().resource::<State<AppState>>().get() == AppState::MainMenu);
        let monde = app.world();
        assert!(matches!(&monde.resource::<WorldStatusRes>().0, WorldStatus::Disconnected(r) if !r.is_empty()), "le statut garde la raison pour la boite d'etat");
        assert!(monde.resource::<WorldConnection>().handle.lock().unwrap().is_none(), "la session morte est lachee");
        assert!(!monde.resource::<crate::CursorCaptured>().0, "curseur rendu");
        assert!(monde.resource::<PendingObjectUpdates>().0.is_empty(), "plus de bloc de l'ancienne session en file");
        assert!(monde.resource::<crate::sessions::Possession>().0.is_empty(), "arbitrage remis a zero");
        assert_eq!(monde.resource::<PlayerStats>().backpack_items, [None; 16]);
        assert!(monde.resource::<NameCache>().item_guid_to_entry.is_empty());
        // Le menu ne repart pas en boucle : un second tour ne change rien.
        app.update();
        assert_eq!(*app.world().resource::<State<AppState>>().get(), AppState::MainMenu);

        // Session 2, meme processus : le mage (sac vide).
        *app.world().resource::<WorldConnection>().handle.lock().unwrap() = Some(ouvrir(&serveur));
        app.world_mut().resource_mut::<WorldStatusRes>().0 = WorldStatus::Connecting;
        let createurs_avant = app.world().resource::<Temoin>().1;
        let mage = choisir(&mut app, "mage");
        assert_ne!(mage, guerrier);
        let stats = app.world().resource::<PlayerStats>();
        assert_eq!(stats.backpack_items, [None; 16], "aucun objet fantome du guerrier dans le sac du mage");
        assert_eq!(stats.visible_item_entries[15], Some(35), "baton du mage en main droite");
        // Sans la remise a zero (temoin), la case du guerrier serait restee.
        let temoin = app.world().resource::<Temoin>();
        assert!(temoin.0.backpack_items[0].is_some_and(|g| g != 0), "le temoin non remis a zero garde l'objet fantome");
        assert_eq!(temoin.1, createurs_avant + 1, "le bloc de creation du mage passe l'arbitrage");

        // Session 3 : retour du guerrier. Son bloc de creation passe l'arbitrage (sinon jete : meme GUID
        // que dans la session 1) et rend son objet.
        assert!(serveur.etat.couper_la_session(mage));
        tourner_jusqu_a(&mut app, "retour au menu", |app| *app.world().resource::<State<AppState>>().get() == AppState::MainMenu);
        *app.world().resource::<WorldConnection>().handle.lock().unwrap() = Some(ouvrir(&serveur));
        app.world_mut().resource_mut::<WorldStatusRes>().0 = WorldStatus::Connecting;
        choisir(&mut app, "guerrier");
        tourner_jusqu_a(&mut app, "objet du guerrier revenu", |app| app.world().resource::<PlayerStats>().backpack_items[0].is_some_and(|g| g != 0));
    }
}

/// La fiche d'un objet (`SMSG_ITEM_QUERY_SINGLE_RESPONSE`) rangee dans le cache des noms et la base
/// locale. TSK-991 decision 22 : sortie telle quelle de `world_events_system`, appelee aussi pour les
/// fiches demandees par la session 2 (sacs et butin du joueur 2), communes aux deux joueurs.
pub fn ranger_la_fiche_d_objet(name_cache: &mut crate::net_entities::NameCache, info: quest3d_net::world::name_query::ItemQueryInfo, world_db: Option<&crate::world_db::WorldDatabase>) {
    if let Some(prix) = info.sell_price {
        name_cache.item_sell_price.insert(info.entry, prix);
    }
    if let Some(pile) = info.stackable {
        name_cache.item_stackable.insert(info.entry, pile);
    }
    if info.totem_category != 0 {
        name_cache.item_totem_category.insert(info.entry, info.totem_category);
    }
    let item = crate::net_entities::ItemInfo {
        name: info.name,
        quality: info.quality as u8,
        class: info.class,
        subclass: info.subclass,
        inventory_type: info.inventory_type,
        display_id: info.display_id,
        item_level: info.item_level,
        required_level: info.required_level,
        stats: info.stats,
        armor: info.armor,
        damage: info.damage,
        delay_ms: info.delay_ms,
        max_durability: info.max_durability,
        socket_colors: info.socket_colors,
        gem_properties: info.gem_properties,
        page_text: info.page_text.unwrap_or(0),
        page_material: info.page_material.unwrap_or(0),
        spells: info.spells.clone(),
        details: info.details.clone(),
        du_serveur: true,
    };
    if let Some(db) = world_db {
        db.save_item(info.entry, &item);
    }
    name_cache.items.insert(info.entry, item);
}
