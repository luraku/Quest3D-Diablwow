// QN-6 -- table de dispatch des paquets entrants (GameHandler-lite,
// mouvement+entités en V1, reste en no-op skip).
//
// Architecture : un thread de connexion fait tout le handshake bloquant
// (`socket::connect_and_enum`/`finish_login`), puis se scinde en un thread lecteur et un
// thread écrivain (même précédent thread+mpsc+`Mutex<Option<Receiver>>`
// qu'utilise déjà `connection.rs` pour rester `Send + Sync` en `Resource`
// Bevy). Le thread lecteur dispatche chaque paquet reçu par opcode vers un
// `WorldEvent` (parsing QN-8 pour UPDATE_OBJECT, sinon no-op skip -- le
// reste des ~1400 opcodes WotLK n'est pas géré ici, seulement ceux dont ce
// client a besoin). Le budget "par frame" est appliqué côté consommateur
// (le système Bevy qui vide le channel), pas ici -- voir `main.rs`.

#[cfg(not(target_arch = "wasm32"))]
use std::sync::mpsc::channel;
use std::sync::mpsc::{Receiver, Sender};

use web_time::Instant;

#[cfg(target_arch = "wasm32")]
pub use super::dispatch_wasm::spawn;

use crate::packet::Packet;

use super::combat::{
    build_attack_stop, build_attack_swing, build_set_selection, parse_attack_start,
    parse_attack_stop, parse_attacker_state_update, parse_cast_failed, parse_spell_go, parse_spell_start,
    CombatEvent,
};
use super::gossip::{
    build_gossip_hello, build_gossip_select_option, build_questgiver_accept_quest,
    build_questgiver_choose_reward, build_questgiver_complete_quest, build_questgiver_hello,
    build_questgiver_query_quest, build_questgiver_request_reward, build_questgiver_status_query,
    parse_gossip_message, parse_quest_details, parse_quest_offer_reward,
    parse_quest_request_items, parse_questgiver_quest_list, parse_questgiver_status,
    GossipMessage, QuestDetails, QuestOfferReward, QuestRequestItems,
};
use super::loot::{
    build_autostore_loot_item, build_loot_money, build_loot_query, build_loot_release,
    parse_loot_removed, parse_loot_response, LootResponse,
};
use super::monster_move::parse_monster_move;
use super::movement::MovementInfo;
use super::multiple_moves::parse_multiple_moves;
use super::name_query::{
    build_creature_query, build_gameobject_query, build_item_query, build_name_query, parse_creature_query_response,
    parse_gameobject_query_response, parse_item_query_response, parse_name_query_response, GameObjectInfo, ItemQueryInfo,
};
use super::opcodes;
use super::socket::{self, CharacterSummary, WorldEntryPoint};
use super::update_object::{
    parse_compressed_update_object, parse_incoming_movement, parse_update_object, ObjectUpdate, UpdateFields,
};

/// TSK-807 : gestes du joueur envers l'ecurie et son familier.
#[derive(Debug, Clone, PartialEq)]
pub enum OrdreEcurie {
    Lister(u64),
    MettreEnEcurie(u64),
    Rappeler(u64, u32),
    Echanger(u64, u32),
    AcheterEmplacement(u64),
    Abandonner(u64),
    Renommer(u64, String),
}

/// TSK-1202 : envoi d'un paquet du monde, par TCP (bureau) ou par WebSocket (navigateur).
pub(crate) trait EnvoiMonde {
    fn send(&mut self, opcode: u16, payload: &[u8]) -> Result<(), socket::WorldError>;
}

impl EnvoiMonde for socket::WorldWriteHalf {
    fn send(&mut self, opcode: u16, payload: &[u8]) -> Result<(), socket::WorldError> {
        socket::WorldWriteHalf::send(self, opcode, payload)
    }
}

/// TSK-999 : envoie un paquet construit sur la moitie d'ecriture.
fn envoyer_paquet<W: EnvoiMonde>(write_half: &mut W, packet: Packet) -> Result<(), socket::WorldError> {
    write_half.send(packet.opcode, &packet.data)
}

/// TSK-998 : publie le resultat d'un service de personnage et, sur un succes, la liste rafraichie.
/// Rend `false` si l'hote n'ecoute plus.
#[cfg(not(target_arch = "wasm32"))]
fn service_de_personnage(pending: &mut socket::PendingWorldSession, resultat: Result<super::personnage::EvenementPersonnage, socket::WorldError>, events_tx: &std::sync::mpsc::Sender<WorldEvent>) -> bool {
    use super::personnage::{EvenementPersonnage as E, REPONSE_SUCCES};
    match resultat {
        Ok(e) => {
            let succes = matches!(&e, E::Renomme { code, .. } | E::Personnalise { code, .. } | E::FactionOuRaceChangee { code, .. } if *code == REPONSE_SUCCES);
            if events_tx.send(WorldEvent::Personnage(e)).is_err() {
                return false;
            }
            if succes && pending.refresh_char_enum().is_ok() && events_tx.send(WorldEvent::Characters(pending.characters.clone())).is_err() {
                return false;
            }
            true
        }
        Err(e) => events_tx.send(WorldEvent::ConnectFailed(e.to_string())).is_ok(),
    }
}

#[derive(Debug)]
pub enum WorldEvent {
    /// Liste des personnages du compte, reçue juste après SMSG_CHAR_ENUM --
    /// l'écran de connexion (`connection.rs`) l'affiche et répond avec
    /// `WorldCommand::SelectCharacter` pour terminer le login. Le thread de
    /// handshake bloque entre les deux (voir `spawn`).
    Characters(Vec<CharacterSummary>),
    /// TSK-145 -- résultat de `WorldCommand::CreateCharacter`, affiché sur
    /// l'écran de connexion. Un succès est immédiatement suivi d'un nouvel
    /// événement `Characters` (liste rafraîchie côté serveur).
    CharCreateResult(socket::CharCreateResult),
    /// TSK-407 -- résultat de `WorldCommand::DeleteCharacter`, affiché sur
    /// l'écran de sélection de personnage. Un succès est immédiatement suivi
    /// d'un nouvel événement `Characters` (liste rafraîchie côté serveur).
    CharDeleteResult(socket::CharDeleteResult),
    /// TSK-998 : resultat d'un service de personnage (renommage, personnalisation, faction, race)
    /// a la selection, ou des noms declines en jeu. Un succes a la selection est suivi de `Characters`.
    Personnage(super::personnage::EvenementPersonnage),
    /// Handshake terminé, "in world".
    Connected { entry: WorldEntryPoint, player_guid: u64, characters: Vec<CharacterSummary> },
    ConnectFailed(String),
    Object(Box<ObjectUpdate>),
    /// TSK-082 volet 2 -- attaque en cours/arrêtée entre deux GUIDs connus.
    Combat(Box<CombatEvent>),
    /// TSK-103 -- menu de dialogue PNJ (SMSG_GOSSIP_MESSAGE) ou liste de
    /// quêtes seule (SMSG_QUESTGIVER_QUEST_LIST, même forme de données).
    Gossip(GossipMessage),
    /// TSK-544 -- texte d'accueil d'un dialogue (SMSG_NPC_TEXT_UPDATE).
    NpcText { text_id: u32, masculin: String, feminin: String },
    /// TSK-544 -- fiche d'une quete pour le journal (SMSG_QUEST_QUERY_RESPONSE).
    QuestQueryResponse(Box<super::gossip::QuestQueryResponse>),
    /// TSK-103 -- fermeture de la fenêtre de dialogue côté serveur.
    GossipComplete,
    /// TSK-103 -- détails d'une quête (SMSG_QUESTGIVER_QUEST_DETAILS).
    QuestDetails(Box<QuestDetails>),
    /// TSK-168 -- dialogue de récompense / complétion (SMSG_QUESTGIVER_OFFER_REWARD).
    QuestOfferReward(Box<QuestOfferReward>),
    /// TSK-369 -- quête validée côté serveur (SMSG_QUESTGIVER_QUEST_COMPLETE 0x191), à retirer
    /// du `QuestLog` local. Le journal se met normalement aussi à jour via `UPDATE_OBJECT`
    /// (champs quest_log génériques), mais ce paquet est le signal explicite/immédiat du
    /// serveur -- s'appuyer dessus évite un délai/désync si l'UPDATE_OBJECT arrive plus tard.
    /// TSK-760 : porte aussi le contenu du paquet (`Player::SendQuestReward`).
    QuestComplete { quest_id: u32, xp: u32, money: u32, honor: u32, bonus_talents: u32, arena_points: u32 },
    /// TSK-744 -- liste de toutes les quêtes complétées par le joueur (SMSG_QUERY_QUESTS_COMPLETED_RESPONSE 0x501).
    QuestsCompleted(Vec<u32>),
    /// TSK-365 -- rendu de quête refusé par le serveur (SMSG_QUESTGIVER_QUEST_INVALID 0x18F) --
    /// assertion négative consommée par le harnais de test E2E (scénario `quest_turnin`).
    /// TSK-760 : `reason` est le motif u32 du paquet (`INVALIDREASON_*`).
    QuestInvalid { reason: u32 },
    /// TSK-173 -- dialogue de progression / rendu intermédiaire (SMSG_QUESTGIVER_REQUEST_ITEMS).
    QuestRequestItems(QuestRequestItems),
    /// TSK-123 -- statut !/? d'un PNJ donneur de quête (SMSG_QUESTGIVER_STATUS).
    QuestgiverStatus { npc_guid: u64, status: u8 },
    /// TSK-082 (suite) -- nom lisible d'un joueur (SMSG_NAME_QUERY_RESPONSE),
    /// réponse à `WorldCommand::QueryPlayerName`.
    PlayerName { guid: u64, name: String },
    /// TSK-779 -- classe d'un joueur, lue dans la meme reponse que son nom.
    PlayerClasse { guid: u64, classe: u8 },
    /// TSK-984 suite : race et sexe (0 homme, 1 femme) de la meme reponse, pour les sons d'emote.
    PlayerIdentite { guid: u64, race: u8, sexe: u8 },
    /// TSK-082 (suite) -- nom lisible d'une créature, partagé par entrée
    /// (template), pas par instance/GUID (SMSG_CREATURE_QUERY_RESPONSE),
    /// réponse à `WorldCommand::QueryCreatureName`.
    CreatureName { entry: u32, name: String },
    /// TSK-760 -- template complet (`SMSG_CREATURE_QUERY_RESPONSE`), émis avec `CreatureName`.
    CreatureTemplate(Box<super::messages_p0::CreatureTemplate>),
    /// TSK-195 -- informations et nom d'un objet (SMSG_ITEM_QUERY_SINGLE_RESPONSE 0x058),
    /// réponse à `WorldCommand::QueryItem`.
    /// TSK-632 : en boite. Le modele complet d'un objet (caracteristiques,
    /// degats, durabilite) depasse a lui seul la taille que TSK-597 impose a
    /// l'enumeration entiere.
    ItemInfo(Box<ItemQueryInfo>),
    /// TSK-757 -- gabarit d'un objet de jeu (SMSG_GAMEOBJECT_QUERY_RESPONSE), en boite (24 champs).
    GameObjectInfo(Box<GameObjectInfo>),
    /// TSK-187 -- contenu d'un butin reçu du serveur (SMSG_LOOT_RESPONSE 0x160).
    Loot(LootResponse),
    /// TSK-688 -- une page de livre (SMSG_PAGE_TEXT_QUERY_RESPONSE 0x05B).
    PageDeTexte(super::livre::PageDeTexte),
    /// TSK-688 -- le corps d'une lettre (SMSG_ITEM_TEXT_QUERY_RESPONSE 0x244).
    TexteDObjet(String),
    /// TSK-688 -- le serveur refuse la lecture (SMSG_READ_ITEM_FAILED 0x0AF), GUID de l'objet.
    LectureRefusee(u64),
    /// TSK-688 -- le serveur accepte la lecture (SMSG_READ_ITEM_OK 0x0AE), GUID de l'objet.
    LectureAcceptee(u64),
    /// TSK-187 -- confirmation de retrait d'un objet looté (SMSG_LOOT_REMOVED 0x162).
    LootRemoved(u8),
    /// TSK-628 -- Reputations connues a l'entree en jeu, indexees par
    /// `ReputationListID` (SMSG_INITIALIZE_FACTIONS 0x122).
    InitialFactions(Vec<super::factions::FactionStanding>),
    /// TSK-1297 -- Cata 4.4 : reputations a l'entree en jeu par identifiant de faction (`Faction.ID`, drapeaux,
    /// valeur) ; le jeu les range par `ReputationListID` avec sa table `Faction`.
    FactionsParIdentifiant(Vec<(u32, u16, i32)>),
    /// TSK-628 -- Standings modifies en cours de jeu, par `ReputationListID`
    /// (SMSG_SET_FACTION_STANDING 0x124).
    FactionStandings(Vec<(u32, i32)>),
    /// TSK-628 -- Une faction devient visible dans l'onglet
    /// (SMSG_SET_FACTION_VISIBLE 0x123).
    FactionVisible { rep_list_id: u32, visible: bool },
    /// TSK-628 -- Etat de guerre confirme par le serveur
    /// (SMSG_SET_FACTION_ATWAR 0x313).
    FactionAtWar { rep_list_id: u32, at_war: bool },
    /// TSK-180 -- Liste des sorts initiaux connus (SMSG_INITIAL_SPELLS 0x12A).
    InitialSpells(Vec<u32>),
    /// TSK-760 -- recharges en cours à la connexion, même paquet que `InitialSpells`.
    InitialSpellCooldowns(Vec<super::messages_p0::InitialSpellCooldown>),
    /// TSK-781 : recharges annoncees apres un lancement (sort, millisecondes).
    /// `guid` : le lanceur (le joueur, ou son familier : ses recharges ne sont pas celles du joueur).
    SpellCooldown { guid: u64, paires: Vec<(u32, u32)> },
    /// TSK-781 : recharge levee par le serveur.
    CooldownCleared(u32),
    /// TSK-566 -- Contenu des barres d'action côté serveur (SMSG_ACTION_BUTTONS 0x129).
    ActionButtons(Vec<(u8, super::spell::ActionButton)>),
    /// TSK-645 -- Talents appris et points libres (SMSG_TALENTS_INFO 0x4C0).
    TalentsInfo(super::talents::TalentsInfo),
    /// TSK-807 : talents du familier (variante familier de `SMSG_TALENTS_INFO`).
    TalentsFamilier(super::talents::TalentsFamilier),
    /// TSK-837 : un maitre propose de remettre les talents a zero (`MSG_TALENT_WIPE_CONFIRM`), GUID et cout en cuivre.
    ProposeRemiseAZero { npc_guid: u64, cout: u32 },
    /// TSK-741 -- cinematique du moteur demandee par le serveur (`SMSG_TRIGGER_CINEMATIC`).
    TriggerCinematic(u32),
    /// TSK-741 -- film demande par le serveur (`SMSG_TRIGGER_MOVIE`).
    TriggerMovie(u32),
    /// TSK-180 -- Nouveau sort appris (SMSG_LEARNED_SPELL 0x12B).
    LearnedSpell(u32),
    /// TSK-180 -- Sort oublié / retiré (SMSG_REMOVED_SPELL 0x203).
    RemovedSpell(u32),
    /// TSK-180 -- Liste d'apprentissage d'un entraîneur (SMSG_TRAINER_LIST 0x1B1).
    TrainerList(super::spell::TrainerList),
    /// TSK-210 -- Articles vendus par un marchand (SMSG_LIST_INVENTORY 0x19F).
    VendorList(super::vendor::VendorList),
    /// TSK-288 -- Météo dynamique (SMSG_WEATHER 0x2F4).
    Weather { weather_type: u32, grade: f32, abrupt: bool },
    /// TSK-1353 : Cata, phases du joueur (`SMSG_PHASE_SHIFT_CHANGE`) : identifiants de phase, cartes de remplacement de
    /// terrain visibles (`Map.ID`), phases d'affichage de la carte du monde. Jamais emis en 3.3.5a.
    PhasesCata { phases: Vec<u16>, cartes_visibles: Vec<u16>, phases_de_carte: Vec<u16> },
    /// TSK-288 -- Heure du serveur (SMSG_LOGIN_SETTIMESPEED 0x042).
    GameTime { game_time: u32, speed: f32 },
    /// TSK-813 -- minuterie du serveur : souffle, fatigue, feu.
    MirrorTimer(super::mirror_timer::MirrorTimerEvent),
    /// TSK-811 -- un modificateur de sort (talent, aura) : coût, incantation, recharge…
    /// Un paquet en porte plusieurs, d'où un événement par triplet.
    SpellModifier(super::spell_modifier::SpellModifier),
    /// TSK-105 -- Message de chat reçu (SMSG_MESSAGECHAT 0x096).
    ChatMessage(super::chat::ChatMessage),
    /// TSK-236 -- Mise à jour d'aura/buff/débuff (SMSG_AURA_UPDATE 0x496).
    Aura(super::auras::AuraUpdate),
    /// TSK-541 -- toutes les auras d'une unite (SMSG_AURA_UPDATE_ALL 0x495).
    AurasCompletes(u64, Vec<super::auras::AuraInfo>),
    /// TSK-503 -- Début de canalisation de sort (MSG_CHANNEL_START 0x139).
    ChannelStart(super::channel::ChannelStart),
    /// TSK-503 -- Mise à jour de la durée restante d'une canalisation
    /// (MSG_CHANNEL_UPDATE 0x13A) -- `remaining_ms == 0` signale sa fin.
    ChannelUpdate(super::channel::ChannelUpdate),
    /// Socket fermé/erreur de lecture -- fin du thread lecteur.
    Disconnected(String),
    /// TSK-382 -- Liaison d'auberge / point de foyer (SMSG_BINDPOINTUPDATE 0x155).
    BindPointUpdate { x: f32, y: f32, z: f32, map_id: u32, zone_id: u32 },
    /// TSK-781 -- `SMSG_BINDER_CONFIRM` : l'aubergiste (GUID) demande de confirmer la liaison du foyer.
    BinderConfirm(u64),
    /// TSK-382 -- Téléportation monde / changement de carte (SMSG_NEW_WORLD 0x03E).
    TeleportNewWorld { map_id: u32, x: f32, y: f32, z: f32, orientation: f32 },
    /// TSK-428 -- Mouvement forcé sur la même carte (MSG_MOVE_TELEPORT 0x0C5), ex.
    /// pierre de foyer. Le serveur bloque tout mouvement du joueur tant que
    /// `WorldCommand::TeleportAck` n'a pas été renvoyé (sémaphore de téléportation).
    ForcedTeleport { guid: u64, counter: u32, move_time: u32, x: f32, y: f32, z: f32, orientation: f32 },
    /// TSK-365 -- échec d'un mouvement d'objet équipement/sac (SMSG_INVENTORY_CHANGE_FAILURE
    /// 0x112) -- assertion négative consommée par le harnais de test E2E (scénario `equip_swap`).
    /// Seul le code d'erreur (premier octet) est extrait, le reste du payload (GUIDs concernés)
    /// n'étant pas nécessaire à l'assertion.
    /// TSK-760 : le paquet complet (GUID, sous-classe de sac, champs propres au code).
    InventoryChangeFailure { error_code: u8, detail: Box<super::messages_p0::InventoryFailure> },
    /// TSK-446 -- le serveur confirme l'ouverture d'une boîte aux lettres en réponse à
    /// `CMSG_GAMEOBJ_USE` (SMSG_SHOW_MAILBOX 0x297) -- porte le GUID de la boîte aux
    /// lettres, à réutiliser pour les commandes `GetMailList`/`SendMail`/`MailTake*` suivantes.
    ShowMailbox(u64),
    /// TSK-446 -- courriers reçus depuis une boîte aux lettres (SMSG_MAIL_LIST_RESULT 0x23B).
    MailList(super::mail::MailList),
    /// TSK-446 / TSK-548 -- résultat d'une opération de courrier
    /// (SMSG_SEND_MAIL_RESULT 0x239) : courrier, action (0 envoi, 1 argent
    /// pris, 2 objet pris, 3 retour, 4 suppression), erreur (0 = succès).
    /// Ordre d'AzerothCore `Player::SendMailResult` ; le premier champ est
    /// l'identifiant du courrier, pas le résultat.
    /// TSK-760 : champs conditionnels (`equip_error` si `error == 1`, objet pris si `action == 2`).
    SendMailResult { mail_id: u32, action: u32, error: u32, equip_error: Option<u32>, item_taken: Option<(u32, u32)> },
    /// TSK-760 -- `SMSG_DESTROY_OBJECT` : `on_death` déclenche `CGUnit_C::OnDeath()` côté client.
    ObjectDestroyed { guid: u64, on_death: bool },
    /// TSK-550 -- `SMSG_LOGOUT_RESPONSE` : refus (resultat non nul) ou
    /// deconnexion acceptee, immediate ou apres le delai de 20 s.
    LogoutResponse { result: u32, instant: bool },
    /// TSK-550 -- `SMSG_LOGOUT_COMPLETE` : le personnage a quitte le monde.
    LogoutComplete,
    /// TSK-654 -- `SMSG_LFG_PLAYER_INFO` : aleatoires ouverts, recompenses,
    /// donjons fermes a ce personnage.
    LfgInfosJoueur(super::lfg::LfgInfosJoueur),
    /// TSK-646 : mise a jour de file, proposition, verification des roles, vote.
    Lfg(super::lfg::EvenementLfg),
    /// TSK-1000 : reponses aux requetes et signalements restants (`world::requetes`).
    Requete(super::requetes::EvenementRequete),
    /// TSK-489 -- le serveur confirme l'ouverture de la banque personnelle en
    /// réponse à `CMSG_BANKER_ACTIVATE` (SMSG_SHOW_BANK 0x1B8). Le contenu des
    /// emplacements de banque arrive via les update fields du joueur
    /// (`PLAYER_FIELD_BANK_SLOT_1`/`PLAYER_FIELD_BANKBAG_SLOT_1`), pas ici.
    ShowBank(u64),
    /// TSK-489 -- résultat de l'achat d'un emplacement de sac de banque
    /// (SMSG_BUY_BANK_SLOT_RESULT 0x1BA).
    BuyBankSlotResult(u32),
    /// TSK-489 -- contenu (partiel ou complet) du coffre de guilde
    /// (SMSG_GUILD_BANK_LIST 0x3E8).
    GuildBankList(super::bank::GuildBankList),
    /// TSK-662 -- Carte des trajets de vol reçue (SMSG_SHOWTAXINODES 0x1A9).
    ShowTaxiNodes(super::taxi::ShowTaxiNodesData),
    /// TSK-662 -- Réponse de validation de vol (SMSG_ACTIVATETAXIREPLY 0x1AE).
    ActivateTaxiReply(u32),
    /// TSK-662 -- Statut du maître de vol (SMSG_TAXINODE_STATUS 0x1AB).
    TaxiNodeStatus { guid: u64, status: u8 },

    /// TSK-661 -- Ouverture de l'Hôtel des Ventes (MSG_AUCTION_HELLO 0x255).
    AuctionHello { guid: u64, house_id: u32, enabled: bool },
    /// TSK-661 -- Liste des objets de l'HV (SMSG_AUCTION_LIST_RESULT 0x25C).
    AuctionList(super::auction::AuctionListResult),
    /// TSK-661 -- Liste des objets mis en vente par le joueur (SMSG_AUCTION_OWNER_LIST_RESULT 0x25D).
    AuctionOwnerList(super::auction::AuctionListResult),
    /// TSK-661 -- Liste des enchères du joueur (SMSG_AUCTION_BIDDER_LIST_RESULT 0x265).
    AuctionBidderList(super::auction::AuctionListResult),
    /// TSK-661 -- Résultat de commande d'enchère (SMSG_AUCTION_COMMAND_RESULT 0x25B).
    AuctionCommandResult(super::auction::AuctionCommandResult),
    /// TSK-661 : notification de surenchere ou de vente.
    AvisHotel(super::auction::AvisHotel),
    /// TSK-656 -- Statut d'inscription JcJ / Champ de bataille (SMSG_BATTLEFIELD_STATUS 0x2D4).
    BattlefieldStatus(super::pvp::BattlefieldStatus),
    /// TSK-940 : etats du monde, scores, positions, liste des champs, cimetieres.
    Pvp(super::pvp::EvenementPvp),
    /// TSK-955 : gemmes, jeux d'equipement, barbier, donnees de compte, courrier, posture.
    Service(super::services::EvenementService),
    /// TSK-941 : vehicules.
    Vehicule(super::vehicule::EvenementVehicule),
    /// TSK-942 : sons, musique, lumiere forcee, phase, emotes textuelles, divers.
    Ambiance(super::ambiance::EvenementAmbiance),
    /// TSK-989 : animations des objets de jeu et degats des batiments destructibles.
    Gameobject(super::gameobjects::EvenementGameobject),
    /// TSK-950 : canaux de discussion.
    Canal(super::canaux::EvenementCanal),
    /// TSK-951 : suivi de quete, objets recus, points d'interet, statuts multiples.
    Quete(super::suivi_de_quete::EvenementDeQuete),
    /// TSK-952 : combo, runes, menace, cadres de rencontre.
    Classe(super::classes::EvenementDeClasse),
    /// TSK-664 -- Statut d'échange entre joueurs (SMSG_TRADE_STATUS 0x120).
    TradeStatus(super::trade::TradeStatusMessage),
    /// TSK-658 -- liste d'amis et d'ignores (SMSG_CONTACT_LIST).
    Contacts(super::social::ListeDeContacts),
    /// TSK-658 -- changement sur un contact (SMSG_FRIEND_STATUS).
    StatutAmi(super::social::StatutAmi),
    /// TSK-658 -- resultats de la recherche « Qui » (SMSG_WHO).
    ResultatQui(super::social::ResultatQui),
    /// TSK-779 -- reponse du serveur a un ordre de groupe, temps de jeu, jet de des.
    Groupe(super::groupe::EvenementGroupe),
    /// TSK-807 : barre d'actions du familier (`SMSG_PET_SPELLS`).
    BarreFamilier(super::familier::BarreFamilier),
    ModeFamilier(super::familier::ModeFamilier),
    /// TSK-992 : nom, sons, apprentissage et echecs du familier.
    Familier(super::familier::EvenementFamilier),
    /// TSK-993 : messages systeme, chat refuse, MOTD, MJ, heure, tutoriels, canaux.
    Systeme(super::systeme::EvenementSysteme),
    /// TSK-994 : objets (recharges, durees, enchantements, remboursement, durabilite, butin, marchand).
    Inventaire(super::inventaire::EvenementInventaire),
    /// TSK-995 : joueur (etats de mouvement imposes et diffuses, mort, exploration, POI, monture, peche, camera, divers).
    Joueur(super::joueur::EvenementJoueur),
    /// TSK-996 : fiche de la cible inspectee (`SMSG_INSPECT_TALENT`).
    InspectTalent(super::inspect::InspectTalent),
    /// TSK-807 : liste de l'ecurie (`MSG_LIST_STABLED_PETS`) et resultat d'un ordre.
    Ecurie(super::stable::ListeEcurie),
    ResultatEcurie(u8),
    /// TSK-788 : sauvegardes d'instance, reinitialisation, difficulte.
    Instance(super::instances::EvenementInstance),
    /// TSK-659 : roster, requete, invitation, evenements et resultats de guilde.
    Guilde(super::guilde::EvenementGuilde),
    /// TSK-668 : calendrier, invitations en attente, erreurs.
    Calendrier(super::calendrier::EvenementCalendrierReseau),
    // TSK-984 lot S : opcodes orphelins.
    /// `SMSG_CHAT_PLAYER_NOT_FOUND` : le destinataire d'un chuchotement n'existe pas.
    JoueurIntrouvable(String),
    /// `MSG_MINIMAP_PING` : un membre du groupe pointe la minimap (coordonnees relatives).
    PingMinimap { guid: u64, x: f32, y: f32 },
    /// `SMSG_WHOIS` : la reponse textuelle d'un `/whois` (MJ).
    Whois(String),
    // TSK-984 lot C.
    /// `SMSG_CLEAR_COOLDOWN` : la recharge d'un sort de cette unite est effacee (talent, proc).
    RechargeEffacee { spell_id: u32, guid: u64 },
    /// `SMSG_MODIFY_COOLDOWN` : la recharge d'un sort change de `delta_ms` (negatif : raccourcie).
    RechargeModifiee { spell_id: u32, guid: u64, delta_ms: i32 },
    /// `SMSG_SUPERCEDED_SPELL` : un rang appris remplace l'ancien dans le grimoire et la barre d'actions.
    SortRemplace { ancien: u32, nouveau: u32 },
    /// TSK-657 : hauts faits.
    HautFait(super::hauts_faits::EvenementHautFait),
    /// TSK-1300 : monnaies Cata 4.4 (`SMSG_SETUP_CURRENCY`, `SMSG_SET_CURRENCY`) : (monnaie, quantite) ; `tout` :
    /// la liste complete remplace l'ancienne.
    Monnaies { tout: bool, monnaies: Vec<(u32, i32)> },
    /// TSK-786 : refus de transfert, message de declencheur, transfert annonce.
    Declencheur(super::area_trigger::EvenementDeclencheur),
    /// TSK-660 -- ticket MJ : etat, file, resultat d'operation.
    Ticket(super::ticket::EvenementTicket),
    /// TSK-664 -- Détails étendus de l'échange (SMSG_TRADE_STATUS_EXTENDED 0x121).
    TradeStatusExtended(super::trade::TradeStatusExtended),
    /// TSK-663 -- Statistiques d'honneur du joueur inspecté (MSG_INSPECT_HONOR_STATS 0x2D6).
    InspectHonorStats(super::inspect::InspectHonorStats),
    /// TSK-663 -- Statistiques d'arène du joueur inspecté (MSG_INSPECT_ARENA_TEAMS 0x377).
    InspectArenaTeamStats(super::inspect::InspectArenaTeamStats),
    /// TSK-762 -- réponse à un `CMSG_PING` : latence aller-retour mesurée (ms).
    Pong { counter: u32, latency_ms: u32 },
    /// TSK-958 : en relecture, la position que le joueur avait envoyee (replace l'avatar).
    PositionRejouee { x: f32, y: f32, z: f32, orientation: f32 },
    /// TSK-762 -- vitesse imposée au joueur par le serveur (`SMSG_FORCE_*_CHANGE`) ;
    /// l'accusé correspondant est à renvoyer par `WorldCommand::SpeedAck`.
    ForcedSpeedChange(super::speed_change::ChangementDeVitesse),
    /// TSK-921 -- experience gagnee (`SMSG_LOG_XPGAIN`).
    GainDXp(super::progression::GainDXp),
    /// TSK-921 -- montee de niveau (`SMSG_LEVELUP_INFO`).
    MonteeDeNiveau(super::progression::MonteeDeNiveau),
    /// TSK-921 -- un lanceur propose une resurrection (`SMSG_RESURRECT_REQUEST`) ; repondre par
    /// `WorldCommand::ResurrectResponse`.
    DemandeDeResurrection(super::progression::DemandeDeResurrection),
    /// TSK-919 -- projection (`SMSG_MOVE_KNOCK_BACK`) ; pour le joueur local, l'accuse part par
    /// `WorldCommand::KnockBackAck` et l'impulsion s'applique a l'avatar.
    Projection(super::movement::Projection),
    /// TSK-919 -- le serveur autorise (ou retire) le vol au joueur (`SMSG_MOVE_(UN)SET_CAN_FLY`).
    VolAutorise { guid: u64, compteur: u32, autorise: bool },
    /// TSK-762 C04 -- vitesse d'une AUTRE unité (`SMSG_SPLINE_SET_*` pour les PNJ,
    /// `MSG_MOVE_SET_*` pour les joueurs voisins). Aucun accusé à renvoyer.
    UnitSpeedChanged { guid: u64, type_vitesse: super::speed_change::TypeVitesse, vitesse: f32 },
    /// TSK-762 C05 -- le serveur rend (`allow_move`) ou retire le contrôle d'une unité au joueur
    /// (étourdissement, peur, charme, véhicule). `guid` est l'unité concernée.
    ClientControlUpdate { guid: u64, allow_move: bool },
    /// TSK-762 C06 -- immobilisation (`rooted`) ou levée imposée ; accusé via `WorldCommand::RootAck`.
    ForcedRoot { guid: u64, counter: u32, rooted: bool },
    /// TSK-762 C08 -- état de mouvement d'une unité non contrôlée par un joueur (`SMSG_SPLINE_MOVE_*`).
    UnitMoveState { guid: u64, etat: super::spline_state::EtatDeSpline, actif: bool },
}

pub enum WorldCommand {
    /// TSK-940 : scores, minuteur, gardien des ames de zone.
    Pvp(super::pvp::OrdrePvp),
    Service(super::services::OrdreService),
    /// TSK-941 : vehicules.
    Vehicule(super::vehicule::OrdreVehicule),
    /// TSK-943 : un mouvement du vehicule pilote (`guid` du vehicule a la place du joueur).
    MouvementDuMover { guid: u64, opcode: u16, info: MovementInfo },
    /// TSK-944 : trajectoire imposee parcourue (`CMSG_MOVE_SPLINE_DONE`).
    SplineTerminee { info: MovementInfo, compteur: u32 },
    /// TSK-949 : accuse du vol accorde ou retire (`CMSG_MOVE_SET_CAN_FLY_ACK`).
    VolAck { guid: u64, compteur: u32, autorise: bool },
    /// TSK-949 : `CMSG_SPELLCLICK` sur un PNJ qui le porte (vehicule de quete, canon).
    SpellClick(u64),
    /// TSK-949 : `CMSG_ZONEUPDATE`, la zone (`AreaTable`) ou le client se trouve.
    ZoneUpdate(u32),
    /// TSK-950 : ordres de canal et emote textuelle.
    Canal(super::canaux::OrdreCanal),
    /// TSK-951 : statuts de tous les donneurs, points d'interet.
    Quete(super::suivi_de_quete::OrdreDeQuete),
    /// TSK-952 : descendre de monture (`CMSG_CANCEL_MOUNT_AURA`).
    Descendre,
    /// TSK-953 : choisir un titre (0 : aucun) ; demander les hauts faits d'un joueur.
    ChoisirTitre(i32),
    InspecterHautsFaits(u64),
    /// TSK-952 : poser un glyphe : `CMSG_USE_ITEM` avec l'indice d'emplacement.
    UseItemGlyphe { bag: u8, slot: u8, item_guid: u64, spell_id: u32, glyph_index: u32 },
    EmoteTexte { emote_texte: u32, emote: u32, cible: u64 },
    Move(MovementInfo),
    /// TSK-428 -- accusé de réception d'un mouvement forcé (MSG_MOVE_TELEPORT_ACK
    /// 0x0C7), en réponse à `WorldEvent::ForcedTeleport`.
    TeleportAck { guid: u64, counter: u32, move_time: u32 },
    /// TSK-760 -- `MSG_MOVE_WORLDPORT_ACK` (sans payload), en réponse à
    /// `WorldEvent::TeleportNewWorld` : le serveur n'achève le transfert qu'après lui.
    WorldportAck,
    /// TSK-762 -- réponse à `SMSG_TIME_SYNC_REQ` ; l'horloge client est prise au moment de l'envoi.
    TimeSyncResp { counter: u32 },
    /// TSK-762 -- accusé d'un changement de vitesse imposé. La position jointe est la
    /// dernière envoyée par `Move` (ou celle de l'entrée en jeu), la vitesse est celle reçue.
    SpeedAck(super::speed_change::ChangementDeVitesse),
    /// TSK-919 -- un `MSG_MOVE_*` quelconque (START/STOP/JUMP/FALL_LAND/SWIM/SET_FACING) avec son
    /// `MovementInfo` ; `time_ms` est horodate par le thread ecrivain, sur la meme horloge que
    /// `TIME_SYNC_RESP`.
    Mouvement { opcode: u16, info: MovementInfo },
    /// TSK-919 -- accuse d'une projection (`CMSG_MOVE_KNOCK_BACK_ACK`).
    KnockBackAck { compteur: u32, info: MovementInfo },
    /// TSK-762 C06 -- accusé d'un root/unroot imposé (dernière position envoyée, flag `ROOT` si root).
    RootAck { guid: u64, counter: u32, rooted: bool },
    /// TSK-762 -- `CMSG_PING` ; la latence annoncée est la dernière mesurée.
    Ping { counter: u32 },
    /// TSK-105 -- Envoi d'un message de chat (CMSG_MESSAGECHAT 0x095).
    SendChatMessage { chat_type: u32, language: u32, target: Option<String>, text: String },

    /// Choix du personnage fait sur l'écran de connexion, en réponse à
    /// `WorldEvent::Characters` -- termine le login (`socket::finish_login`).
    SelectCharacter(u64),
    /// TSK-145 -- crée un personnage depuis l'écran de connexion, avant
    /// d'avoir choisi qui faire entrer en jeu (`WorldEvent::Characters`
    /// encore affiché). Répondu par `WorldEvent::CharCreateResult`.
    CreateCharacter(socket::CharCreateRequest),
    /// TSK-407 -- supprime un personnage depuis l'écran de sélection, avant
    /// d'avoir choisi qui faire entrer en jeu (`WorldEvent::Characters`
    /// encore affiché). Répondu par `WorldEvent::CharDeleteResult`.
    DeleteCharacter(u64),
    /// TSK-998 : services de personnage a la selection ; noms declines en jeu.
    RenameCharacter { guid: u64, nom: String },
    CustomizeCharacter { guid: u64, nom: String, apparence: super::personnage::Apparence },
    ChangeFactionOrRace { faction: bool, guid: u64, nom: String, apparence: super::personnage::Apparence, race: u8 },
    SetDeclinedNames { guid: u64, noms: Vec<String> },
    /// TSK-999 : gestes d'inventaire et de groupe restants (`world::gestes`).
    AutoEquipItemSlot { guid: u64, emplacement: u8 },
    AutoStoreBagItem { sac: u8, case: u8, sac_d_arrivee: u8 },
    AutoStoreBankItem { sac: u8, case: u8 },
    SwapInvItem { depuis: u8, vers: u8 },
    OpenItem { sac: u8, case: u8 },
    WrapItem { sac_du_papier: u8, case_du_papier: u8, sac: u8, case: u8 },
    MailCreateTextItem { boite: u64, courrier: u32 },
    GameobjReportUse(u64),
    SetAmmo(u32),
    GroupSwapSubGroup { premier: String, second: String },
    GroupUninviteGuid { guid: u64, motif: String },
    GroupCancel,
    RequestPartyMemberStats(u64),
    LeaveBattlefield { type_bg: u32 },
    PvpQueueStatsRequest,
    /// TSK-1000 : requetes et signalements restants (`world::requetes`).
    Complain(super::requetes::Plainte),
    ReportPvpAfk(u64),
    ChatIgnored(u64),
    /// `CMSG_CHANNEL_DISPLAY_LIST`, `CMSG_SET_CHANNEL_WATCH`, `CMSG_CLEAR_CHANNEL_WATCH`, `CMSG_DECLINE_CHANNEL_INVITE` : opcode et canal.
    CanalNomme { opcode: u16, canal: String },
    LfgGetStatus,
    CalendarGuildFilter { niveau_min: u32, niveau_max: u32, rang_min: u32 },
    CalendarArenaTeam(u32),
    CalendarComplain { evenement: u64, guid: u64 },
    SetSavedInstanceExtend { carte: u32, difficulte: u32, prolonger: bool },
    GuildBankMoneyWithdrawn,
    GuildCreate(String),
    PetitionShowList(u64),
    Bug { suggestion: bool, texte: String, categorie: String },
    GmReportLag { genre: u32, carte: u32, position: (f32, f32, f32) },
    QuestgiverCancel,
    QuestLogSwapQuest { premier: u8, second: u8 },
    TaxiQueryAvailableNodes(u64),
    SetTaxiBenchmarkMode(bool),
    LogoutCancel,
    HearthAndResurrect,
    CorpseMapPositionQuery,
    UnlearnSkill(u32),
    LearnPreviewTalents(Vec<(u32, u32)>),
    /// TSK-1347 : Cata, choix de l'arbre principal (`CMSG_SET_PRIMARY_TALENT_TREE`, rang d'affichage 0..2 de l'arbre) ;
    /// sans equivalent en 3.3.5a (rien n'est envoye).
    SetPrimaryTalentTree(i32),
    WorldTeleport { carte: u32, position: (f32, f32, f32), orientation: f32 },
    /// TSK-1001 : gestes secondaires (`world::secondaires`).
    SetActiveMover(u64),
    MoveNotActiveMover { guid: u64, info: super::movement::MovementInfo },
    MoveTimeSkipped { guid: u64, millisecondes: u32 },
    CancelChannelling(u32),
    PetCancelAura { familier: u64, sort: u32 },
    FarSight(bool),
    SelfRes,
    AutoBankItem { sac: u8, case: u8 },
    CancelTempEnchantment(u32),
    RemoveGlyph(u32),
    DismissCritter(u64),
    StableRevivePet,
    CancelGrowthAura,
    /// TSK-103 -- ouvre le dialogue d'un PNJ (gossip ou questgiver direct
    /// selon ce que le serveur répond).
    GossipHello(u64),
    /// TSK-544 -- texte d'accueil d'un dialogue (CMSG_NPC_TEXT_QUERY).
    NpcTextQuery { text_id: u32, npc_guid: u64 },
    /// TSK-544 -- demande la fiche d'une quete (CMSG_QUEST_QUERY).
    QuestQuery { quest_id: u32 },
    /// TSK-544 -- abandonne la quete de l'emplacement (CMSG_QUESTLOG_REMOVE_QUEST).
    QuestLogRemoveQuest { slot: u8 },
    /// TSK-744 -- demande l'ensemble des quêtes complétées par le joueur (CMSG_QUERY_QUESTS_COMPLETED 0x500).
    QueryQuestsCompleted,
    QuestgiverHello(u64),
    /// TSK-382 -- Liaison d'auberge auprès d'un aubergiste (CMSG_BINDER_ACTIVATE 0x1B5).
    BinderActivate(u64),
    /// TSK-103 -- sélectionne une option de menu gossip.
    GossipSelectOption { npc_guid: u64, menu_id: u32, option_id: u32 },
    /// TSK-103 -- demande le détail d'une quête listée dans le gossip.
    QuestgiverQueryQuest { npc_guid: u64, quest_id: u32 },
    /// TSK-103 -- accepte la quête après lecture des détails.
    QuestgiverAcceptQuest { npc_guid: u64, quest_id: u32 },
    /// TSK-173 -- demande de complétion / rendu d'une quête (CMSG_QUESTGIVER_COMPLETE_QUEST 0x18A).
    QuestgiverCompleteQuest { npc_guid: u64, quest_id: u32 },
    /// TSK-173 -- demande de récompense après validation des objets (CMSG_QUESTGIVER_REQUEST_REWARD 0x18C).
    QuestgiverRequestReward { npc_guid: u64, quest_id: u32 },
    /// TSK-168/173 -- valide la récompense choisie et finalise la quête (CMSG_QUESTGIVER_CHOOSE_REWARD 0x18E).
    QuestgiverChooseReward { npc_guid: u64, quest_id: u32, reward_index: u32 },
    /// TSK-123 -- demande le statut !/? d'un PNJ visible.
    QuestgiverStatusQuery(u64),
    /// TSK-082 (suite) -- demande le nom lisible d'un joueur.
    QueryPlayerName(u64),
    /// TSK-082 (suite) -- demande le nom lisible d'une créature (entrée +
    /// un GUID d'instance connu, cf. `name_query::build_creature_query`).
    QueryCreatureName { entry: u32, guid: u64 },
    /// TSK-992 : `CMSG_PET_NAME_QUERY` (numero `UNIT_FIELD_PETNUMBER` et GUID du familier).
    QueryPetName { numero: u32, guid: u64 },
    /// TSK-992 : `CMSG_PET_RENAME` / `CMSG_PET_ABANDON`.
    PetRename { pet_guid: u64, nom: String },
    PetAbandon,
    /// TSK-993 : heure du serveur, decision de separation de royaume, tutoriel vu / effaces / remis, ticket repondu clos.
    QueryTime,
    RealmSplit(u32),
    TutorialFlag(u32),
    TutorialClear,
    TutorialReset,
    GmResponseResolve,
    /// TSK-994 : remboursement (infos, demande), nom d'objet, texte d'objet par GUID, onglet de banque de guilde, ventes en attente.
    ItemRefundInfo(u64),
    ItemRefund(u64),
    QueryItemName { entree: u32, guid: u64 },
    ItemTextQuery(u64),
    GuildBankUpdateTab { banque: u64, onglet: u8, nom: String, icone: String },
    AuctionListPendingSales,
    /// TSK-995 : accuse d'un etat de mouvement impose (opcode d'accuse, compteur, applique), de la hauteur de collision ;
    /// requete de cadavre, cabrage de monture, image miroir, niveau offert (acceptation, don).
    EtatDeMouvementAck { ack: u16, guid: u64, compteur: u32, actif: bool },
    HauteurDeCollisionAck { guid: u64, compteur: u32, hauteur: f32 },
    CorpseQuery,
    MountSpecialAnim,
    GetMirrorImageData(u64),
    AcceptLevelGrant(u64),
    GrantLevel(u64),
    /// TSK-996 : `CMSG_SET_LFG_COMMENT`.
    SetLfgComment(String),
    /// TSK-997 : barre du familier (paires position, bouton), arret d'attaque, infos, sort du familier,
    /// desapprentissage du familier, totem detruit, sort desappris, refus de butin.
    PetSetAction { pet_guid: u64, cases: Vec<(u32, u32)> },
    PetStopAttack(u64),
    RequestPetInfo,
    PetCastSpell { pet_guid: u64, sort: u32, cible: u64 },
    PetUnlearn { pet_guid: u64, talents: bool },
    TotemDestroyed(u8),
    UnlearnSpell(u32),
    OptOutOfLoot(bool),
    /// TSK-195 -- demande les informations d'un objet (CMSG_ITEM_QUERY_SINGLE 0x056).
    QueryItem { entry: u32, guid: u64 },
    /// TSK-688 -- lit un objet des sacs (CMSG_READ_ITEM 0x0AD).
    ReadItem { bag: u8, slot: u8 },
    /// TSK-688 -- demande une page de livre (CMSG_PAGE_TEXT_QUERY 0x05A).
    QueryPageText { page_id: u32, guid: u64 },
    /// TSK-757 -- demande le gabarit d'un objet de jeu (CMSG_GAMEOBJECT_QUERY 0x05E).
    QueryGameObject { entry: u32, guid: u64 },
    /// TSK-628 -- bascule l'état de guerre avec une faction
    /// (CMSG_SET_FACTION_ATWAR 0x125), par `ReputationListID`.
    SetFactionAtWar { rep_list_id: u32, at_war: bool },
    /// TSK-628 -- range une faction dans les inactives
    /// (CMSG_SET_FACTION_INACTIVE 0x317).
    SetFactionInactive { rep_list_id: u32, inactive: bool },
    /// TSK-628 -- faction suivie par la barre de réputation
    /// (CMSG_SET_WATCHED_FACTION 0x318), `None` pour n'en suivre aucune.
    SetWatchedFaction(Option<u32>),
    /// TSK-705 -- affecte ou supprime un bouton d'action sur le serveur (CMSG_SET_ACTION_BUTTON 0x128).
    SetActionButton { button: u8, action: u32, action_type: u8 },
    /// TSK-162 -- sélectionne une cible (CMSG_SET_SELECTION).
    SetSelection(u64),
    /// TSK-162 -- démarre l'auto-attack mêlée sur une cible (CMSG_ATTACKSWING).
    AttackSwing(u64),
    /// TSK-162 -- arrête l'auto-attack mêlée en cours (CMSG_ATTACKSTOP).
    AttackStop,
    /// TSK-179 -- libère l'esprit du personnage mort (CMSG_REPOP_REQUEST 0x15A).
    RepopRequest,
    /// TSK-179 -- demande de résurrection auprès d'un Gardien des âmes (CMSG_SPIRIT_HEALER_ACTIVATE 0x21C).
    SpiritHealerActivate(u64),
    /// TSK-921 -- reponse a une proposition de resurrection (`CMSG_RESURRECT_RESPONSE`).
    ResurrectResponse { guid: u64, accepter: bool },
    /// TSK-921 -- reprise du corps par un fantome a portee de son cadavre (`CMSG_RECLAIM_CORPSE`).
    ReclaimCorpse,
    /// TSK-182 -- interaction / récolte d'un GameObject (CMSG_GAMEOBJ_USE 0x0B1).
    GameObjectUse(u64),
    /// TSK-187 -- demande de butin sur une cible (CMSG_LOOT 0x15D).
    Loot(u64),
    /// TSK-187 -- ramasse un objet vers le sac (CMSG_AUTOSTORE_LOOT_ITEM 0x108).
    AutoStoreLootItem(u8),
    /// TSK-187 -- ramasse la monnaie (CMSG_LOOT_MONEY 0x15E).
    LootMoney,
    /// TSK-187 -- ferme / libère le butin (CMSG_LOOT_RELEASE 0x15F).
    LootRelease(u64),
    /// TSK-180 -- lance un sort sur une cible (CMSG_CAST_SPELL 0x12E).
    CastSpell { spell_id: u32, target_guid: u64 },
    /// Sort dont la cible est un objet du joueur (Nourrir le familier).
    CastSpellItem { spell_id: u32, item_guid: u64 },
    /// TSK-275 -- lance un sort ciblé au sol avec coordonnées 3D (CMSG_CAST_SPELL 0x12E / TARGET_FLAG_DEST_LOCATION).
    CastSpellLocation { spell_id: u32, x: f32, y: f32, z: f32 },
    /// TSK-180 -- demande la liste des sorts d'un entraîneur (CMSG_TRAINER_LIST 0x1B0).
    TrainerList(u64),
    /// TSK-180 -- achète / apprend un sort auprès d'un entraîneur (CMSG_TRAINER_BUY_SPELL 0x1B2).
    TrainerBuySpell { trainer_guid: u64, spell_id: u32 },
    /// TSK-210 -- demande la liste des articles d'un marchand (CMSG_LIST_INVENTORY 0x19E).
    ListInventory(u64),
    /// TSK-552 -- demande de déconnexion (CMSG_LOGOUT_REQUEST 0x04B).
    LogoutRequest,
    /// TSK-741 -- la cinematique commence (`CMSG_NEXT_CINEMATIC_CAMERA`).
    CinematicStarted,
    /// TSK-741 -- la cinematique est finie ou sautee (`CMSG_COMPLETE_CINEMATIC`).
    CinematicCompleted,
    /// TSK-741 -- le film est fini (`CMSG_COMPLETE_MOVIE`).
    MovieCompleted,
    /// TSK-210 -- achète un article chez un marchand (CMSG_BUY_ITEM_IN_SLOT 0x1A0).
    BuyVendorItem { vendor_guid: u64, item_entry: u32, slot: u32, count: u32 },
    /// TSK-210 / TSK-233 -- vend un article à un marchand (CMSG_SELL_ITEM 0x1A1).
    SellItem { vendor_guid: u64, item_guid: u64, count: u32 },
    /// TSK-723 -- rachete un objet vendu (CMSG_BUYBACK_ITEM 0x290) ; `slot` est
    /// le creneau du serveur (74 a 85).
    BuybackItem { vendor_guid: u64, slot: u32 },
    /// TSK-446 -- demande la liste des courriers d'une boîte aux lettres (CMSG_GET_MAIL_LIST 0x23A).
    GetMailList(u64),
    /// TSK-446 -- envoie un courrier avec pièces jointes optionnelles et argent (CMSG_SEND_MAIL 0x238).
    SendMail { mailbox_guid: u64, recipient: String, subject: String, body: String, money: u32, cod: u32, item_guids: Vec<u64> },
    /// TSK-446 -- récupère l'argent joint à un courrier (CMSG_MAIL_TAKE_MONEY 0x245).
    MailTakeMoney { mailbox_guid: u64, mail_id: u32 },
    /// TSK-446 -- récupère un objet joint à un courrier (CMSG_MAIL_TAKE_ITEM 0x246).
    MailTakeItem { mailbox_guid: u64, mail_id: u32, item_guid_low: u32 },
    /// TSK-446 -- marque un courrier comme lu (CMSG_MAIL_MARK_AS_READ 0x247).
    MailMarkAsRead { mailbox_guid: u64, mail_id: u32 },
    /// TSK-446 -- supprime un courrier vidé (CMSG_MAIL_DELETE 0x249).
    MailDelete { mailbox_guid: u64, mail_id: u32, mail_template_id: u32 },
    /// TSK-548 -- renvoie un courrier a son expediteur (CMSG_MAIL_RETURN_TO_SENDER 0x248).
    MailReturn { mailbox_guid: u64, mail_id: u32 },
    /// TSK-489 -- ouvre la banque personnelle auprès d'un PNJ banquier
    /// (CMSG_BANKER_ACTIVATE 0x1B7).
    BankerActivate(u64),
    /// TSK-489 -- achète le prochain emplacement de sac de banque
    /// (CMSG_BUY_BANK_SLOT 0x1B9).
    BuyBankSlot(u64),
    /// TSK-489 -- ouvre le coffre de guilde auprès du GameObject vault
    /// (CMSG_GUILD_BANKER_ACTIVATE 0x3E6).
    GuildBankerActivate(u64),
    /// TSK-489 -- demande le contenu d'un onglet du coffre de guilde
    /// (CMSG_GUILD_BANK_QUERY_TAB 0x3E7).
    GuildBankQueryTab { vault_guid: u64, tab_id: u8, full_update: bool },
    /// TSK-489 -- achète un nouvel onglet de coffre de guilde
    /// (CMSG_GUILD_BANK_BUY_TAB 0x3EA).
    GuildBankBuyTab { vault_guid: u64, tab_id: u8 },
    /// TSK-489 -- dépose de l'argent dans le coffre de guilde
    /// (CMSG_GUILD_BANK_DEPOSIT_MONEY 0x3EC).
    GuildBankDepositMoney { vault_guid: u64, amount: u32 },
    /// TSK-489 -- retire de l'argent du coffre de guilde
    /// (CMSG_GUILD_BANK_WITHDRAW_MONEY 0x3ED).
    GuildBankWithdrawMoney { vault_guid: u64, amount: u32 },
    /// TSK-545 -- transfert d'objet entre sac et coffre (CMSG_GUILD_BANK_SWAP_ITEMS 0x3E9).
    GuildBankSwapItems { vault_guid: u64, transfert: super::bank::TransfertCoffre },
    /// TSK-203 -- utilise un objet consommable (CMSG_USE_ITEM 0x0AB).
    /// `spell_id` : le sort a l'utilisation de l'objet (fiche d'objet du serveur) ; le serveur ignore en
    /// silence une demande dont le sort est inconnu (`HandleUseItemOpcode`), 0 ne fait donc rien.
    UseItem { bag: u8, slot: u8, item_guid: u64, spell_id: u32 },
    /// TSK-217 -- équipe automatiquement un objet (CMSG_AUTOEQUIP_ITEM 0x10A).
    AutoEquipItem { bag: u8, slot: u8 },
    /// TSK-250 -- déplace ou échange des objets (CMSG_SWAP_ITEM 0x10C).
    SwapItem { dst_bag: u8, dst_slot: u8, src_bag: u8, src_slot: u8 },
    /// TSK-196 -- sépare une pile d'objets (CMSG_SPLIT_ITEM 0x10E).
    SplitItem { src_bag: u8, src_slot: u8, dst_bag: u8, dst_slot: u8, count: u32 },
    /// TSK-747 -- detruit un objet (CMSG_DESTROYITEM 0x111). `count` 0 = pile entiere.
    DestroyItem { bag: u8, slot: u8, count: u32 },
    /// TSK-204 -- apprend un talent (CMSG_LEARN_TALENT 0x251).
    LearnTalent { talent_id: u32, requested_rank: u32 },
    /// TSK-807 : apprend un talent au familier (rang compte a partir de un).
    PetLearnTalent { pet_guid: u64, talent_id: u32, requested_rank: u32 },
    /// TSK-837 : plusieurs talents du familier en un paquet `(talent, rang a partir de un)`.
    PetLearnTalents { pet_guid: u64, talents: Vec<(u32, u32)> },
    /// TSK-837 : accepte la remise a zero des talents proposee par ce maitre.
    ConfirmTalentWipe(u64),
    /// TSK-274 -- envoie un ordre au familier (CMSG_PET_ACTION 0x175).
    PetAction { pet_guid: u64, action: u32, target_guid: u64 },
    /// TSK-807 : tir automatique d'un sort du familier.
    PetAutocast { pet_guid: u64, spell: u32, actif: bool },
    /// TSK-807 : ordres d'ecurie et du familier (`stable.rs`).
    Ecurie(OrdreEcurie),
    /// TSK-646 -- inscription à la recherche de groupe (CMSG_LFG_JOIN 0x35C).
    LfgJoin { roles: u32, dungeons: Vec<i32>, comment: String },
    /// TSK-646 -- désinscription / départ de la file LFG (CMSG_LFG_LEAVE 0x35D).
    LfgLeave { dungeon_id: i32 },
    /// TSK-984 suite : navigateur de raids, `CMSG_LFG_LFR_JOIN` ou `_LEAVE` sur ce raid.
    LfrRecherche { donjon: u32, quitter: bool },
    /// TSK-646 -- mise à jour des rôles LFG (CMSG_LFG_SET_ROLES 0x35A).
    LfgSetRoles { roles: u32 },
    /// TSK-646 -- réponse à une proposition de donjon (CMSG_LFG_PROPOSAL_RESULT 0x362).
    /// TSK-646 : `CMSG_LFG_SET_BOOT_VOTE`.
    LfgBootVote { accord: bool },
    LfgProposalResult { proposal_id: u32, accept: bool },
    /// TSK-646 -- téléportation donjon LFG (CMSG_LFG_TELEPORT 0x365).
    LfgTeleport { out: bool },
    /// TSK-654 -- demande des verrous du joueur ou du groupe.
    LfgLockInfoRequest { groupe: bool },

    /// TSK-662 -- Activation d'un vol de taxi simple.
    ActivateTaxi { npc_guid: u64, source_node: u32, dest_node: u32 },
    /// TSK-662 -- Activation d'un vol de taxi express (multi-noeuds).
    ActivateTaxiExpress { npc_guid: u64, path_nodes: Vec<u32> },
    /// TSK-662 -- Statut du maître de vol.
    QueryTaxiStatus(u64),

    /// TSK-661 -- Hello Hôtel des Ventes.
    AuctionHello(u64),
    /// TSK-661 -- Recherche d'objets à l'HV.
    AuctionListItems {
        auctioneer_guid: u64,
        list_from: u32,
        name: String,
        min_level: u8,
        max_level: u8,
        slot_id: u32,
        category: u32,
        sub_category: u32,
        quality: u32,
        usable: u8,
        get_all: u8,
        /// `(critere serveur, decroissant)`, le principal d'abord.
        sorts: Vec<(u8, bool)>,
        /// TSK-1352 : Cata, filtres de categorie (classe, sous-classe ou -1, masque d'emplacements) ; vide en 3.3.5a.
        filtres: Vec<(i32, i32, u64)>,
    },
    /// TSK-661 -- Placer une enchère ou achat immédiat.
    AuctionPlaceBid { auctioneer_guid: u64, auction_id: u32, price: u32 },
    /// TSK-661 -- Mettre en vente un objet.
    AuctionSellItem {
        auctioneer_guid: u64,
        item_guid: u64,
        count: u32,
        bid: u32,
        buyout: u32,
        etime: u32,
    },
    /// TSK-661 -- Annuler une vente.
    AuctionRemoveItem { auctioneer_guid: u64, auction_id: u32 },
    /// TSK-661 -- Lister les ventes du joueur.
    AuctionListOwnerItems { auctioneer_guid: u64, list_from: u32 },
    /// TSK-661 -- Lister les enchères du joueur.
    AuctionListBidderItems { auctioneer_guid: u64, list_from: u32, outbidded: Vec<u32> },
    /// TSK-656 -- Inscription à un champ de bataille (CMSG_BATTLEMASTER_JOIN 0x2EE).
    BattlemasterJoin {
        guid: u64,
        bg_type_id: u32,
        instance_id: u32,
        join_as_group: bool,
    },
    /// TSK-656 -- Entrée ou sortie d'un champ de bataille (CMSG_BATTLEFIELD_PORT 0x2D5).
    BattlefieldPort {
        arena_type: u8,
        bg_type_id: u32,
        action: u8,
    },
    /// TSK-656 -- Requête de statut JcJ (CMSG_BATTLEFIELD_STATUS 0x2D3).
    QueryBattlefieldStatus,
    /// TSK-658 -- redemander la liste d'amis et d'ignores.
    DemanderContacts,
    AjouterAmi { nom: String, note: String },
    RetirerAmi(u64),
    /// TSK-658 : note d'un ami (CMSG_SET_CONTACT_NOTES 0x06B).
    NoteDeContact { guid: u64, note: String },
    AjouterIgnore(String),
    RetirerIgnore(u64),
    /// TSK-795 -- barres d'action supplementaires affichees (CMSG_SET_ACTIONBAR_TOGGLES 0x2BF, masque de 4 bits).
    BarresLaterales(u8),
    /// TSK-779 -- inviter, exclure, quitter, promouvoir, butin, temps de jeu, jet de des.
    OrdreGroupe(super::groupe::OrdreGroupe),
    OrdreInstance(super::instances::OrdreInstance),
    OrdreGuilde(super::guilde::OrdreGuilde),
    /// `CMSG_WHOIS` (TSK-984 lot S).
    Whois(String),
    /// `CMSG_CANCEL_AUTO_REPEAT_SPELL` : le joueur arrete son tir automatique.
    CancelAutoRepeat,
    /// TSK-668 : demande du calendrier (`true`) ou du nombre d'invitations en attente (`false`).
    DemanderCalendrier(bool),
    /// TSK-668 : edition du calendrier (creation, invitation, reponse...).
    OrdreCalendrier(super::calendrier::OrdreCalendrier),
    /// TSK-786 : `CMSG_AREATRIGGER`.
    ToucherDeclencheur(u32),
    /// TSK-658 -- recherche « Qui » (niveaux, nom, guilde, texte libre).
    Qui { niveau_min: u32, niveau_max: u32, nom: String, guilde: String, texte: String },
    /// TSK-616 -- annuler l'incantation en cours (CMSG_CANCEL_CAST).
    AnnulerIncantation(u32),
    /// TSK-541 -- retirer une aura benefique du joueur (CMSG_CANCEL_AURA).
    AnnulerAura(u32),
    /// TSK-660 -- tickets MJ.
    CreerTicket { carte: u32, x: f32, y: f32, z: f32, texte: String },
    /// TSK-993 suite 2 : enquete de satisfaction apres un ticket (`CMSG_GMSURVEY_SUBMIT`).
    EnqueteMj { enquete: u32, reponses: Vec<(u32, u8, String)>, commentaire: String },
    MettreAJourTicket(String),
    SupprimerTicket,
    DemanderTicket,
    DemanderStatutMJ,
    /// TSK-664 -- Initier un échange (CMSG_INITIATE_TRADE 0x116).
    InitiateTrade(u64),
    /// TSK-664 -- Débuter l'échange (CMSG_BEGIN_TRADE 0x117).
    BeginTrade,
    /// TSK-664 -- Refuser l'échange pour cause occupé (CMSG_BUSY_TRADE 0x118).
    BusyTrade,
    /// TSK-664 -- Ignorer l'échange (CMSG_IGNORE_TRADE 0x119).
    IgnoreTrade,
    /// TSK-664 -- Accepter l'échange (CMSG_ACCEPT_TRADE 0x11A).
    AcceptTrade,
    /// TMSG-664 -- Annuler l'acceptation (CMSG_UNACCEPT_TRADE 0x11B).
    UnacceptTrade,
    /// TSK-664 -- Annuler l'échange (CMSG_CANCEL_TRADE 0x11C).
    CancelTrade,
    /// TSK-664 -- Déposer un objet dans l'échange (CMSG_SET_TRADE_ITEM 0x11D).
    SetTradeItem { trade_slot: u8, bag: u8, slot: u8 },
    /// TSK-664 -- Retirer un objet de l'échange (CMSG_CLEAR_TRADE_ITEM 0x11E).
    ClearTradeItem(u8),
    /// TSK-664 -- Définir l'or proposé (CMSG_SET_TRADE_GOLD 0x11F).
    SetTradeGold(u32),
    /// TSK-663 -- Demander l'inspection d'un joueur (CMSG_INSPECT 0x114).
    Inspect(u64),
    /// TSK-663 -- Demander les statistiques d'honneur d'un joueur (MSG_INSPECT_HONOR_STATS 0x2D6).
    InspectHonorStats(u64),
    /// TSK-663 -- Demander les statistiques d'arène d'un joueur (MSG_INSPECT_ARENA_TEAMS 0x377).
    InspectArenaTeams(u64),
}

/// Poignée Bevy-side : `events_rx`/`commands_tx` sont ce qu'un `Resource`
/// garde (le premier dans un `Mutex<Option<..>>` comme `ConnectionChannels`
/// dans `connection.rs`, `Sender` est déjà `Send + Sync`).
pub struct WorldHandle {
    pub events_rx: Receiver<WorldEvent>,
    pub commands_tx: Sender<WorldCommand>,
}

/// Dispatch d'un seul paquet reçu vers 0..n `WorldEvent` -- la table de
/// dispatch proprement dite (QN-6). Tout opcode qui n'est pas un de ceux
/// gérés ici (UPDATE_OBJECT/COMPRESSED_UPDATE_OBJECT/DESTROY_OBJECT,
/// MONSTER_MOVE depuis TSK-088, ATTACKSTART/ATTACKSTOP depuis TSK-082
/// volet 2, MULTIPLE_MOVES/COMPRESSED_MOVES depuis TSK-101) est un no-op
/// skip volontaire (dégâts, chat, spells, warden... hors périmètre).
pub fn dispatch_packet(packet: Packet) -> Vec<WorldEvent> {
    if packet.opcode == opcodes::SMSG_MULTIPLE_PACKETS {
        // TSK-996 : une suite de `(taille u16 = opcode + corps, opcode u16, corps)`, chacun dispatche.
        let mut p = packet;
        let mut evenements = Vec::new();
        while p.has_remaining(4) {
            let taille = p.read_u16() as usize;
            let opcode = p.read_u16();
            let corps = taille.saturating_sub(2);
            if !p.has_remaining(corps) {
                break;
            }
            let mut data = Vec::with_capacity(corps);
            for _ in 0..corps {
                data.push(p.read_u8());
            }
            evenements.extend(dispatch_packet(Packet::with_data(opcode, data)));
        }
        return evenements;
    }
    if packet.opcode == opcodes::SMSG_UPDATE_OBJECT {
        parse_update_object(packet).into_iter().map(|u| WorldEvent::Object(Box::new(u))).collect()
    } else if packet.opcode == opcodes::SMSG_COMPRESSED_UPDATE_OBJECT {
        // TSK-099 (suite) : contrairement à SMSG_UPDATE_OBJECT (désync
        // loggée dans `parse_update_object`), un échec de décompression
        // zlib ici retombait silencieusement sur une liste vide -- log
        // explicite pour distinguer "aucun paquet compressé reçu" de
        // "reçu mais décompression échouée" (candidat pour la faune/PNJ
        // qui manquent encore à l'écran malgré le serveur qui les envoie).
        match parse_compressed_update_object(packet) {
            Some(updates) => {
                tracing::info!(
                    "SMSG_COMPRESSED_UPDATE_OBJECT : {} update(s) décompressé(s)",
                    updates.len()
                );
                updates.into_iter().map(|u| WorldEvent::Object(Box::new(u))).collect()
            }
            None => {
                tracing::warn!("SMSG_COMPRESSED_UPDATE_OBJECT : décompression zlib échouée, paquet ignoré");
                Vec::new()
            }
        }
    } else if packet.opcode == opcodes::SMSG_DESTROY_OBJECT {
        let mut p = packet;
        match super::messages_p0::parse_destroy_object(&mut p) {
            // `onDeath` : le client garde l'entité le temps de l'effet de mort
            // et la retire lui-même ; sinon retrait immédiat.
            Some((guid, true)) => vec![WorldEvent::ObjectDestroyed { guid, on_death: true }],
            Some((guid, false)) => vec![
                WorldEvent::Object(Box::new(ObjectUpdate::OutOfRange(vec![guid]))),
                WorldEvent::ObjectDestroyed { guid, on_death: false },
            ],
            None => {
                tracing::warn!("SMSG_DESTROY_OBJECT tronqué ({} octets), ignoré", p.data.len());
                Vec::new()
            }
        }
    } else if packet.opcode == opcodes::SMSG_MONSTER_MOVE {
        // TSK-088 : trajectoire (spline) d'un mob piloté par l'IA serveur --
        // consommée par TSK-089 (interpolation), pas de snap instantané.
        // TSK-099 (suite) : `parse_monster_move` -> `None` retombait
        // silencieusement sur une liste vide (`.into_iter()` sur `Option`),
        // comme le zlib avant elle -- log explicite pour vérifier si ce
        // paquet arrive seulement mais ne parse jamais (faune/PNJ qui
        // manquent encore à l'écran malgré le serveur qui les fait bouger).
        match parse_monster_move(packet) {
            Some(update) => {
                tracing::info!("SMSG_MONSTER_MOVE : paquet reçu et parsé");
                vec![WorldEvent::Object(Box::new(update))]
            }
            None => {
                tracing::warn!("SMSG_MONSTER_MOVE : paquet illisible, ignoré");
                Vec::new()
            }
        }
    } else if packet.opcode == opcodes::SMSG_MONSTER_MOVE_TRANSPORT {
        // TSK-762 C07 / TSK-819 : positions locales au transport ; l'application les compose avec la pose du
        // transport (`PosesDeTransport`), ici on ne fait que transmettre le transport avec les points.
        match super::monster_move::parse_monster_move_transport(packet) {
            Some(update) => vec![WorldEvent::Object(Box::new(update))],
            None => {
                tracing::warn!("SMSG_MONSTER_MOVE_TRANSPORT : paquet illisible, ignoré");
                Vec::new()
            }
        }
    } else if packet.opcode == opcodes::SMSG_MULTIPLE_MOVES
        || packet.opcode == opcodes::SMSG_COMPRESSED_MOVES
    {
        // TSK-101 : root cause de TSK-100 -- ce conteneur regroupe plusieurs
        // sous-paquets de mouvement (SMSG_MONSTER_MOVE/MSG_MOVE_*) en un seul
        // envoi et était jusqu'ici complètement absent de cette table de
        // dispatch, donc silencieusement ignoré (branche `else` ci-dessous).
        let updates = parse_multiple_moves(packet);
        tracing::info!("SMSG_MULTIPLE_MOVES : {} sous-paquet(s) de mouvement dispatché(s)", updates.len());
        updates.into_iter().map(|u| WorldEvent::Object(Box::new(u))).collect()
    } else if packet.opcode == opcodes::SMSG_ATTACKSTART {
        parse_attack_start(packet).into_iter().map(|x| WorldEvent::Combat(Box::new(x))).collect()
    } else if packet.opcode == opcodes::SMSG_ATTACKSTOP {
        parse_attack_stop(packet).into_iter().map(|x| WorldEvent::Combat(Box::new(x))).collect()
    } else if is_incoming_move_opcode(packet.opcode) {
        // TSK-087 : mouvement d'un *autre* joueur relayé par le serveur --
        // snap instantané (`ObjectUpdate::Movement`, déjà consommé côté
        // Bevy), pas d'interpolation ici (TSK-089).
        let mut p = packet;
        match parse_incoming_movement(&mut p) {
            Some((guid, position)) => vec![WorldEvent::Object(Box::new(ObjectUpdate::Movement { guid, position }))],
            None => Vec::new(),
        }
    } else if packet.opcode == opcodes::SMSG_NPC_TEXT_UPDATE {
        let mut p = packet;
        super::gossip::parse_npc_text_update(&mut p)
            .map(|(text_id, masculin, feminin)| vec![WorldEvent::NpcText { text_id, masculin, feminin }])
            .unwrap_or_default()
    } else if packet.opcode == opcodes::SMSG_QUEST_QUERY_RESPONSE {
        let mut p = packet;
        super::gossip::parse_quest_query_response(&mut p)
            .map(|q| vec![WorldEvent::QuestQueryResponse(Box::new(q))])
            .unwrap_or_default()
    } else if packet.opcode == opcodes::SMSG_GOSSIP_MESSAGE {
        let mut p = packet;
        parse_gossip_message(&mut p).into_iter().map(WorldEvent::Gossip).collect()
    } else if packet.opcode == opcodes::SMSG_QUESTGIVER_QUEST_LIST {
        let mut p = packet;
        parse_questgiver_quest_list(&mut p).into_iter().map(WorldEvent::Gossip).collect()
    } else if packet.opcode == opcodes::SMSG_GOSSIP_COMPLETE {
        vec![WorldEvent::GossipComplete]
    } else if packet.opcode == opcodes::SMSG_QUESTGIVER_QUEST_DETAILS {
        let mut p = packet;
        parse_quest_details(&mut p).into_iter().map(|x| WorldEvent::QuestDetails(Box::new(x))).collect()
    } else if packet.opcode == opcodes::SMSG_QUESTGIVER_OFFER_REWARD {
        let mut p = packet;
        parse_quest_offer_reward(&mut p).into_iter().map(|x| WorldEvent::QuestOfferReward(Box::new(x))).collect()
    } else if packet.opcode == opcodes::SMSG_QUESTGIVER_QUEST_COMPLETE {
        let mut p = packet;
        super::messages_p0::parse_quest_complete(&mut p)
            .into_iter()
            .map(|q| WorldEvent::QuestComplete {
                quest_id: q.quest_id,
                xp: q.xp,
                money: q.money,
                honor: q.honor,
                bonus_talents: q.bonus_talents,
                arena_points: q.arena_points,
            })
            .collect()
    } else if packet.opcode == opcodes::SMSG_QUERY_QUESTS_COMPLETED_RESPONSE {
        let mut p = packet;
        super::gossip::parse_query_quests_completed_response(&mut p)
            .map(|quests| vec![WorldEvent::QuestsCompleted(quests)])
            .unwrap_or_default()
    } else if packet.opcode == opcodes::SMSG_QUESTGIVER_QUEST_INVALID {
        let mut p = packet;
        super::messages_p0::parse_quest_invalid(&mut p)
            .map(|reason| vec![WorldEvent::QuestInvalid { reason }])
            .unwrap_or_default()
    } else if packet.opcode == opcodes::SMSG_QUESTGIVER_REQUEST_ITEMS {
        let mut p = packet;
        parse_quest_request_items(&mut p).into_iter().map(WorldEvent::QuestRequestItems).collect()
    } else if packet.opcode == opcodes::SMSG_QUESTGIVER_STATUS {
        let mut p = packet;
        parse_questgiver_status(&mut p)
            .into_iter()
            .map(|(npc_guid, status)| WorldEvent::QuestgiverStatus { npc_guid, status })
            .collect()
    } else if packet.opcode == opcodes::SMSG_NAME_QUERY_RESPONSE {
        let mut modele = packet.clone();
        let mut p = packet;
        let mut evenements: Vec<WorldEvent> = parse_name_query_response(&mut p)
            .into_iter()
            .map(|(guid, name)| WorldEvent::PlayerName { guid, name })
            .collect();
        if let Some((guid, _)) = evenements.iter().find_map(|e| match e {
            WorldEvent::PlayerName { guid, name } => Some((*guid, name.clone())),
            _ => None,
        }) {
            if let Some((race, sexe, classe)) = super::name_query::parse_name_query_identite(&mut modele) {
                evenements.push(WorldEvent::PlayerClasse { guid, classe });
                evenements.push(WorldEvent::PlayerIdentite { guid, race, sexe });
            }
        }
        evenements
    } else if packet.opcode == opcodes::SMSG_CREATURE_QUERY_RESPONSE {
        let mut modele = packet.clone();
        let mut p = packet;
        let mut events: Vec<WorldEvent> = parse_creature_query_response(&mut p)
            .into_iter()
            .map(|(entry, name)| WorldEvent::CreatureName { entry, name })
            .collect();
        if let Some(Ok(template)) = super::messages_p0::parse_creature_template(&mut modele) {
            events.push(WorldEvent::CreatureTemplate(Box::new(template)));
        }
        events
    } else if packet.opcode == opcodes::SMSG_GAMEOBJECT_QUERY_RESPONSE {
        let mut p = packet;
        parse_gameobject_query_response(&mut p)
            .into_iter()
            .map(|info| WorldEvent::GameObjectInfo(Box::new(info)))
            .collect()
    } else if packet.opcode == opcodes::SMSG_ITEM_QUERY_SINGLE_RESPONSE {
        let mut p = packet;
        parse_item_query_response(&mut p)
            .into_iter()
            .map(|info| WorldEvent::ItemInfo(Box::new(info)))
            .collect()
    } else if packet.opcode == opcodes::SMSG_ATTACKERSTATEUPDATE {
        let mut p = packet;
        parse_attacker_state_update(&mut p).into_iter().map(|x| WorldEvent::Combat(Box::new(x))).collect()
    } else if packet.opcode == opcodes::SMSG_SPELLNONMELEEDAMAGELOG {
        let mut p = packet;
        super::combat::parse_spell_damage_log(&mut p).into_iter().map(|x| WorldEvent::Combat(Box::new(x))).collect()
    } else if matches!(
        packet.opcode,
        opcodes::SMSG_START_MIRROR_TIMER | opcodes::SMSG_PAUSE_MIRROR_TIMER | opcodes::SMSG_STOP_MIRROR_TIMER
    ) {
        let opcode = packet.opcode;
        let mut p = packet;
        super::mirror_timer::parse_mirror_timer(&mut p, opcode).into_iter().map(WorldEvent::MirrorTimer).collect()
    } else if packet.opcode == opcodes::SMSG_SET_FLAT_SPELL_MODIFIER
        || packet.opcode == opcodes::SMSG_SET_PCT_SPELL_MODIFIER
    {
        let flat = packet.opcode == opcodes::SMSG_SET_FLAT_SPELL_MODIFIER;
        let mut p = packet;
        super::spell_modifier::parse_spell_modifiers(&mut p, flat)
            .unwrap_or_default()
            .into_iter()
            .map(WorldEvent::SpellModifier)
            .collect()
    } else if packet.opcode == opcodes::SMSG_ENVIRONMENTAL_DAMAGE_LOG {
        let mut p = packet;
        super::combat::parse_environmental_damage_log(&mut p).into_iter().map(|x| WorldEvent::Combat(Box::new(x))).collect()
    } else if packet.opcode == opcodes::SMSG_PERIODICAURALOG {
        let mut p = packet;
        super::combat::parse_periodic_aura_log(&mut p).into_iter().map(|x| WorldEvent::Combat(Box::new(x))).collect()
    } else if packet.opcode == opcodes::SMSG_SPELL_START {
        let mut p = packet;
        parse_spell_start(&mut p).into_iter().map(|x| WorldEvent::Combat(Box::new(x))).collect()
    } else if packet.opcode == opcodes::SMSG_SPELL_GO {
        let mut p = packet;
        parse_spell_go(&mut p).into_iter().map(|x| WorldEvent::Combat(Box::new(x))).collect()
    } else if packet.opcode == opcodes::SMSG_CAST_FAILED {
        let mut p = packet;
        parse_cast_failed(&mut p).into_iter().map(|x| WorldEvent::Combat(Box::new(x))).collect()
    } else if packet.opcode == opcodes::SMSG_LOOT_RESPONSE {
        let mut p = packet;
        parse_loot_response(&mut p).into_iter().map(WorldEvent::Loot).collect()
    } else if packet.opcode == opcodes::SMSG_PAGE_TEXT_QUERY_RESPONSE {
        let mut p = packet;
        super::livre::parse_page_text_response(&mut p).into_iter().map(WorldEvent::PageDeTexte).collect()
    } else if packet.opcode == opcodes::SMSG_ITEM_TEXT_QUERY_RESPONSE {
        let mut p = packet;
        super::livre::parse_item_text_response(&mut p).into_iter().map(WorldEvent::TexteDObjet).collect()
    } else if packet.opcode == opcodes::SMSG_READ_ITEM_FAILED {
        let mut p = packet;
        vec![WorldEvent::LectureRefusee(super::livre::parse_read_item(&mut p))]
    } else if packet.opcode == opcodes::SMSG_READ_ITEM_OK {
        let mut p = packet;
        vec![WorldEvent::LectureAcceptee(super::livre::parse_read_item(&mut p))]
    } else if packet.opcode == opcodes::SMSG_LOOT_REMOVED {
        let mut p = packet;
        parse_loot_removed(&mut p).into_iter().map(WorldEvent::LootRemoved).collect()
    } else if packet.opcode == opcodes::SMSG_INITIALIZE_FACTIONS {
        vec![WorldEvent::InitialFactions(super::factions::parse_initialize_factions(&packet))]
    } else if packet.opcode == opcodes::SMSG_SET_FACTION_STANDING {
        vec![WorldEvent::FactionStandings(super::factions::parse_set_faction_standing(&packet))]
    } else if packet.opcode == opcodes::SMSG_SET_FACTION_VISIBLE {
        super::factions::parse_set_faction_flag(&packet)
            .into_iter()
            .map(|(rep_list_id, visible)| WorldEvent::FactionVisible { rep_list_id, visible })
            .collect()
    } else if packet.opcode == opcodes::SMSG_SET_FACTION_ATWAR {
        super::factions::parse_set_faction_flag(&packet)
            .into_iter()
            .map(|(rep_list_id, at_war)| WorldEvent::FactionAtWar { rep_list_id, at_war })
            .collect()
    } else if packet.opcode == opcodes::SMSG_SPELL_COOLDOWN {
        let mut p = packet;
        let guid = if p.has_remaining(8) { u64::from_le_bytes(p.data[p.read_pos..p.read_pos + 8].try_into().unwrap()) } else { 0 };
        vec![WorldEvent::SpellCooldown { guid, paires: super::messages_p0::parse_spell_cooldown(&mut p) }]
    } else if packet.opcode == opcodes::SMSG_COOLDOWN_EVENT {
        let mut p = packet;
        super::messages_p0::parse_cooldown_event(&mut p).map(WorldEvent::CooldownCleared).into_iter().collect()
    } else if packet.opcode == opcodes::SMSG_INITIAL_SPELLS {
        let mut p = packet;
        match super::messages_p0::parse_initial_spells_complet(&mut p) {
            Some((spells, cooldowns)) => {
                let mut events = vec![WorldEvent::InitialSpells(spells)];
                if !cooldowns.is_empty() {
                    events.push(WorldEvent::InitialSpellCooldowns(cooldowns));
                }
                events
            }
            None => {
                tracing::warn!("SMSG_INITIAL_SPELLS tronqué ({} octets), ignoré", p.data.len());
                Vec::new()
            }
        }
    } else if packet.opcode == opcodes::SMSG_ACTION_BUTTONS {
        let buttons = super::spell::parse_action_buttons(packet);
        vec![WorldEvent::ActionButtons(buttons)]
    } else if packet.opcode == opcodes::SMSG_TALENTS_INFO {
        let mut evenements: Vec<WorldEvent> =
            super::talents::parse_talents_info(&packet).into_iter().map(WorldEvent::TalentsInfo).collect();
        evenements.extend(super::talents::parse_talents_familier(&packet).into_iter().map(WorldEvent::TalentsFamilier));
        evenements
    } else if packet.opcode == opcodes::SMSG_TRIGGER_CINEMATIC {
        super::cinematic::parse_trigger(&packet.data).map(WorldEvent::TriggerCinematic).into_iter().collect()
    } else if packet.opcode == opcodes::SMSG_TRIGGER_MOVIE {
        super::cinematic::parse_trigger(&packet.data).map(WorldEvent::TriggerMovie).into_iter().collect()
    } else if packet.opcode == opcodes::SMSG_LEARNED_SPELL {
        super::spell::parse_learned_spell(packet).into_iter().map(WorldEvent::LearnedSpell).collect()
    } else if packet.opcode == opcodes::SMSG_REMOVED_SPELL {
        super::spell::parse_removed_spell(packet).into_iter().map(WorldEvent::RemovedSpell).collect()
    } else if packet.opcode == opcodes::SMSG_TRAINER_LIST {
        super::spell::parse_trainer_list(packet).into_iter().map(WorldEvent::TrainerList).collect()
    } else if packet.opcode == opcodes::SMSG_LIST_INVENTORY {
        super::vendor::parse_list_inventory(packet).into_iter().map(WorldEvent::VendorList).collect()
    } else if packet.opcode == opcodes::SMSG_SHOW_MAILBOX {
        if packet.data.len() >= 8 {
            let guid = u64::from_le_bytes(packet.data[0..8].try_into().unwrap_or([0; 8]));
            vec![WorldEvent::ShowMailbox(guid)]
        } else {
            Vec::new()
        }
    } else if packet.opcode == opcodes::SMSG_MAIL_LIST_RESULT {
        super::mail::parse_mail_list(packet).into_iter().map(WorldEvent::MailList).collect()
    } else if packet.opcode == opcodes::SMSG_LOGOUT_RESPONSE {
        // Ordre d'AzerothCore (`LogoutResponse`) : resultat u32, immediat u8.
        if packet.data.len() >= 5 {
            let result = u32::from_le_bytes(packet.data[0..4].try_into().unwrap_or([0; 4]));
            vec![WorldEvent::LogoutResponse { result, instant: packet.data[4] != 0 }]
        } else {
            Vec::new()
        }
    } else if packet.opcode == opcodes::SMSG_LOGOUT_COMPLETE {
        vec![WorldEvent::LogoutComplete]
    } else if packet.opcode == opcodes::SMSG_LFG_PLAYER_INFO {
        super::lfg::parse_lfg_player_info(packet).into_iter().map(WorldEvent::LfgInfosJoueur).collect()
    } else if matches!(
        packet.opcode,
        opcodes::SMSG_LFG_UPDATE_PLAYER
            | opcodes::SMSG_LFG_UPDATE_PARTY
            | opcodes::SMSG_LFG_QUEUE_STATUS
            | opcodes::SMSG_LFG_PROPOSAL_UPDATE
            | opcodes::SMSG_LFG_ROLE_CHECK_UPDATE
            | opcodes::SMSG_LFG_JOIN_RESULT
            | opcodes::SMSG_LFG_BOOT_PROPOSAL_UPDATE
            | opcodes::SMSG_LFG_TELEPORT_DENIED
            | opcodes::SMSG_LFG_DISABLED
            | opcodes::SMSG_LFG_OFFER_CONTINUE
            | opcodes::SMSG_LFG_PLAYER_REWARD
            | opcodes::SMSG_LFG_UPDATE_LIST
    ) {
        let op = packet.opcode;
        super::lfg::parse_cycle(op, packet).into_iter().map(WorldEvent::Lfg).collect()
    } else if packet.opcode == opcodes::SMSG_SEND_MAIL_RESULT {
        let mut p = packet;
        super::messages_p0::parse_send_mail_result(&mut p)
            .map(|r| {
                vec![WorldEvent::SendMailResult {
                    mail_id: r.mail_id,
                    action: r.action,
                    error: r.error,
                    equip_error: r.equip_error,
                    item_taken: r.item_guid_low.zip(r.item_count),
                }]
            })
            .unwrap_or_default()
    } else if packet.opcode == opcodes::SMSG_SHOW_BANK {
        super::bank::parse_show_bank(packet).into_iter().map(WorldEvent::ShowBank).collect()
    } else if packet.opcode == opcodes::SMSG_BUY_BANK_SLOT_RESULT {
        super::bank::parse_buy_bank_slot_result(packet).into_iter().map(WorldEvent::BuyBankSlotResult).collect()
    } else if packet.opcode == opcodes::SMSG_GUILD_BANK_LIST {
        super::bank::parse_guild_bank_list(packet).into_iter().map(WorldEvent::GuildBankList).collect()
    } else if packet.opcode == opcodes::SMSG_WEATHER {
        let mut p = packet;
        super::messages_p0::parse_weather(&mut p)
            .map(|(weather_type, grade, abrupt)| vec![WorldEvent::Weather { weather_type, grade, abrupt }])
            .unwrap_or_default()
    } else if packet.opcode == opcodes::SMSG_LOGIN_SETTIMESPEED {
        // Format AC (`Player.cpp:11712`, 12 octets) : date compactée u32, vitesse f32,
        // puis un u32 « ajouté en 3.1.2 » toujours à zéro dans ce checkout, non exposé.
        if packet.data.len() >= 8 {
            let game_time = u32::from_le_bytes(packet.data[0..4].try_into().unwrap_or([0; 4]));
            let speed = f32::from_le_bytes(packet.data[4..8].try_into().unwrap_or([0; 4]));
            vec![WorldEvent::GameTime { game_time, speed }]
        } else {
            Vec::new()
        }
    } else if packet.opcode == opcodes::SMSG_MESSAGECHAT {
        if let Some(msg) = super::chat::parse_message_chat(&packet) {
            if msg.chat_type == 0 && quest3d_plateforme::env::var_os("QUEST3D_QUALIFICATION_TRACE").is_some() {
                eprintln!("[qualification-server] {}", msg.text);
            }
            vec![WorldEvent::ChatMessage(msg)]
        } else {
            Vec::new()
        }
    } else if packet.opcode == opcodes::SMSG_POWER_UPDATE {
        // GUID compact, type de ressource, valeur : un changement de ressource d'une unité.
        let mut p = packet;
        let guid = p.read_packed_guid();
        if p.remaining() < 5 {
            return Vec::new();
        }
        let (kind, valeur) = (p.read_u8(), p.read_u32());
        let mut fields = UpdateFields::default();
        if let Some(case) = fields.powers.get_mut(kind as usize) {
            *case = Some(if matches!(kind, 1 | 6) { valeur / 10 } else { valeur });
            vec![WorldEvent::Object(Box::new(ObjectUpdate::Values { guid, fields }))]
        } else {
            Vec::new()
        }
    } else if packet.opcode == opcodes::SMSG_AURA_UPDATE {
        super::auras::parse_aura_updates(&packet, false)
            .map(|(_, m)| m.into_iter().map(WorldEvent::Aura).collect())
            .unwrap_or_default()
    } else if packet.opcode == opcodes::SMSG_AURA_UPDATE_ALL {
        // TSK-541 : la liste complete d'une unite (a l'apparition, au
        // changement de cible) ; les cases absentes n'existent plus.
        super::auras::parse_aura_updates(&packet, true)
            .map(|(guid, m)| vec![WorldEvent::AurasCompletes(guid, m.into_iter().filter_map(|u| u.aura).collect())])
            .unwrap_or_default()
    } else if packet.opcode == opcodes::MSG_CHANNEL_START {
        super::channel::parse_channel_start(&packet).into_iter().map(WorldEvent::ChannelStart).collect()
    } else if packet.opcode == opcodes::MSG_CHANNEL_UPDATE {
        super::channel::parse_channel_update(&packet).into_iter().map(WorldEvent::ChannelUpdate).collect()
    } else if packet.opcode == opcodes::SMSG_INVENTORY_CHANGE_FAILURE {
        let mut p = packet;
        super::messages_p0::parse_inventory_change_failure(&mut p)
            .map(|f| vec![WorldEvent::InventoryChangeFailure { error_code: f.error_code, detail: Box::new(f) }])
            .unwrap_or_default()
    } else if packet.opcode == opcodes::SMSG_BINDER_CONFIRM {
        if packet.data.len() >= 8 {
            vec![WorldEvent::BinderConfirm(u64::from_le_bytes(packet.data[0..8].try_into().unwrap_or([0; 8])))]
        } else {
            Vec::new()
        }
    } else if packet.opcode == opcodes::SMSG_BINDPOINTUPDATE {
        if packet.data.len() >= 20 {
            let x = f32::from_le_bytes(packet.data[0..4].try_into().unwrap_or([0; 4]));
            let y = f32::from_le_bytes(packet.data[4..8].try_into().unwrap_or([0; 4]));
            let z = f32::from_le_bytes(packet.data[8..12].try_into().unwrap_or([0; 4]));
            let map_id = u32::from_le_bytes(packet.data[12..16].try_into().unwrap_or([0; 4]));
            let zone_id = u32::from_le_bytes(packet.data[16..20].try_into().unwrap_or([0; 4]));
            vec![WorldEvent::BindPointUpdate { x, y, z, map_id, zone_id }]
        } else {
            Vec::new()
        }
    } else if packet.opcode == opcodes::SMSG_NEW_WORLD {
        if packet.data.len() >= 20 {
            let map_id = u32::from_le_bytes(packet.data[0..4].try_into().unwrap_or([0; 4]));
            let x = f32::from_le_bytes(packet.data[4..8].try_into().unwrap_or([0; 4]));
            let y = f32::from_le_bytes(packet.data[8..12].try_into().unwrap_or([0; 4]));
            let z = f32::from_le_bytes(packet.data[12..16].try_into().unwrap_or([0; 4]));
            let orientation = f32::from_le_bytes(packet.data[16..20].try_into().unwrap_or([0; 4]));
            vec![WorldEvent::TeleportNewWorld { map_id, x, y, z, orientation }]
        } else {
            Vec::new()
        }
    } else if packet.opcode == opcodes::SMSG_SPELLLOGMISS {
        let mut p = packet;
        super::combat::parse_spell_log_miss(&mut p).into_iter().map(|x| WorldEvent::Combat(Box::new(x))).collect()
    } else if packet.opcode == opcodes::SMSG_SPELLENERGIZELOG {
        let mut p = packet;
        super::combat::parse_spell_energize_log(&mut p).into_iter().map(|x| WorldEvent::Combat(Box::new(x))).collect()
    } else if packet.opcode == opcodes::SMSG_SPELLDISPELLOG || packet.opcode == opcodes::SMSG_SPELLSTEALLOG {
        let vole = packet.opcode == opcodes::SMSG_SPELLSTEALLOG;
        let mut p = packet;
        super::combat::parse_spell_dispel_log(&mut p, vole).into_iter().map(|x| WorldEvent::Combat(Box::new(x))).collect()
    } else if packet.opcode == opcodes::SMSG_SPELLINSTAKILLLOG {
        let mut p = packet;
        super::combat::parse_spell_instakill_log(&mut p).into_iter().map(|x| WorldEvent::Combat(Box::new(x))).collect()
    } else if packet.opcode == opcodes::SMSG_SPELLDAMAGESHIELD {
        let mut p = packet;
        super::combat::parse_spell_damage_shield(&mut p).into_iter().map(|x| WorldEvent::Combat(Box::new(x))).collect()
    } else if packet.opcode == opcodes::SMSG_SPELLLOGEXECUTE {
        let mut p = packet;
        super::combat::parse_spell_log_execute(&mut p).into_iter().map(|x| WorldEvent::Combat(Box::new(x))).collect()
    } else if packet.opcode == opcodes::SMSG_SPELLHEALLOG {
        let mut p = packet;
        super::combat::parse_spell_heal_log(&mut p).into_iter().map(|x| WorldEvent::Combat(Box::new(x))).collect()
    } else if packet.opcode == opcodes::SMSG_LOG_XPGAIN {
        let mut p = packet;
        super::progression::parse_log_xpgain(&mut p).into_iter().map(WorldEvent::GainDXp).collect()
    } else if packet.opcode == opcodes::SMSG_LEVELUP_INFO {
        let mut p = packet;
        super::progression::parse_levelup_info(&mut p).into_iter().map(WorldEvent::MonteeDeNiveau).collect()
    } else if packet.opcode == opcodes::SMSG_RESURRECT_REQUEST {
        let mut p = packet;
        super::progression::parse_resurrect_request(&mut p).into_iter().map(WorldEvent::DemandeDeResurrection).collect()
    } else if packet.opcode == opcodes::SMSG_MOVE_KNOCK_BACK {
        let mut p = packet;
        super::movement::parse_knock_back(&mut p).into_iter().map(WorldEvent::Projection).collect()
    } else if packet.opcode == opcodes::SMSG_MOVE_SET_CAN_FLY || packet.opcode == opcodes::SMSG_MOVE_UNSET_CAN_FLY {
        let autorise = packet.opcode == opcodes::SMSG_MOVE_SET_CAN_FLY;
        let mut p = packet;
        super::movement::parse_set_can_fly(&mut p)
            .into_iter()
            .map(|(guid, compteur)| WorldEvent::VolAutorise { guid, compteur, autorise })
            .collect()
    } else if super::speed_change::TypeVitesse::depuis_opcode(packet.opcode).is_some() {
        // TSK-762 C03 -- format AC `Unit::SetSpeed` (voir `speed_change.rs`).
        let mut p = packet;
        let opcode = p.opcode;
        match super::speed_change::parse_changement_de_vitesse(opcode, &mut p) {
            Some(changement) => vec![WorldEvent::ForcedSpeedChange(changement)],
            None => {
                tracing::warn!("TSK-762: changement de vitesse 0x{opcode:X} tronqué ou invalide, ignoré");
                Vec::new()
            }
        }
    } else if let Some((etat, actif)) = super::spline_state::etat_depuis_opcode(packet.opcode) {
        let mut p = packet;
        match super::spline_state::parse_etat_spline(&mut p) {
            Some(guid) => vec![WorldEvent::UnitMoveState { guid, etat, actif }],
            None => {
                tracing::warn!("TSK-762: SMSG_SPLINE_MOVE_* tronqué, ignoré");
                Vec::new()
            }
        }
    } else if let Some(rooted) = super::root::est_un_root(packet.opcode) {
        let mut p = packet;
        match super::root::parse_force_root(&mut p) {
            Some((guid, counter)) => vec![WorldEvent::ForcedRoot { guid, counter, rooted }],
            None => {
                tracing::warn!("TSK-762: root/unroot tronqué, ignoré");
                Vec::new()
            }
        }
    } else if packet.opcode == opcodes::SMSG_CLIENT_CONTROL_UPDATE {
        let mut p = packet;
        match super::control::parse_client_control_update(&mut p) {
            Some((guid, allow_move)) => vec![WorldEvent::ClientControlUpdate { guid, allow_move }],
            None => {
                tracing::warn!("TSK-762: SMSG_CLIENT_CONTROL_UPDATE tronqué, ignoré");
                Vec::new()
            }
        }
    } else if super::speed_change::TypeVitesse::depuis_opcode_spline(packet.opcode).is_some()
        || super::speed_change::TypeVitesse::depuis_opcode_diffuse(packet.opcode).is_some()
    {
        let mut p = packet;
        let opcode = p.opcode;
        let lu = if super::speed_change::TypeVitesse::depuis_opcode_spline(opcode).is_some() {
            super::speed_change::parse_vitesse_spline(opcode, &mut p)
        } else {
            super::speed_change::parse_vitesse_diffusee(opcode, &mut p)
        };
        match lu {
            Some((guid, type_vitesse, vitesse)) => vec![WorldEvent::UnitSpeedChanged { guid, type_vitesse, vitesse }],
            None => {
                tracing::warn!("TSK-762: vitesse d'unité 0x{opcode:X} tronquée ou invalide, ignorée");
                Vec::new()
            }
        }
    } else if packet.opcode == opcodes::MSG_MOVE_TELEPORT_ACK {
        // TSK-428 -- format vérifié dans wowee (`movement_handler.cpp::handleTeleportAck`)
        // et AzerothCore (`Player::SendTeleportAckPacket`) : le serveur envoie MSG_MOVE_TELEPORT_ACK (0x0C7)
        // ou MSG_MOVE_TELEPORT (0x0C5) avec le payload : packed guid + counter(u32) + moveFlags(u32)
        // + moveFlags2(u16, WotLK) + moveTime(u32) + x/y/z/orientation(f32).
        let mut p = packet;
        let guid = p.read_packed_guid();
        if !p.has_remaining(4) {
            Vec::new()
        } else {
            let counter = p.read_u32();
            if !p.has_remaining(4 + 2 + 4 + 4 * 4) {
                Vec::new()
            } else {
                p.read_u32(); // moveFlags
                p.read_u16(); // moveFlags2 (WotLK)
                let move_time = p.read_u32();
                let x = p.read_f32();
                let y = p.read_f32();
                let z = p.read_f32();
                let orientation = p.read_f32();
                vec![WorldEvent::ForcedTeleport { guid, counter, move_time, x, y, z, orientation }]
            }
        }
    } else if packet.opcode == opcodes::SMSG_SHOWTAXINODES {
        super::taxi::parse_show_taxinodes(packet).into_iter().map(WorldEvent::ShowTaxiNodes).collect()
    } else if packet.opcode == opcodes::SMSG_ACTIVATETAXIREPLY {
        super::taxi::parse_activate_taxi_reply(packet).into_iter().map(WorldEvent::ActivateTaxiReply).collect()
    } else if packet.opcode == opcodes::SMSG_TAXINODE_STATUS {
        super::taxi::parse_taxinode_status(packet).into_iter().map(|(guid, status)| WorldEvent::TaxiNodeStatus { guid, status }).collect()
    } else if packet.opcode == opcodes::MSG_AUCTION_HELLO {
        super::auction::parse_auction_hello(packet).into_iter().map(|(guid, house_id, enabled)| WorldEvent::AuctionHello { guid, house_id, enabled }).collect()
    } else if packet.opcode == opcodes::MSG_TALENT_WIPE_CONFIRM {
        // GUID du maitre puis cout ; un GUID nul est la reponse « aucun talent a remettre a zero ».
        let mut p = packet;
        if p.has_remaining(12) {
            let npc_guid = p.read_u64();
            let cout = p.read_u32();
            if npc_guid != 0 {
                vec![WorldEvent::ProposeRemiseAZero { npc_guid, cout }]
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        }
    } else if packet.opcode == opcodes::SMSG_AUCTION_LIST_RESULT {
        super::auction::parse_auction_list_result(packet).into_iter().map(WorldEvent::AuctionList).collect()
    } else if packet.opcode == opcodes::SMSG_AUCTION_OWNER_LIST_RESULT {
        super::auction::parse_auction_list_result(packet).into_iter().map(WorldEvent::AuctionOwnerList).collect()
    } else if packet.opcode == opcodes::SMSG_AUCTION_BIDDER_LIST_RESULT {
        super::auction::parse_auction_list_result(packet).into_iter().map(WorldEvent::AuctionBidderList).collect()
    } else if packet.opcode == opcodes::SMSG_AUCTION_COMMAND_RESULT {
        super::auction::parse_auction_command_result(packet).into_iter().map(WorldEvent::AuctionCommandResult).collect()
    } else if super::combat::OPCODES_COMBAT_DIVERS.contains(&packet.opcode) || packet.opcode == opcodes::SMSG_DISPEL_FAILED {
        let op = packet.opcode;
        let mut p = packet;
        super::combat::parse_combat_divers(op, &mut p).into_iter().map(|x| WorldEvent::Combat(Box::new(x))).collect()
    } else if packet.opcode == opcodes::SMSG_CLEAR_COOLDOWN {
        let mut p = packet;
        if p.has_remaining(12) {
            vec![WorldEvent::RechargeEffacee { spell_id: p.read_u32(), guid: p.read_u64() }]
        } else {
            Vec::new()
        }
    } else if packet.opcode == opcodes::SMSG_MODIFY_COOLDOWN {
        let mut p = packet;
        if p.has_remaining(16) {
            vec![WorldEvent::RechargeModifiee { spell_id: p.read_u32(), guid: p.read_u64(), delta_ms: p.read_u32() as i32 }]
        } else {
            Vec::new()
        }
    } else if packet.opcode == opcodes::SMSG_SUPERCEDED_SPELL {
        let mut p = packet;
        if p.has_remaining(8) {
            vec![WorldEvent::SortRemplace { ancien: p.read_u32(), nouveau: p.read_u32() }]
        } else {
            Vec::new()
        }
    } else if packet.opcode == opcodes::SMSG_CHAT_PLAYER_NOT_FOUND {
        let mut p = packet;
        vec![WorldEvent::JoueurIntrouvable(p.read_string())]
    } else if packet.opcode == opcodes::SMSG_WHOIS {
        let mut p = packet;
        vec![WorldEvent::Whois(p.read_string())]
    } else if packet.opcode == opcodes::MSG_MINIMAP_PING {
        let mut p = packet;
        if p.has_remaining(16) {
            vec![WorldEvent::PingMinimap { guid: p.read_u64(), x: p.read_f32(), y: p.read_f32() }]
        } else {
            Vec::new()
        }
    } else if matches!(packet.opcode, opcodes::SMSG_AUCTION_BIDDER_NOTIFICATION | opcodes::SMSG_AUCTION_OWNER_NOTIFICATION | opcodes::SMSG_AUCTION_REMOVED_NOTIFICATION) {
        let op = packet.opcode;
        super::auction::parse_avis_hotel(op, packet).into_iter().map(WorldEvent::AvisHotel).collect()
    } else if packet.opcode == opcodes::SMSG_BATTLEFIELD_STATUS {
        super::pvp::parse_battlefield_status(packet).into_iter().map(WorldEvent::BattlefieldStatus).collect()
    } else if super::classes::OPCODES_CLASSES.contains(&packet.opcode) {
        let op = packet.opcode;
        super::classes::parse_classe(op, packet).into_iter().map(WorldEvent::Classe).collect()
    } else if super::suivi_de_quete::OPCODES_SUIVI_DE_QUETE.contains(&packet.opcode) {
        let op = packet.opcode;
        super::suivi_de_quete::parse_suivi_de_quete(op, packet).into_iter().map(WorldEvent::Quete).collect()
    } else if super::canaux::OPCODES_CANAUX.contains(&packet.opcode) {
        let op = packet.opcode;
        super::canaux::parse_canal(op, packet).into_iter().map(WorldEvent::Canal).collect()
    } else if super::ambiance::OPCODES_AMBIANCE.contains(&packet.opcode) {
        let op = packet.opcode;
        super::ambiance::parse_ambiance(op, packet).into_iter().map(WorldEvent::Ambiance).collect()
    } else if super::gameobjects::OPCODES_GAMEOBJECTS.contains(&packet.opcode) {
        let op = packet.opcode;
        super::gameobjects::parse_gameobject(op, packet).into_iter().map(WorldEvent::Gameobject).collect()
    } else if packet.opcode == opcodes::SMSG_PLAYER_VEHICLE_DATA || packet.opcode == opcodes::SMSG_ON_CANCEL_EXPECTED_RIDE_VEHICLE_AURA {
        let op = packet.opcode;
        super::vehicule::parse_vehicule(op, packet).into_iter().map(WorldEvent::Vehicule).collect()
    } else if super::services::OPCODES_SERVICE.contains(&packet.opcode) {
        let op = packet.opcode;
        super::services::parse_service(op, packet).into_iter().map(WorldEvent::Service).collect()
    } else if super::pvp::OPCODES_PVP.contains(&packet.opcode) || packet.opcode == opcodes::SMSG_SPIRIT_HEALER_CONFIRM {
        let op = packet.opcode;
        super::pvp::parse_pvp(op, packet).into_iter().map(WorldEvent::Pvp).collect()
    } else if matches!(
        packet.opcode,
        opcodes::SMSG_GMTICKET_GETTICKET
            | opcodes::SMSG_GMTICKET_SYSTEMSTATUS
            | opcodes::SMSG_GMTICKET_CREATE
            | opcodes::SMSG_GMTICKET_UPDATETEXT
            | opcodes::SMSG_GMTICKET_DELETETICKET
    ) {
        let op = packet.opcode;
        super::ticket::parse(op, packet).into_iter().map(WorldEvent::Ticket).collect()
    } else if packet.opcode == opcodes::SMSG_PET_SPELLS {
        super::familier::parse_pet_spells(packet).into_iter().map(WorldEvent::BarreFamilier).collect()
    } else if packet.opcode == opcodes::MSG_LIST_STABLED_PETS {
        super::stable::parse_liste(packet).into_iter().map(WorldEvent::Ecurie).collect()
    } else if packet.opcode == opcodes::SMSG_STABLE_RESULT {
        super::stable::parse_resultat(packet).into_iter().map(WorldEvent::ResultatEcurie).collect()
    } else if packet.opcode == opcodes::SMSG_PET_MODE {
        super::familier::parse_pet_mode(packet).into_iter().map(WorldEvent::ModeFamilier).collect()
    } else if packet.opcode == opcodes::SMSG_INSPECT_TALENT {
        // TSK-996 suite : `SMSG_INSPECT_RESULTS_UPDATE` (0x115) n'est emis ni par AzerothCore ni par
        // TrinityCore 3.3.5 (`HandleInspectOpcode` envoie `SMSG_INSPECT_TALENT`) : il n'est plus
        // lu avec ce format suppose.
        super::inspect::parse_inspect_talent(&packet).into_iter().map(WorldEvent::InspectTalent).collect()
    } else if super::requetes::OPCODES_REQUETES.contains(&packet.opcode) {
        let op = packet.opcode;
        super::requetes::parse_requete(op, packet).into_iter().map(WorldEvent::Requete).collect()
    } else if super::personnage::OPCODES_PERSONNAGE.contains(&packet.opcode) {
        let op = packet.opcode;
        super::personnage::parse_personnage(op, packet).into_iter().map(WorldEvent::Personnage).collect()
    } else if super::joueur::OPCODES_JOUEUR.contains(&packet.opcode) {
        let op = packet.opcode;
        super::joueur::parse_joueur(op, packet).into_iter().map(WorldEvent::Joueur).collect()
    } else if super::inventaire::OPCODES_INVENTAIRE.contains(&packet.opcode) {
        let op = packet.opcode;
        super::inventaire::parse_inventaire(op, packet).into_iter().map(WorldEvent::Inventaire).collect()
    } else if super::systeme::OPCODES_SYSTEME.contains(&packet.opcode) {
        let op = packet.opcode;
        super::systeme::parse_systeme(op, packet).into_iter().map(WorldEvent::Systeme).collect()
    } else if packet.opcode == opcodes::SMSG_GM_MESSAGECHAT {
        super::chat::parse_gm_message_chat(&packet).into_iter().map(WorldEvent::ChatMessage).collect()
    } else if super::familier::OPCODES_FAMILIER.contains(&packet.opcode) {
        let op = packet.opcode;
        super::familier::parse_familier(op, packet).into_iter().map(WorldEvent::Familier).collect()
    } else if packet.opcode == opcodes::SMSG_CONTACT_LIST {
        super::social::parse_contact_list(packet).into_iter().map(WorldEvent::Contacts).collect()
    } else if packet.opcode == opcodes::SMSG_FRIEND_STATUS {
        super::social::parse_friend_status(packet).into_iter().map(WorldEvent::StatutAmi).collect()
    } else if matches!(
        packet.opcode,
        opcodes::SMSG_PARTY_COMMAND_RESULT
            | opcodes::SMSG_GROUP_INVITE
            | opcodes::SMSG_GROUP_DECLINE
            | opcodes::SMSG_PLAYED_TIME
            | opcodes::MSG_RANDOM_ROLL
            | opcodes::SMSG_GROUP_LIST
            | opcodes::SMSG_GROUP_DESTROYED
            | opcodes::SMSG_GROUP_UNINVITE
            | opcodes::MSG_RAID_TARGET_UPDATE
            | opcodes::SMSG_PARTY_MEMBER_STATS
            | opcodes::SMSG_PARTY_MEMBER_STATS_FULL
            | opcodes::SMSG_QUEST_CONFIRM_ACCEPT
            | opcodes::SMSG_SUMMON_REQUEST
            | opcodes::MSG_QUEST_PUSH_RESULT
            | opcodes::SMSG_LOOT_START_ROLL
            | opcodes::SMSG_LOOT_ROLL
            | opcodes::SMSG_LOOT_ROLL_WON
            | opcodes::SMSG_LOOT_ALL_PASSED
            | opcodes::MSG_RAID_READY_CHECK
            | opcodes::MSG_RAID_READY_CHECK_CONFIRM
            | opcodes::MSG_RAID_READY_CHECK_FINISHED
            | opcodes::SMSG_GROUP_SET_LEADER
            | opcodes::SMSG_REAL_GROUP_UPDATE
            | opcodes::SMSG_RAID_GROUP_ONLY
            | opcodes::SMSG_LOOT_MASTER_LIST
            | opcodes::SMSG_LOOT_MONEY_NOTIFY
            | opcodes::SMSG_LOOT_CLEAR_MONEY
            | opcodes::SMSG_LOOT_RELEASE_RESPONSE
    ) {
        let op = packet.opcode;
        super::groupe::parse(op, packet).into_iter().map(WorldEvent::Groupe).collect()
    } else if matches!(
        packet.opcode,
        opcodes::SMSG_ALL_ACHIEVEMENT_DATA
            | opcodes::SMSG_ACHIEVEMENT_EARNED
            | opcodes::SMSG_CRITERIA_UPDATE
            | opcodes::SMSG_ACHIEVEMENT_DELETED
            | opcodes::SMSG_CRITERIA_DELETED
            | opcodes::SMSG_TITLE_EARNED
            | opcodes::SMSG_SERVER_FIRST_ACHIEVEMENT
            | opcodes::SMSG_RESPOND_INSPECT_ACHIEVEMENTS
    ) {
        let op = packet.opcode;
        super::hauts_faits::parse(op, packet).into_iter().map(WorldEvent::HautFait).collect()
    } else if matches!(
        packet.opcode,
        opcodes::SMSG_CALENDAR_SEND_CALENDAR
            | opcodes::SMSG_CALENDAR_SEND_NUM_PENDING
            | opcodes::SMSG_CALENDAR_COMMAND_RESULT
            | opcodes::SMSG_CALENDAR_SEND_EVENT
            | opcodes::SMSG_CALENDAR_EVENT_INVITE
            | opcodes::SMSG_CALENDAR_EVENT_INVITE_REMOVED
            | opcodes::SMSG_CALENDAR_EVENT_STATUS
            | opcodes::SMSG_CALENDAR_EVENT_INVITE_ALERT
            | opcodes::SMSG_CALENDAR_EVENT_INVITE_REMOVED_ALERT
            | opcodes::SMSG_CALENDAR_EVENT_INVITE_STATUS_ALERT
            | opcodes::SMSG_CALENDAR_EVENT_REMOVED_ALERT
            | opcodes::SMSG_CALENDAR_EVENT_UPDATED_ALERT
            | opcodes::SMSG_CALENDAR_EVENT_MODERATOR_STATUS_ALERT
            | opcodes::SMSG_CALENDAR_CLEAR_PENDING_ACTION
    ) {
        let op = packet.opcode;
        let lecture = match op {
            // TSK-816 : le calendrier puis sa suite (remises de raid, fetes modifiees).
            opcodes::SMSG_CALENDAR_SEND_CALENDAR | opcodes::SMSG_CALENDAR_SEND_NUM_PENDING | opcodes::SMSG_CALENDAR_COMMAND_RESULT => {
                super::calendrier::parse_tout(op, packet)
            }
            _ => super::calendrier::parse_edition(op, packet).into_iter().collect(),
        };
        lecture.into_iter().map(WorldEvent::Calendrier).collect()
    } else if matches!(
        packet.opcode,
        opcodes::SMSG_GUILD_ROSTER
            | opcodes::SMSG_GUILD_QUERY_RESPONSE
            | opcodes::SMSG_GUILD_INFO
            | opcodes::SMSG_GUILD_INVITE
            | opcodes::SMSG_GUILD_EVENT
            | opcodes::SMSG_GUILD_COMMAND_RESULT
            | opcodes::SMSG_PETITION_SHOWLIST
            | opcodes::SMSG_PETITION_SHOW_SIGNATURES
            | opcodes::SMSG_PETITION_SIGN_RESULTS
            | opcodes::SMSG_TURN_IN_PETITION_RESULTS
            | opcodes::SMSG_PETITION_QUERY_RESPONSE
            | opcodes::MSG_GUILD_PERMISSIONS
            | opcodes::MSG_GUILD_BANK_LOG_QUERY
            | opcodes::MSG_GUILD_EVENT_LOG_QUERY
            | opcodes::MSG_PETITION_RENAME
            | opcodes::MSG_PETITION_DECLINE
            | opcodes::MSG_SAVE_GUILD_EMBLEM
            | opcodes::MSG_TABARDVENDOR_ACTIVATE
            | opcodes::MSG_QUERY_GUILD_BANK_TEXT
    ) {
        let op = packet.opcode;
        super::guilde::parse(op, packet).into_iter().map(WorldEvent::Guilde).collect()
    } else if matches!(
        packet.opcode,
        opcodes::SMSG_RAID_INSTANCE_INFO
            | opcodes::SMSG_RAID_INSTANCE_MESSAGE
            | opcodes::SMSG_INSTANCE_RESET
            | opcodes::SMSG_INSTANCE_RESET_FAILED
            | opcodes::SMSG_INSTANCE_SAVE_CREATED
            | opcodes::MSG_SET_DUNGEON_DIFFICULTY
            | opcodes::MSG_SET_RAID_DIFFICULTY
            | opcodes::SMSG_INSTANCE_DIFFICULTY
            | opcodes::SMSG_INSTANCE_LOCK_WARNING_QUERY
    ) {
        let op = packet.opcode;
        super::instances::parse(op, packet).into_iter().map(WorldEvent::Instance).collect()
    } else if matches!(
        packet.opcode,
        opcodes::SMSG_TRANSFER_ABORTED | opcodes::SMSG_AREA_TRIGGER_MESSAGE | opcodes::SMSG_TRANSFER_PENDING
    ) {
        let op = packet.opcode;
        super::area_trigger::parse(op, packet).into_iter().map(WorldEvent::Declencheur).collect()
    } else if packet.opcode == opcodes::SMSG_WHO {
        super::social::parse_who(packet).into_iter().map(WorldEvent::ResultatQui).collect()
    } else if packet.opcode == opcodes::SMSG_TRADE_STATUS {
        super::trade::parse_trade_status(packet).into_iter().map(WorldEvent::TradeStatus).collect()
    } else if packet.opcode == opcodes::SMSG_TRADE_STATUS_EXTENDED {
        super::trade::parse_trade_status_extended(packet).into_iter().map(WorldEvent::TradeStatusExtended).collect()
    } else if packet.opcode == opcodes::MSG_INSPECT_HONOR_STATS {
        super::inspect::parse_inspect_honor_stats(&packet).into_iter().map(WorldEvent::InspectHonorStats).collect()
    } else if packet.opcode == opcodes::MSG_INSPECT_ARENA_TEAMS {
        super::inspect::parse_inspect_arena_teams(&packet).into_iter().map(WorldEvent::InspectArenaTeamStats).collect()
    } else if packet.opcode == opcodes::SMSG_LEARNED_DANCE_MOVES {
        // TSK-920 : envoye par AzerothCore a l'entree en jeu (163 fois dans les sessions du 8 au 10
        // novembre) ; le studio de danse n'a jamais ete ouvert en 3.3.5a, rien a afficher.
        Vec::new()
    } else {
        signaler_opcode_inconnu(packet.opcode, packet.data.len());
        Vec::new()
    }
}

/// TSK-920 : opcodes sans handler, journalises une fois chacun avec le nombre de distincts vus
/// (ils etaient ecartes en silence).
static OPCODES_INCONNUS: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<u16>>> = std::sync::OnceLock::new();

fn signaler_opcode_inconnu(opcode: u16, taille: usize) {
    let Ok(mut vus) = OPCODES_INCONNUS.get_or_init(Default::default).lock() else { return };
    if vus.insert(opcode) {
        tracing::warn!("opcode serveur sans handler : 0x{opcode:04X} ({taille} octets) -- {} opcode(s) inconnu(s) distincts", vus.len());
    }
}

/// TSK-087 : sous-ensemble "au sol" des `MSG_MOVE_*` -- même liste que
/// celle déjà envoyée par ce client (`opcodes.rs`), plus quelques opcodes
/// reçus uniquement (jump/fall land/facing). `MSG_MOVE_HEARTBEAT` inclus --
/// c'est aussi ce que le client local envoie, mais rien n'empêche de le
/// recevoir pour un autre joueur.
pub(crate) fn is_incoming_move_opcode(opcode: u16) -> bool {
    matches!(
        opcode,
        opcodes::MSG_MOVE_HEARTBEAT
            | opcodes::MSG_MOVE_START_FORWARD
            | opcodes::MSG_MOVE_START_BACKWARD
            | opcodes::MSG_MOVE_STOP
            | opcodes::MSG_MOVE_START_STRAFE_LEFT
            | opcodes::MSG_MOVE_START_STRAFE_RIGHT
            | opcodes::MSG_MOVE_STOP_STRAFE
            | opcodes::MSG_MOVE_JUMP
            | opcodes::MSG_MOVE_START_TURN_LEFT
            | opcodes::MSG_MOVE_START_TURN_RIGHT
            | opcodes::MSG_MOVE_STOP_TURN
            | opcodes::MSG_MOVE_FALL_LAND
            | opcodes::MSG_MOVE_SET_FACING
            // Teleportation d'un AUTRE joueur (`Player::SendTeleportPacket`) : meme charge qu'un
            // mouvement diffuse (guid + MovementInfo), sans compteur d'accuse de reception.
            | opcodes::MSG_MOVE_TELEPORT
            // TSK-1001 : tangage en nage, chute remise, changement de transport, gravite et hauteur de
            // collision d'un autre joueur (`HandleMovementOpcodes`, meme charge, suffixe ignore).
            | opcodes::MSG_MOVE_SET_PITCH
            | opcodes::CMSG_MOVE_FALL_RESET
            | opcodes::CMSG_MOVE_CHNG_TRANSPORT
            | opcodes::MSG_MOVE_GRAVITY_CHNG
            | opcodes::MSG_MOVE_SET_COLLISION_HGT
    )
}

/// Lance le handshake complet dans un thread dédié, puis (si réussi) les
/// threads lecteur/écrivain. Retourne immédiatement -- tout est
/// asynchrone via les deux channels de `WorldHandle`.
/// TSK-1202 : dans le navigateur, `super::dispatch_wasm::spawn` (meme contrat, WebSocket du relais).
#[cfg(not(target_arch = "wasm32"))]
pub fn spawn(
    host: String,
    port: u16,
    account_name: String,
    session_key: Vec<u8>,
    realm_id: u32,
) -> WorldHandle {
    let (events_tx, events_rx) = channel::<WorldEvent>();
    let (commands_tx, commands_rx) = channel::<WorldCommand>();

    std::thread::spawn(move || {
        let pending = socket::connect_and_enum(&host, port, &account_name, &session_key, realm_id);
        let mut pending = match pending {
            Ok(p) => p,
            Err(e) => {
                let _ = events_tx.send(WorldEvent::ConnectFailed(e.to_string()));
                return;
            }
        };
        if events_tx.send(WorldEvent::Characters(pending.characters.clone())).is_err() {
            return;
        }

        // Bloque jusqu'au choix de personnage fait sur l'écran de connexion
        // -- rien d'autre à faire tant qu'aucun `SelectCharacter` n'arrive
        // (un `Move` ne devrait jamais être envoyé avant "in world", mais
        // on l'ignore par sécurité plutôt que de planter le handshake).
        let chosen_guid = loop {
            match commands_rx.recv() {
                Ok(WorldCommand::SelectCharacter(guid)) => break guid,
                Ok(WorldCommand::CreateCharacter(req)) => {
                    match pending.create_character(&req) {
                        Ok(result) => {
                            let success = result == socket::CharCreateResult::Success;
                            if events_tx.send(WorldEvent::CharCreateResult(result)).is_err() {
                                return;
                            }
                            // Rafraîchit la liste affichée sur l'écran de
                            // connexion pour faire apparaître le nouveau
                            // personnage -- pas de retry si ça échoue, le
                            // joueur peut retenter la création.
                            if success && pending.refresh_char_enum().is_ok()
                                && events_tx.send(WorldEvent::Characters(pending.characters.clone())).is_err()
                            {
                                return;
                            }
                        }
                        Err(e) => {
                            if events_tx.send(WorldEvent::ConnectFailed(e.to_string())).is_err() {
                                return;
                            }
                        }
                    }
                }
                // TSK-998 : services de personnage ; la liste est rafraichie apres un succes.
                Ok(WorldCommand::RenameCharacter { guid, nom }) => {
                    let r = pending.rename_character(guid, &nom);
                    if !service_de_personnage(&mut pending, r, &events_tx) {
                        return;
                    }
                }
                Ok(WorldCommand::CustomizeCharacter { guid, nom, apparence }) => {
                    let r = pending.customize_character(guid, &nom, &apparence);
                    if !service_de_personnage(&mut pending, r, &events_tx) {
                        return;
                    }
                }
                Ok(WorldCommand::ChangeFactionOrRace { faction, guid, nom, apparence, race }) => {
                    let r = pending.change_faction_or_race(faction, guid, &nom, &apparence, race);
                    if !service_de_personnage(&mut pending, r, &events_tx) {
                        return;
                    }
                }
                Ok(WorldCommand::DeleteCharacter(guid)) => {
                    match pending.delete_character(guid) {
                        Ok(result) => {
                            let success = result == socket::CharDeleteResult::Success;
                            if events_tx.send(WorldEvent::CharDeleteResult(result)).is_err() {
                                return;
                            }
                            // Rafraîchit la liste affichée pour faire
                            // disparaître le personnage supprimé -- pas de
                            // retry si ça échoue, le joueur peut retenter.
                            if success && pending.refresh_char_enum().is_ok()
                                && events_tx.send(WorldEvent::Characters(pending.characters.clone())).is_err()
                            {
                                return;
                            }
                        }
                        Err(e) => {
                            if events_tx.send(WorldEvent::ConnectFailed(e.to_string())).is_err() {
                                return;
                            }
                        }
                    }
                }
                Ok(_) => continue,
                Err(_) => return,
            }
        };

        let session = socket::finish_login(pending, chosen_guid);
        let mut session = match session {
            Ok(s) => s,
            Err(e) => {
                let _ = events_tx.send(WorldEvent::ConnectFailed(e.to_string()));
                return;
            }
        };

        let player_guid = session.player_guid;
        let entry = session.entry;
        // TSK-762 : position jointe aux accusés de vitesse, mise à jour par chaque `Move`.
        let derniere_info = MovementInfo {
            time_ms: 0,
            x: entry.x,
            y: entry.y,
            z: entry.z,
            orientation: entry.orientation,
            transport: None, ..Default::default() };
        let characters = session.characters.clone();
        let pending = std::mem::take(&mut session.pending);
        // TSK-958 : l'entree de connexion du journal des paquets, puis les paquets en attente.
        super::replay::noter_la_connexion(&entry, player_guid, characters.iter().find(|c| c.guid == player_guid));
        for p in &pending {
            super::replay::noter(super::replay::RECU, p.opcode, &p.data);
        }
        let _ = events_tx.send(WorldEvent::Connected { entry, player_guid, characters });

        let (mut read_half, mut write_half) = match session.split() {
            Ok(halves) => halves,
            Err(e) => {
                let _ = events_tx.send(WorldEvent::Disconnected(e.to_string()));
                return;
            }
        };

        // Rejoue les paquets ignorés pendant le handshake (voir
        // `WorldSession::pending`) -- typiquement le SMSG_UPDATE_OBJECT de
        // création du joueur lui-même, arrivé avant SMSG_LOGIN_VERIFY_WORLD.
        for packet in pending {
            for event in dispatch_packet(packet) {
                if events_tx.send(event).is_err() {
                    return;
                }
            }
        }

        // TSK-762 : état partagé entre écrivain (ping envoyé, horloge) et lecteur (pong).
        let debut_horloge = Instant::now();
        let pings_en_attente = std::sync::Arc::new(std::sync::Mutex::new(
            std::collections::HashMap::<u32, Instant>::new(),
        ));
        let derniere_latence_ms = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
        let pings_lecteur = pings_en_attente.clone();
        let latence_lecteur = derniere_latence_ms.clone();

        // TSK-607 : l'ecrivain lit une file interne. Les ordres du jeu y passent par un relais qui
        // ajoute `Fin` quand le `WorldHandle` est lache (F12, « Deconnexion » du menu : `handle =
        // None` sans `CMSG_LOGOUT_REQUEST`) ; l'ecrivain ferme alors le socket. Avant, le fil du ping
        // et le lecteur gardaient chacun un `Sender` des ordres du jeu : l'ecrivain ne s'arretait
        // jamais, le socket restait ouvert et le serveur gardait le personnage en jeu (reconnexion
        // refusee, `CHAR_LOGIN_DUPLICATE_CHARACTER`).
        let (interne_tx, interne_rx) = channel::<MessageEcrivain>();
        let relais_jeu = interne_tx.clone();
        std::thread::spawn(move || {
            for command in commands_rx {
                if relais_jeu.send(MessageEcrivain::Commande(command)).is_err() {
                    return;
                }
            }
            let _ = relais_jeu.send(MessageEcrivain::Fin);
        });
        // Reponses de session du lecteur (synchro d'horloge) : leur propre file, relayee.
        let (commandes_session, session_rx) = channel::<WorldCommand>();
        let relais_session = interne_tx.clone();
        std::thread::spawn(move || {
            for command in session_rx {
                if relais_session.send(MessageEcrivain::Commande(command)).is_err() {
                    return;
                }
            }
        });

        // Ping périodique, comme le client officiel (toutes les 30 s).
        let commandes_ping = interne_tx;
        std::thread::spawn(move || {
            let mut counter = 1u32;
            loop {
                std::thread::sleep(quest3d_plateforme::time::Duration::from_secs(30));
                if commandes_ping.send(MessageEcrivain::Commande(WorldCommand::Ping { counter })).is_err() {
                    return;
                }
                counter = counter.wrapping_add(1);
            }
        });

        // Thread écrivain : envoie les paquets de mouvement (QN-7) au fil
        // de l'eau, sans jamais bloquer le thread lecteur.
        let mut ecrivain = Ecrivain { player_guid, derniere_info, debut_horloge, pings_en_attente, derniere_latence_ms };
        std::thread::spawn(move || {
            for message in interne_rx {
                let MessageEcrivain::Commande(command) = message else { break };
                if executer_commande(&mut write_half, &mut ecrivain, command).is_err() {
                    break;
                }
            }
            // Fin de session voulue par le jeu ou socket en erreur : le socket se ferme, le lecteur
            // sort de son `recv` bloquant et le serveur voit la deconnexion tout de suite.
            write_half.fermer();
        });

        // Thread lecteur : dispatch bloquant, un paquet à la fois.
        // TSK-099 (suite) : aucune ligne MOVEMENT/SPLINE dans `smsg.log`
        // sur toute une session malgré une faune visiblement en mouvement
        // côté serveur (confirmé via wowee) -- l'hypothèse "opcode jamais vu"
        // ne suffisait pas à trancher (dédupliqué au premier vu seulement),
        // donc log désormais CHAQUE paquet reçu (opcode + taille), sans
        // dédup, pour repérer un opcode reçu en boucle mais toujours dropé
        // par `dispatch_packet` (branche `else` finale).
        loop {
            match read_half.recv() {
                Ok(packet) => {
                    tracing::info!(
                        "paquet reçu : opcode 0x{:X} ({} octets)",
                        packet.opcode,
                        packet.data.len()
                    );
                    let mut packet = packet;
                    if message_de_session(&mut packet, &commandes_session, &pings_lecteur, &latence_lecteur, &events_tx) {
                        continue;
                    }
                    for event in dispatch_packet(packet) {
                        if events_tx.send(event).is_err() {
                            return;
                        }
                    }
                }
                Err(e) => {
                    let _ = events_tx.send(WorldEvent::Disconnected(e.to_string()));
                    return;
                }
            }
        }
    });

    WorldHandle { events_rx, commands_tx }
}

/// TSK-607 : file interne de l'ecrivain du monde : un ordre a envoyer, ou la fin de la session.
#[allow(clippy::large_enum_variant)] // TSK-1417 : file interne a faible debit : pas de Box pour ne rien changer
enum MessageEcrivain {
    Commande(WorldCommand),
    Fin,
}

/// TSK-762 : messages de session (synchro d'horloge, pong) traites ici, sans passer par l'ECS. Rend
/// `true` si le paquet est consomme. TSK-1202 : partage par le lecteur TCP et celui du navigateur.
pub(crate) fn message_de_session(
    packet: &mut Packet,
    commandes: &Sender<WorldCommand>,
    pings: &std::sync::Mutex<std::collections::HashMap<u32, Instant>>,
    latence: &std::sync::atomic::AtomicU32,
    events_tx: &Sender<WorldEvent>,
) -> bool {
    match packet.opcode {
        opcodes::SMSG_TIME_SYNC_REQ => {
            if let Some(counter) = super::session_sync::parse_time_sync_req(packet) {
                let _ = commandes.send(WorldCommand::TimeSyncResp { counter });
            }
            true
        }
        opcodes::SMSG_PONG => {
            if let Some(counter) = super::session_sync::parse_pong(packet) {
                if let Some(envoye) = pings.lock().unwrap().remove(&counter) {
                    let latency_ms = envoye.elapsed().as_millis() as u32;
                    latence.store(latency_ms, std::sync::atomic::Ordering::Relaxed);
                    let _ = events_tx.send(WorldEvent::Pong { counter, latency_ms });
                }
            }
            true
        }
        _ => false,
    }
}

/// TSK-1202 : etat de l'ecrivain du monde, partage par le fil TCP du bureau et la tache du navigateur.
pub(crate) struct Ecrivain {
    pub(crate) player_guid: u64,
    /// TSK-762 : position jointe aux accusés de vitesse, mise à jour par chaque `Move`.
    pub(crate) derniere_info: MovementInfo,
    pub(crate) debut_horloge: Instant,
    pub(crate) pings_en_attente: std::sync::Arc<std::sync::Mutex<std::collections::HashMap<u32, Instant>>>,
    pub(crate) derniere_latence_ms: std::sync::Arc<std::sync::atomic::AtomicU32>,
}

/// TSK-1202 : traduit une commande en paquet(s) CMSG et l'envoie (meme table sur bureau et navigateur).
pub(crate) fn executer_commande<W: EnvoiMonde>(write_half: &mut W, ecrivain: &mut Ecrivain, command: WorldCommand) -> Result<(), socket::WorldError> {
    match command {
        WorldCommand::RootAck { guid, counter, rooted } => {
            let packet = super::root::build_accuse_de_root(rooted, guid, counter, ecrivain.derniere_info);
            tracing::info!("TSK-762: accusé de {} envoyé (compteur={counter})", if rooted { "root" } else { "unroot" });
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::SpeedAck(changement) => {
            let packet = super::speed_change::build_accuse_de_vitesse(
                changement.type_vitesse,
                ecrivain.player_guid,
                changement.compteur,
                ecrivain.derniere_info,
                changement.vitesse,
            );
            tracing::info!(
                "TSK-762: accusé de vitesse {:?} envoyé (compteur={}, vitesse={})",
                changement.type_vitesse, changement.compteur, changement.vitesse
            );
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::Mouvement { opcode, mut info } => {
            info.time_ms = ecrivain.debut_horloge.elapsed().as_millis() as u32;
            ecrivain.derniere_info = info;
            let packet = super::movement::build_movement_packet(opcode, ecrivain.player_guid, info);
            tracing::debug!("TSK-919: MSG_MOVE 0x{opcode:03X} flags=0x{:X} chute={} ms", info.flags, info.fall_time_ms);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::KnockBackAck { compteur, mut info } => {
            info.time_ms = ecrivain.debut_horloge.elapsed().as_millis() as u32;
            ecrivain.derniere_info = info;
            let packet = super::movement::build_knock_back_ack(ecrivain.player_guid, compteur, info);
            tracing::info!("TSK-919: accuse de projection envoye (compteur={compteur})");
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::Move(mut info) => {
            // TSK-919 : meme horloge que `TIME_SYNC_RESP`, au lieu de l'horloge Bevy.
            info.time_ms = ecrivain.debut_horloge.elapsed().as_millis() as u32;
            ecrivain.derniere_info = info;
            let packet = super::movement::build_movement_packet(
                opcodes::MSG_MOVE_HEARTBEAT,
                ecrivain.player_guid,
                info,
            );
            // TSK-107 (suite) : jusqu'ici seuls les paquets *reçus*
            // étaient loggés dans smsg.log -- aucune trace de ce
            // qui part réellement côté serveur. Sert à vérifier
            // que la position envoyée bouge bien et correspond à
            // ce qui est affiché à l'écran (hypothèse : le
            // serveur garde une vieille position si ce heartbeat
            // ne part pas/ne change jamais après le login).
            tracing::info!(
                "MOVE_SENT pos=({:.1},{:.1},{:.1}) orientation={:.2} time_ms={}",
                info.x, info.y, info.z, info.orientation, info.time_ms
            );
            write_half.send(packet.opcode, &packet.data)
        }
        // Déjà traité avant la boucle (voir plus haut) -- ne
        // devrait plus arriver une fois "in world", no-op si
        // reçu en double.
        WorldCommand::SelectCharacter(_) => Ok(()),
        // Idem -- ne devrait plus arriver une fois "in world".
        WorldCommand::CreateCharacter(_) => Ok(()),
        // Idem -- ne devrait plus arriver une fois "in world".
        WorldCommand::DeleteCharacter(_) => Ok(()),
        WorldCommand::RenameCharacter { .. } | WorldCommand::CustomizeCharacter { .. } | WorldCommand::ChangeFactionOrRace { .. } => Ok(()),
        WorldCommand::SetDeclinedNames { guid, noms } => {
            let packet = super::personnage::build_set_player_declined_names(guid, &noms);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::AutoEquipItemSlot { guid, emplacement } => envoyer_paquet(write_half, super::gestes::build_autoequip_item_slot(guid, emplacement)),
        WorldCommand::AutoStoreBagItem { sac, case, sac_d_arrivee } => envoyer_paquet(write_half, super::gestes::build_autostore_bag_item(sac, case, sac_d_arrivee)),
        WorldCommand::AutoStoreBankItem { sac, case } => envoyer_paquet(write_half, super::gestes::build_autostore_bank_item(sac, case)),
        WorldCommand::SwapInvItem { depuis, vers } => envoyer_paquet(write_half, super::gestes::build_swap_inv_item(depuis, vers)),
        WorldCommand::OpenItem { sac, case } => envoyer_paquet(write_half, super::gestes::build_open_item(sac, case)),
        WorldCommand::WrapItem { sac_du_papier, case_du_papier, sac, case } => envoyer_paquet(write_half, super::gestes::build_wrap_item(sac_du_papier, case_du_papier, sac, case)),
        WorldCommand::MailCreateTextItem { boite, courrier } => envoyer_paquet(write_half, super::gestes::build_mail_create_text_item(boite, courrier)),
        WorldCommand::GameobjReportUse(guid) => envoyer_paquet(write_half, super::gestes::build_gameobj_report_use(guid)),
        WorldCommand::SetAmmo(entree) => envoyer_paquet(write_half, super::gestes::build_set_ammo(entree)),
        WorldCommand::GroupSwapSubGroup { premier, second } => envoyer_paquet(write_half, super::gestes::build_group_swap_sub_group(&premier, &second)),
        WorldCommand::GroupUninviteGuid { guid, motif } => envoyer_paquet(write_half, super::gestes::build_group_uninvite_guid(guid, &motif)),
        WorldCommand::GroupCancel => envoyer_paquet(write_half, super::gestes::build_group_cancel()),
        WorldCommand::RequestPartyMemberStats(guid) => envoyer_paquet(write_half, super::gestes::build_request_party_member_stats(guid)),
        WorldCommand::LeaveBattlefield { type_bg } => envoyer_paquet(write_half, super::gestes::build_leave_battlefield(type_bg)),
        WorldCommand::PvpQueueStatsRequest => envoyer_paquet(write_half, super::gestes::build_pvp_queue_stats_request()),
        WorldCommand::Complain(plainte) => envoyer_paquet(write_half, super::requetes::build_complain(&plainte)),
        WorldCommand::ReportPvpAfk(guid) => envoyer_paquet(write_half, super::requetes::build_report_pvp_afk(guid)),
        WorldCommand::ChatIgnored(guid) => envoyer_paquet(write_half, super::requetes::build_chat_ignored(guid)),
        WorldCommand::CanalNomme { opcode, canal } => envoyer_paquet(write_half, super::requetes::build_canal_nomme(opcode, &canal)),
        WorldCommand::LfgGetStatus => envoyer_paquet(write_half, super::requetes::build_lfg_get_status()),
        WorldCommand::CalendarGuildFilter { niveau_min, niveau_max, rang_min } => envoyer_paquet(write_half, super::requetes::build_calendar_guild_filter(niveau_min, niveau_max, rang_min)),
        WorldCommand::CalendarArenaTeam(equipe) => envoyer_paquet(write_half, super::requetes::build_calendar_arena_team(equipe)),
        WorldCommand::CalendarComplain { evenement, guid } => envoyer_paquet(write_half, super::requetes::build_calendar_complain(evenement, guid)),
        WorldCommand::SetSavedInstanceExtend { carte, difficulte, prolonger } => envoyer_paquet(write_half, super::requetes::build_set_saved_instance_extend(carte, difficulte, prolonger)),
        WorldCommand::GuildBankMoneyWithdrawn => envoyer_paquet(write_half, super::requetes::build_guild_bank_money_withdrawn_query()),
        WorldCommand::GuildCreate(nom) => envoyer_paquet(write_half, super::requetes::build_guild_create(&nom)),
        WorldCommand::PetitionShowList(pnj) => envoyer_paquet(write_half, super::requetes::build_petition_showlist(pnj)),
        WorldCommand::Bug { suggestion, texte, categorie } => envoyer_paquet(write_half, super::requetes::build_bug(suggestion, &texte, &categorie)),
        WorldCommand::GmReportLag { genre, carte, position } => envoyer_paquet(write_half, super::requetes::build_gm_report_lag(genre, carte, position)),
        WorldCommand::QuestgiverCancel => envoyer_paquet(write_half, super::requetes::build_questgiver_cancel()),
        WorldCommand::QuestLogSwapQuest { premier, second } => envoyer_paquet(write_half, super::requetes::build_questlog_swap_quest(premier, second)),
        WorldCommand::TaxiQueryAvailableNodes(pnj) => envoyer_paquet(write_half, super::requetes::build_taxi_query_available_nodes(pnj)),
        WorldCommand::SetTaxiBenchmarkMode(actif) => envoyer_paquet(write_half, super::requetes::build_set_taxi_benchmark_mode(actif)),
        WorldCommand::LogoutCancel => envoyer_paquet(write_half, super::requetes::build_sans_corps(opcodes::CMSG_LOGOUT_CANCEL)),
        WorldCommand::HearthAndResurrect => envoyer_paquet(write_half, super::requetes::build_sans_corps(opcodes::CMSG_HEARTH_AND_RESURRECT)),
        WorldCommand::CorpseMapPositionQuery => envoyer_paquet(write_half, super::requetes::build_corpse_map_position_query()),
        WorldCommand::UnlearnSkill(competence) => envoyer_paquet(write_half, super::requetes::build_unlearn_skill(competence)),
        WorldCommand::LearnPreviewTalents(talents) => envoyer_paquet(write_half, super::requetes::build_learn_preview_talents(&talents)),
        WorldCommand::SetPrimaryTalentTree(_) => Ok(()),
        WorldCommand::WorldTeleport { carte, position, orientation } => envoyer_paquet(write_half, super::requetes::build_world_teleport(carte, position, orientation)),
        // TSK-1001 : GUID 0 = le joueur ; une pose vide = la derniere envoyee.
        WorldCommand::SetActiveMover(guid) => envoyer_paquet(write_half, super::secondaires::build_set_active_mover(if guid == 0 { ecrivain.player_guid } else { guid })),
        WorldCommand::MoveNotActiveMover { guid, info } => {
            let info = if info.x == 0.0 && info.y == 0.0 && info.z == 0.0 { ecrivain.derniere_info } else { info };
            envoyer_paquet(write_half, super::secondaires::build_move_not_active_mover(guid, info))
        }
        WorldCommand::MoveTimeSkipped { guid, millisecondes } => envoyer_paquet(write_half, super::secondaires::build_move_time_skipped(if guid == 0 { ecrivain.player_guid } else { guid }, millisecondes)),
        WorldCommand::CancelChannelling(sort) => envoyer_paquet(write_half, super::secondaires::build_cancel_channelling(sort)),
        WorldCommand::PetCancelAura { familier, sort } => envoyer_paquet(write_half, super::secondaires::build_pet_cancel_aura(familier, sort)),
        WorldCommand::FarSight(active) => envoyer_paquet(write_half, super::secondaires::build_far_sight(active)),
        WorldCommand::SelfRes => envoyer_paquet(write_half, super::secondaires::build_sans_corps(opcodes::CMSG_SELF_RES)),
        WorldCommand::AutoBankItem { sac, case } => envoyer_paquet(write_half, super::secondaires::build_autobank_item(sac, case)),
        WorldCommand::CancelTempEnchantment(emplacement) => envoyer_paquet(write_half, super::secondaires::build_cancel_temp_enchantment(emplacement)),
        WorldCommand::RemoveGlyph(emplacement) => envoyer_paquet(write_half, super::secondaires::build_remove_glyph(emplacement)),
        WorldCommand::DismissCritter(guid) => envoyer_paquet(write_half, super::secondaires::build_dismiss_critter(guid)),
        WorldCommand::StableRevivePet => envoyer_paquet(write_half, super::secondaires::build_sans_corps(opcodes::CMSG_STABLE_REVIVE_PET)),
        WorldCommand::CancelGrowthAura => envoyer_paquet(write_half, super::secondaires::build_sans_corps(opcodes::CMSG_CANCEL_GROWTH_AURA)),
        WorldCommand::NpcTextQuery { text_id, npc_guid } => {
            let packet = super::gossip::build_npc_text_query(text_id, npc_guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::QuestQuery { quest_id } => {
            let packet = super::gossip::build_quest_query(quest_id);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::QuestLogRemoveQuest { slot } => {
            let packet = super::gossip::build_questlog_remove_quest(slot);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::QueryQuestsCompleted => {
            let packet = super::gossip::build_query_quests_completed();
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::GossipHello(npc_guid) => {
            let packet = build_gossip_hello(npc_guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::QuestgiverHello(npc_guid) => {
            let packet = build_questgiver_hello(npc_guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::GossipSelectOption { npc_guid, menu_id, option_id } => {
            let packet = build_gossip_select_option(npc_guid, menu_id, option_id, None);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::BinderActivate(npc_guid) => {
            let payload = npc_guid.to_le_bytes();
            write_half.send(opcodes::CMSG_BINDER_ACTIVATE, &payload)
        }
        WorldCommand::QuestgiverQueryQuest { npc_guid, quest_id } => {
            let packet = build_questgiver_query_quest(npc_guid, quest_id);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::QuestgiverStatusQuery(npc_guid) => {
            let packet = build_questgiver_status_query(npc_guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::QuestgiverAcceptQuest { npc_guid, quest_id } => {
            let packet = build_questgiver_accept_quest(npc_guid, quest_id);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::QuestgiverCompleteQuest { npc_guid, quest_id } => {
            let packet = build_questgiver_complete_quest(npc_guid, quest_id);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::QuestgiverRequestReward { npc_guid, quest_id } => {
            let packet = build_questgiver_request_reward(npc_guid, quest_id);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::QuestgiverChooseReward { npc_guid, quest_id, reward_index } => {
            let packet = build_questgiver_choose_reward(npc_guid, quest_id, reward_index);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::QueryPlayerName(guid) => {
            let packet = build_name_query(guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::QueryCreatureName { entry, guid } => {
            let packet = build_creature_query(entry, guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::QueryPetName { numero, guid } => {
            let packet = super::familier::build_pet_name_query(numero, guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::PetRename { pet_guid, nom } => {
            let packet = super::familier::build_pet_rename(pet_guid, &nom);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::PetAbandon => write_half.send(opcodes::CMSG_PET_ABANDON, &[]),
        WorldCommand::QueryTime => write_half.send(opcodes::CMSG_QUERY_TIME, &[]),
        WorldCommand::RealmSplit(decision) => {
            let packet = super::systeme::build_realm_split(decision);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::TutorialFlag(indice) => {
            let packet = super::systeme::build_tutorial_flag(indice);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::TutorialClear => write_half.send(opcodes::CMSG_TUTORIAL_CLEAR, &[]),
        WorldCommand::TutorialReset => write_half.send(opcodes::CMSG_TUTORIAL_RESET, &[]),
        WorldCommand::GmResponseResolve => write_half.send(opcodes::CMSG_GMRESPONSE_RESOLVE, &[]),
        WorldCommand::ItemRefundInfo(guid) => {
            let packet = super::inventaire::build_item_refund_info(guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::ItemRefund(guid) => {
            let packet = super::inventaire::build_item_refund(guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::QueryItemName { entree, guid } => {
            let packet = super::inventaire::build_item_name_query(entree, guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::ItemTextQuery(guid) => {
            let packet = super::inventaire::build_item_text_query(guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::GuildBankUpdateTab { banque, onglet, nom, icone } => {
            let packet = super::inventaire::build_guild_bank_update_tab(banque, onglet, &nom, &icone);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::AuctionListPendingSales => write_half.send(opcodes::CMSG_AUCTION_LIST_PENDING_SALES, &[]),
        WorldCommand::EtatDeMouvementAck { ack, guid, compteur, actif } => {
            let packet = super::joueur::build_accuse_d_etat(ack, guid, compteur, ecrivain.derniere_info, actif);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::HauteurDeCollisionAck { guid, compteur, hauteur } => {
            let packet = super::joueur::build_accuse_de_hauteur(guid, compteur, ecrivain.derniere_info, hauteur);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::CorpseQuery => write_half.send(opcodes::MSG_CORPSE_QUERY, &[]),
        WorldCommand::MountSpecialAnim => write_half.send(opcodes::CMSG_MOUNTSPECIAL_ANIM, &[]),
        WorldCommand::GetMirrorImageData(guid) => {
            let packet = super::joueur::build_get_mirror_image_data(guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::AcceptLevelGrant(guid) => {
            let packet = super::joueur::build_level_grant(opcodes::CMSG_ACCEPT_LEVEL_GRANT, guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::GrantLevel(guid) => {
            let packet = super::joueur::build_level_grant(opcodes::CMSG_GRANT_LEVEL, guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::SetLfgComment(texte) => {
            let packet = super::lfg::build_cmsg_lfg_set_comment(&texte);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::PetSetAction { pet_guid, cases } => {
            let packet = super::familier::build_pet_set_action(pet_guid, &cases);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::PetStopAttack(pet_guid) => {
            let packet = super::familier::build_pet_stop_attack(pet_guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::RequestPetInfo => write_half.send(opcodes::CMSG_REQUEST_PET_INFO, &[]),
        WorldCommand::PetCastSpell { pet_guid, sort, cible } => {
            let packet = super::familier::build_pet_cast_spell(pet_guid, sort, cible);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::PetUnlearn { pet_guid, talents } => {
            let packet = super::familier::build_pet_unlearn(if talents { opcodes::CMSG_PET_UNLEARN_TALENTS } else { opcodes::CMSG_PET_UNLEARN }, pet_guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::TotemDestroyed(emplacement) => {
            let packet = super::joueur::build_totem_destroyed(emplacement);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::UnlearnSpell(sort) => {
            let packet = super::joueur::build_unlearn_spell(sort);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::OptOutOfLoot(refuse) => {
            let packet = super::joueur::build_opt_out_of_loot(refuse);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::QueryGameObject { entry, guid } => {
            let packet = build_gameobject_query(entry, guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::QueryItem { entry, guid } => {
            let packet = build_item_query(entry, guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::ReadItem { bag, slot } => {
            let packet = super::livre::build_read_item(bag, slot);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::QueryPageText { page_id, guid } => {
            let packet = super::livre::build_page_text_query(page_id, guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::SetFactionAtWar { rep_list_id, at_war } => {
            let packet = super::factions::build_set_faction_at_war(rep_list_id, at_war);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::SetFactionInactive { rep_list_id, inactive } => {
            let packet = super::factions::build_set_faction_inactive(rep_list_id, inactive);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::SetWatchedFaction(rep_list_id) => {
            let packet = super::factions::build_set_watched_faction(rep_list_id);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::SetSelection(target_guid) => {
            let packet = build_set_selection(target_guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::AttackSwing(target_guid) => {
            let packet = build_attack_swing(target_guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::AttackStop => {
            let packet = build_attack_stop();
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::RepopRequest => {
            let packet = crate::world::death::build_repop_request();
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::SpiritHealerActivate(npc_guid) => {
            let packet = crate::world::death::build_spirit_healer_activate(npc_guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::ResurrectResponse { guid, accepter } => {
            let packet = super::progression::build_resurrect_response(guid, accepter);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::ReclaimCorpse => {
            let packet = super::progression::build_reclaim_corpse(ecrivain.player_guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::GameObjectUse(guid) => {
            let packet = super::loot::build_gameobject_use(guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::Loot(corpse_guid) => {
            let packet = build_loot_query(corpse_guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::AutoStoreLootItem(slot) => {
            let packet = build_autostore_loot_item(slot);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::LootMoney => {
            let packet = build_loot_money();
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::LootRelease(corpse_guid) => {
            let packet = build_loot_release(corpse_guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::CastSpell { spell_id, target_guid } => {
            tracing::info!("ENVOI CMSG_CAST_SPELL sort={spell_id} cible=0x{target_guid:016X}");
            let packet = super::spell::build_cast_spell(0, spell_id, target_guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::CastSpellItem { spell_id, item_guid } => {
            tracing::info!("ENVOI CMSG_CAST_SPELL sort={spell_id} objet=0x{item_guid:016X}");
            let packet = super::spell::build_cast_spell_item(0, spell_id, item_guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::CastSpellLocation { spell_id, x, y, z } => {
            let packet = super::spell::build_cast_spell_location(0, spell_id, x, y, z);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::TrainerList(trainer_guid) => {
            let packet = super::spell::build_trainer_list(trainer_guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::TrainerBuySpell { trainer_guid, spell_id } => {
            let packet = super::spell::build_trainer_buy_spell(trainer_guid, spell_id);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::ListInventory(vendor_guid) => {
            let packet = super::vendor::build_list_inventory(vendor_guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::BuyVendorItem { vendor_guid, item_entry, slot, count } => {
            let packet = super::vendor::build_buy_item_in_slot(vendor_guid, item_entry, slot, count);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::SellItem { vendor_guid, item_guid, count } => {
            let packet = super::vendor::build_sell_item(vendor_guid, item_guid, count);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::BuybackItem { vendor_guid, slot } => {
            let packet = super::vendor::build_buyback_item(vendor_guid, slot);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::GetMailList(mailbox_guid) => {
            let packet = super::mail::build_get_mail_list(mailbox_guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::SendMail { mailbox_guid, recipient, subject, body, money, cod, item_guids } => {
            let packet = super::mail::build_send_mail(mailbox_guid, &recipient, &subject, &body, money, cod, &item_guids);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::MailTakeMoney { mailbox_guid, mail_id } => {
            let packet = super::mail::build_mail_take_money(mailbox_guid, mail_id);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::MailTakeItem { mailbox_guid, mail_id, item_guid_low } => {
            let packet = super::mail::build_mail_take_item(mailbox_guid, mail_id, item_guid_low);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::MailMarkAsRead { mailbox_guid, mail_id } => {
            let packet = super::mail::build_mail_mark_as_read(mailbox_guid, mail_id);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::MailReturn { mailbox_guid, mail_id } => {
            let packet = super::mail::build_mail_return_to_sender(mailbox_guid, mail_id);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::MailDelete { mailbox_guid, mail_id, mail_template_id } => {
            let packet = super::mail::build_mail_delete(mailbox_guid, mail_id, mail_template_id);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::BankerActivate(banker_guid) => {
            let packet = super::bank::build_banker_activate(banker_guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::BuyBankSlot(banker_guid) => {
            let packet = super::bank::build_buy_bank_slot(banker_guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::GuildBankerActivate(vault_guid) => {
            let packet = super::bank::build_guild_banker_activate(vault_guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::GuildBankQueryTab { vault_guid, tab_id, full_update } => {
            let packet = super::bank::build_guild_bank_query_tab(vault_guid, tab_id, full_update);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::GuildBankBuyTab { vault_guid, tab_id } => {
            let packet = super::bank::build_guild_bank_buy_tab(vault_guid, tab_id);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::GuildBankDepositMoney { vault_guid, amount } => {
            let packet = super::bank::build_guild_bank_deposit_money(vault_guid, amount);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::GuildBankSwapItems { vault_guid, transfert } => {
            let packet = super::bank::build_guild_bank_swap_items(vault_guid, &transfert);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::GuildBankWithdrawMoney { vault_guid, amount } => {
            let packet = super::bank::build_guild_bank_withdraw_money(vault_guid, amount);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::UseItem { bag, slot, item_guid, spell_id } => {
            let mut payload = Vec::with_capacity(25);
            payload.push(bag);
            payload.push(slot);
            payload.push(1); // cast_count
            payload.extend_from_slice(&spell_id.to_le_bytes());
            payload.extend_from_slice(&item_guid.to_le_bytes());
            payload.extend_from_slice(&0u32.to_le_bytes()); // glyph_index
            payload.push(0); // cast_flags
            payload.extend_from_slice(&0u32.to_le_bytes()); // target_flags
            write_half.send(opcodes::CMSG_USE_ITEM, &payload)
        }
        WorldCommand::AutoEquipItem { bag, slot } => {
            let payload = [bag, slot];
            write_half.send(opcodes::CMSG_AUTOEQUIP_ITEM, &payload)
        }
        WorldCommand::SwapItem { dst_bag, dst_slot, src_bag, src_slot } => {
            let payload = [dst_bag, dst_slot, src_bag, src_slot];
            let result = write_half.send(opcodes::CMSG_SWAP_ITEM, &payload);
            if quest3d_plateforme::env::var_os("QUEST3D_QUALIFICATION_TRACE").is_some() {
                eprintln!("[qualification-network] opcode={:#x} payload={:02x?} socket_write_ok={}", opcodes::CMSG_SWAP_ITEM, payload, result.is_ok());
            }
            result
        }
        WorldCommand::DestroyItem { bag, slot, count } => {
            let mut payload = Vec::with_capacity(6);
            payload.push(bag);
            payload.push(slot);
            payload.extend_from_slice(&count.to_le_bytes());
            write_half.send(opcodes::CMSG_DESTROYITEM, &payload)
        }
        WorldCommand::SplitItem { src_bag, src_slot, dst_bag, dst_slot, count } => {
            let mut payload = Vec::with_capacity(8);
            payload.push(src_bag);
            payload.push(src_slot);
            payload.push(dst_bag);
            payload.push(dst_slot);
            payload.extend_from_slice(&count.to_le_bytes());
            let result = write_half.send(opcodes::CMSG_SPLIT_ITEM, &payload);
            if quest3d_plateforme::env::var_os("QUEST3D_QUALIFICATION_TRACE").is_some() {
                eprintln!("[qualification-network] opcode={:#x} payload={:02x?} socket_write_ok={}", opcodes::CMSG_SPLIT_ITEM, payload, result.is_ok());
            }
            result
        }
        WorldCommand::LearnTalent { talent_id, requested_rank } => {
            let packet = super::spell::build_learn_talent(talent_id, requested_rank);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::PetLearnTalent { pet_guid, talent_id, requested_rank } => {
            tracing::info!("ENVOI CMSG_PET_LEARN_TALENT familier=0x{pet_guid:016X} talent={talent_id} rang={requested_rank}");
            let packet = super::spell::build_pet_learn_talent(pet_guid, talent_id, requested_rank);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::PetLearnTalents { pet_guid, talents } => {
            tracing::info!("ENVOI CMSG_LEARN_PREVIEW_TALENTS_PET familier=0x{pet_guid:016X} talents={}", talents.len());
            let packet = super::spell::build_pet_learn_talents(pet_guid, &talents);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::ConfirmTalentWipe(npc_guid) => {
            let packet = super::spell::build_talent_wipe_confirm(npc_guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::Ecurie(ordre) => {
            let packet = match ordre {
                OrdreEcurie::Lister(m) => super::stable::build_liste(m),
                OrdreEcurie::MettreEnEcurie(m) => super::stable::build_mettre_en_ecurie(m),
                OrdreEcurie::Rappeler(m, n) => super::stable::build_rappeler(m, n),
                OrdreEcurie::Echanger(m, n) => super::stable::build_echanger(m, n),
                OrdreEcurie::AcheterEmplacement(m) => super::stable::build_acheter_emplacement(m),
                OrdreEcurie::Abandonner(f) => super::stable::build_abandonner(f),
                OrdreEcurie::Renommer(f, nom) => super::stable::build_renommer(f, &nom),
            };
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::PetAutocast { pet_guid, spell, actif } => {
            let packet = super::familier::build_autocast(pet_guid, spell, actif);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::PetAction { pet_guid, action, target_guid } => {
            let packet = super::spell::build_pet_action(pet_guid, action, target_guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::SendChatMessage { chat_type, language, target, text } => {
            let packet = super::chat::build_message_chat(chat_type, language, target.as_deref(), &text);
            let result = write_half.send(packet.opcode, &packet.data);
            if text.starts_with('.') && quest3d_plateforme::env::var_os("QUEST3D_QUALIFICATION_TRACE").is_some() {
                eprintln!("[qualification-gm] type={chat_type} command={text} socket_write_ok={}",result.is_ok());
            }
            result
        }
        WorldCommand::LogoutRequest => {
            write_half.send(opcodes::CMSG_LOGOUT_REQUEST, &[])
        }
        WorldCommand::CinematicStarted => write_half.send(opcodes::CMSG_NEXT_CINEMATIC_CAMERA, &[]),
        WorldCommand::CinematicCompleted => write_half.send(opcodes::CMSG_COMPLETE_CINEMATIC, &[]),
        WorldCommand::MovieCompleted => write_half.send(opcodes::CMSG_COMPLETE_MOVIE, &[]),
        WorldCommand::TimeSyncResp { counter } => {
            let client_ms = ecrivain.debut_horloge.elapsed().as_millis() as u32;
            let packet = super::session_sync::build_time_sync_resp(counter, client_ms);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::Ping { counter } => {
            ecrivain.pings_en_attente.lock().unwrap().insert(counter, Instant::now());
            let packet = super::session_sync::build_ping(
                counter,
                ecrivain.derniere_latence_ms.load(std::sync::atomic::Ordering::Relaxed),
            );
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::WorldportAck => {
            tracing::info!("TSK-760: MSG_MOVE_WORLDPORT_ACK envoyé");
            write_half.send(opcodes::MSG_MOVE_WORLDPORT_ACK, &[])
        }
        WorldCommand::TeleportAck { guid, counter, move_time } => {
            let packet = super::movement::build_teleport_ack(guid, counter, move_time);
            tracing::info!(
                "TSK-428: MSG_MOVE_TELEPORT_ACK envoyé (guid=0x{guid:X}, counter={counter}, move_time={move_time})"
            );
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::LfgJoin { roles, dungeons, comment } => {
            let packet = super::lfg::build_cmsg_lfg_join(roles, &dungeons, &comment);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::LfgLeave { dungeon_id } => {
            let packet = super::lfg::build_cmsg_lfg_leave(dungeon_id);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::LfrRecherche { donjon, quitter } => {
            let packet = if quitter { super::lfg::build_cmsg_lfr_leave(donjon) } else { super::lfg::build_cmsg_lfr_join(donjon) };
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::LfgSetRoles { roles } => {
            let packet = super::lfg::build_cmsg_lfg_set_roles(roles);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::LfgProposalResult { proposal_id, accept } => {
            let packet = super::lfg::build_cmsg_lfg_proposal_response(proposal_id, accept);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::LfgBootVote { accord } => {
            let packet = super::lfg::build_cmsg_lfg_boot_vote(accord);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::LfgTeleport { out } => {
            let packet = super::lfg::build_cmsg_lfg_teleport(out);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::LfgLockInfoRequest { groupe } => {
            let packet = super::lfg::build_cmsg_lfd_lock_info_request(groupe);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::ActivateTaxi { npc_guid, source_node, dest_node } => {
            let packet = super::taxi::build_activate_taxi(npc_guid, source_node, dest_node);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::ActivateTaxiExpress { npc_guid, path_nodes } => {
            let packet = super::taxi::build_activate_taxi_express(npc_guid, &path_nodes);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::QueryTaxiStatus(npc_guid) => {
            let packet = super::taxi::build_taxinode_status_query(npc_guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::AuctionHello(guid) => {
            let packet = super::auction::build_auction_hello(guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::AuctionListItems {
            auctioneer_guid,
            list_from,
            name,
            min_level,
            max_level,
            slot_id,
            category,
            sub_category,
            quality,
            usable,
            get_all,
            sorts,
            // TSK-1352 : filtres 4.4, sans equivalent 3.3.5a (la categorie passe par `category`...).
            filtres: _,
        } => {
            let packet = super::auction::build_auction_list_items(
                auctioneer_guid,
                list_from,
                &name,
                min_level,
                max_level,
                slot_id,
                category,
                sub_category,
                quality,
                usable,
                get_all,
                &sorts,
            );
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::AuctionPlaceBid { auctioneer_guid, auction_id, price } => {
            let packet = super::auction::build_auction_place_bid(auctioneer_guid, auction_id, price);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::AuctionSellItem {
            auctioneer_guid,
            item_guid,
            count,
            bid,
            buyout,
            etime,
        } => {
            let packet = super::auction::build_auction_sell_item(
                auctioneer_guid,
                item_guid,
                count,
                bid,
                buyout,
                etime,
            );
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::AuctionRemoveItem { auctioneer_guid, auction_id } => {
            let packet = super::auction::build_auction_remove_item(auctioneer_guid, auction_id);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::AuctionListOwnerItems { auctioneer_guid, list_from } => {
            let packet = super::auction::build_auction_list_owner_items(auctioneer_guid, list_from);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::AuctionListBidderItems { auctioneer_guid, list_from, outbidded } => {
            let packet = super::auction::build_auction_list_bidder_items(auctioneer_guid, list_from, &outbidded);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::BattlemasterJoin { guid, bg_type_id, instance_id, join_as_group } => {
            let packet = super::pvp::build_battlemaster_join(guid, bg_type_id, instance_id, join_as_group);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::BattlefieldPort { arena_type, bg_type_id, action } => {
            let packet = super::pvp::build_battlefield_port(arena_type, bg_type_id, action);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::Pvp(ordre) => {
            let packet = super::pvp::construire_ordre_pvp(&ordre);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::Service(ordre) => {
            let packet = super::services::construire_ordre_service(&ordre);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::Vehicule(ordre) => {
            let packet = super::vehicule::construire_ordre_vehicule(&ordre, &ecrivain.derniere_info);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::MouvementDuMover { guid, opcode, mut info } => {
            info.time_ms = ecrivain.debut_horloge.elapsed().as_millis() as u32;
            ecrivain.derniere_info = info;
            let packet = super::movement::build_movement_packet(opcode, guid, info);
            tracing::debug!("TSK-943: MSG_MOVE 0x{opcode:03X} du vehicule 0x{guid:X}");
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::VolAck { guid, compteur, autorise } => {
            let packet = super::movement::build_accuse_de_vol(guid, compteur, ecrivain.derniere_info, autorise);
            tracing::info!("TSK-949: accuse de vol {} (compteur {compteur})", if autorise { "accorde" } else { "retire" });
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::SpellClick(guid) => {
            let mut packet = Packet::new(opcodes::CMSG_SPELLCLICK);
            packet.write_u64(guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::Descendre => write_half.send(opcodes::CMSG_CANCEL_MOUNT_AURA, &[]),
        WorldCommand::ChoisirTitre(index) => {
            let packet = super::hauts_faits::construire_choix_de_titre(index);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::InspecterHautsFaits(guid) => {
            let packet = super::hauts_faits::construire_inspection(guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::UseItemGlyphe { bag, slot, item_guid, spell_id, glyph_index } => {
            let mut payload = Vec::with_capacity(25);
            payload.push(bag);
            payload.push(slot);
            payload.push(1);
            payload.extend_from_slice(&spell_id.to_le_bytes());
            payload.extend_from_slice(&item_guid.to_le_bytes());
            payload.extend_from_slice(&glyph_index.to_le_bytes());
            payload.push(0);
            payload.extend_from_slice(&0u32.to_le_bytes());
            write_half.send(opcodes::CMSG_USE_ITEM, &payload)
        }
        WorldCommand::Quete(ordre) => {
            let packet = super::suivi_de_quete::construire_ordre_de_quete(&ordre);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::Canal(ordre) => {
            let packet = super::canaux::construire_ordre_canal(&ordre);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::EmoteTexte { emote_texte, emote, cible } => {
            let packet = super::canaux::construire_emote_textuelle(emote_texte, emote, cible);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::ZoneUpdate(zone) => {
            let mut packet = Packet::new(opcodes::CMSG_ZONEUPDATE);
            packet.write_u32(zone);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::SplineTerminee { mut info, compteur } => {
            info.time_ms = ecrivain.debut_horloge.elapsed().as_millis() as u32;
            ecrivain.derniere_info = info;
            let packet = super::movement::build_spline_done(ecrivain.player_guid, info, compteur);
            tracing::info!("TSK-944: CMSG_MOVE_SPLINE_DONE (compteur {compteur})");
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::QueryBattlefieldStatus => {
            let packet = super::pvp::build_battlefield_status_query();
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::AnnulerAura(sort) => {
            let mut packet = crate::packet::Packet::new(opcodes::CMSG_CANCEL_AURA);
            packet.write_u32(sort);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::AnnulerIncantation(sort) => {
            // Numero d'incantation a 0 comme WoWee : le serveur
            // annule l'incantation en cours de ce sort.
            tracing::info!("ENVOI CMSG_CANCEL_CAST sort={sort}");
            let mut packet = crate::packet::Packet::new(opcodes::CMSG_CANCEL_CAST);
            packet.write_u32(0);
            packet.write_u32(sort);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::CreerTicket { carte, x, y, z, texte } => {
            let packet = super::ticket::build_create(carte, x, y, z, &texte);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::EnqueteMj { enquete, reponses, commentaire } => {
            let packet = super::ticket::build_survey_submit(enquete, &reponses, &commentaire);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::MettreAJourTicket(texte) => {
            let packet = super::ticket::build_update(&texte);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::SupprimerTicket => {
            let packet = super::ticket::build_delete();
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::DemanderTicket => {
            let packet = super::ticket::build_get();
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::DemanderStatutMJ => {
            let packet = super::ticket::build_system_status();
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::DemanderContacts => {
            let packet = super::social::build_contact_list();
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::AjouterAmi { nom, note } => {
            let packet = super::social::build_add_friend(&nom, &note);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::NoteDeContact { guid, note } => {
            let packet = super::social::build_set_contact_notes(guid, &note);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::RetirerAmi(guid) => {
            let packet = super::social::build_del_friend(guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::BarresLaterales(masque) => {
            let mut packet = crate::packet::Packet::new(opcodes::CMSG_SET_ACTIONBAR_TOGGLES);
            packet.write_u8(masque);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::OrdreGroupe(ordre) => {
            let packet = super::groupe::construire(&ordre);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::ToucherDeclencheur(id) => {
            let packet = super::area_trigger::construire(id);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::OrdreCalendrier(ordre) => {
            let packet = super::calendrier::construire(&ordre);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::DemanderCalendrier(complet) => {
            let packet = if complet {
                super::calendrier::demander_calendrier()
            } else {
                super::calendrier::demander_en_attente()
            };
            write_half.send(packet.opcode, &packet.data)
        }
        // TSK-1346 : ordres de guilde propres a Cata, sans paquet 3.3.5a.
        WorldCommand::OrdreGuilde(super::guilde::OrdreGuilde::Actualites | super::guilde::OrdreGuilde::Recompenses | super::guilde::OrdreGuilde::Defis) => Ok(()),
        WorldCommand::OrdreGuilde(ordre) => {
            let packet = super::guilde::construire(&ordre);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::Whois(nom) => {
            let mut packet = Packet::new(opcodes::CMSG_WHOIS);
            packet.write_string(&nom);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::CancelAutoRepeat => write_half.send(opcodes::CMSG_CANCEL_AUTO_REPEAT_SPELL, &[]),
        WorldCommand::OrdreInstance(ordre) => {
            let packet = super::instances::construire(&ordre);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::AjouterIgnore(nom) => {
            let packet = super::social::build_add_ignore(&nom);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::RetirerIgnore(guid) => {
            let packet = super::social::build_del_ignore(guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::Qui { niveau_min, niveau_max, nom, guilde, texte } => {
            let packet = super::social::build_who(niveau_min, niveau_max, &nom, &guilde, &texte);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::InitiateTrade(target_guid) => {
            let packet = super::trade::build_initiate_trade(target_guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::BeginTrade => {
            let packet = super::trade::build_begin_trade();
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::BusyTrade => {
            let packet = super::trade::build_busy_trade();
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::IgnoreTrade => {
            let packet = super::trade::build_ignore_trade();
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::AcceptTrade => {
            let packet = super::trade::build_accept_trade();
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::UnacceptTrade => {
            let packet = super::trade::build_unaccept_trade();
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::CancelTrade => {
            let packet = super::trade::build_cancel_trade();
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::SetTradeItem { trade_slot, bag, slot } => {
            let packet = super::trade::build_set_trade_item(trade_slot, bag, slot);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::ClearTradeItem(trade_slot) => {
            let packet = super::trade::build_clear_trade_item(trade_slot);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::SetTradeGold(copper) => {
            let packet = super::trade::build_set_trade_gold(copper);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::Inspect(target_guid) => {
            let packet = super::inspect::build_inspect(target_guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::InspectHonorStats(target_guid) => {
            let packet = super::inspect::build_inspect_honor_stats(target_guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::InspectArenaTeams(target_guid) => {
            let packet = super::inspect::build_inspect_arena_teams(target_guid);
            write_half.send(packet.opcode, &packet.data)
        }
        WorldCommand::SetActionButton { button, action, action_type } => {
            let mut packet = crate::packet::Packet::new(opcodes::CMSG_SET_ACTION_BUTTON);
            packet.write_u8(button);
            let packet_data = (action & 0x00FF_FFFF) | ((action_type as u32) << 24);
            packet.write_u32(packet_data);
            write_half.send(packet.opcode, &packet.data)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_evenement_monde_tient_en_moins_de_128_octets() {
        assert!(
            std::mem::size_of::<WorldEvent>() < 128,
            "WorldEvent pese {} octets",
            std::mem::size_of::<WorldEvent>()
        );
    }

    // TSK-760 -- tests de régression au niveau du dispatch : un paquet construit
    // comme le sérialiseur AzerothCore, comparé aux événements émis. Ils n'utilisent
    // que des motifs `{ .. }` pour compiler aussi sur le code antérieur à la correction.
    fn paquet_ac(opcode: u16, octets: &[u8]) -> Packet {
        let mut p = crate::packet::Packet::new(opcode);
        for &o in octets {
            p.write_u8(o);
        }
        p
    }

    #[test]
    fn tsk760_destroy_object_ac_retire_le_guid_u64_fixe() {
        let guid: u64 = 0xF130_0000_0102_0304;
        let mut octets = guid.to_le_bytes().to_vec();
        octets.push(0);
        let events = dispatch_packet(paquet_ac(opcodes::SMSG_DESTROY_OBJECT, &octets));
        let retire = events.iter().any(|e| {
            matches!(e, WorldEvent::Object(u) if matches!(&**u, ObjectUpdate::OutOfRange(g) if g == &vec![guid]))
        });
        assert!(retire, "le guid u64 fixe doit etre retire, evenements : {}", events.len());
    }

    #[test]
    fn tsk760_destroy_object_sur_mort_ne_retire_pas_l_entite_aussitot() {
        let guid: u64 = 0xF130_0000_0102_0304;
        let mut octets = guid.to_le_bytes().to_vec();
        octets.push(1);
        let events = dispatch_packet(paquet_ac(opcodes::SMSG_DESTROY_OBJECT, &octets));
        assert!(
            matches!(events.as_slice(), [WorldEvent::ObjectDestroyed { guid: g, on_death: true }] if *g == guid),
            "onDeath : seul l'evenement de mort, le retrait est differe cote client"
        );
    }

    #[test]
    fn tsk760_weather_ac_de_neuf_octets_est_accepte() {
        let mut octets = 1u32.to_le_bytes().to_vec();
        octets.extend(0.5f32.to_le_bytes());
        octets.push(0);
        let events = dispatch_packet(paquet_ac(opcodes::SMSG_WEATHER, &octets));
        assert!(matches!(events.as_slice(), [WorldEvent::Weather { .. }]), "9 octets AC doivent produire la meteo");
    }

    #[test]
    fn tsk760_quest_invalid_ac_emet_le_motif() {
        let events = dispatch_packet(paquet_ac(opcodes::SMSG_QUESTGIVER_QUEST_INVALID, &13u32.to_le_bytes()));
        assert!(matches!(events.as_slice(), [WorldEvent::QuestInvalid { reason: 13 }]));
    }

    #[test]
    fn tsk811_un_paquet_de_modificateurs_donne_un_evenement_par_triplet() {
        let mut octets = Vec::new();
        for (bit, op, valeur) in [(17u8, 14u8, -10i32), (18, 14, -10)] {
            octets.push(bit);
            octets.push(op);
            octets.extend((valeur as u32).to_le_bytes());
        }
        let events = dispatch_packet(paquet_ac(opcodes::SMSG_SET_PCT_SPELL_MODIFIER, &octets));
        assert_eq!(events.len(), 2);
        match &events[0] {
            WorldEvent::SpellModifier(m) => {
                assert!(!m.flat);
                assert_eq!((m.bit, m.op, m.value), (17, 14, -10));
            }
            _ => panic!("événement inattendu"),
        }
        let flat = dispatch_packet(paquet_ac(opcodes::SMSG_SET_FLAT_SPELL_MODIFIER, &octets[..6]));
        assert!(matches!(flat.as_slice(), [WorldEvent::SpellModifier(m)] if m.flat));
        assert!(dispatch_packet(paquet_ac(opcodes::SMSG_SET_PCT_SPELL_MODIFIER, &octets[..5])).is_empty());
    }

    #[test]
    fn tsk746_un_degat_d_environnement_ac_devient_un_evenement_de_combat() {
        let mut octets = 0x12u64.to_le_bytes().to_vec();
        octets.push(1); // noyade
        octets.extend(40u32.to_le_bytes()); // montant
        octets.extend(0u32.to_le_bytes()); // résisté
        octets.extend(3u32.to_le_bytes()); // absorbé
        assert_eq!(octets.len(), 21);
        let events = dispatch_packet(paquet_ac(opcodes::SMSG_ENVIRONMENTAL_DAMAGE_LOG, &octets));
        match events.as_slice() {
            [WorldEvent::Combat(c)] => match c.as_ref() {
                crate::world::combat::CombatEvent::EnvironmentalDamage { victim_guid, kind, damage, absorbed, resisted } => {
                    assert_eq!(*victim_guid, 0x12);
                    assert_eq!(*kind, crate::world::combat::EnvironmentalDamageKind::Drowning);
                    assert_eq!((*damage, *resisted, *absorbed), (40, 0, 3));
                }
                autre => panic!("mauvaise variante : {autre:?}"),
            },
            _ => panic!("un seul événement de combat attendu, reçu {}", events.len()),
        }
        assert!(dispatch_packet(paquet_ac(opcodes::SMSG_ENVIRONMENTAL_DAMAGE_LOG, &octets[..20])).is_empty());
    }

    #[test]
    fn tsk760_login_settimespeed_ac_de_douze_octets() {
        // Date compactée : 14 h 25 (minute sur 6 bits, heure sur les 5 suivants).
        let date: u32 = (14 << 6) | 25;
        let mut octets = date.to_le_bytes().to_vec();
        octets.extend(0.016_666_67f32.to_le_bytes());
        octets.extend(0u32.to_le_bytes());
        assert_eq!(octets.len(), 12);
        let events = dispatch_packet(paquet_ac(opcodes::SMSG_LOGIN_SETTIMESPEED, &octets));
        match events.as_slice() {
            [WorldEvent::GameTime { game_time, speed }] => {
                assert_eq!(*game_time, date);
                assert!((*speed - 0.016_666_67).abs() < 1e-9);
            }
            _ => panic!("un seul GameTime attendu, recu {} evenement(s)", events.len()),
        }
        // Tronqué sous 8 octets : aucun état.
        assert!(dispatch_packet(paquet_ac(opcodes::SMSG_LOGIN_SETTIMESPEED, &octets[..7])).is_empty());
    }

    #[test]
    fn tsk762_une_vitesse_de_course_ac_devient_un_evenement() {
        let mut octets = vec![0b0000_0011, 0x34, 0x12];
        octets.extend(9u32.to_le_bytes());
        octets.push(0);
        octets.extend(14.0f32.to_le_bytes());
        let events = dispatch_packet(paquet_ac(opcodes::SMSG_FORCE_RUN_SPEED_CHANGE, &octets));
        assert!(matches!(
            events.as_slice(),
            [WorldEvent::ForcedSpeedChange(c)] if c.guid == 0x1234 && c.compteur == 9 && c.vitesse == 14.0
        ));
        assert!(dispatch_packet(paquet_ac(opcodes::SMSG_FORCE_RUN_SPEED_CHANGE, &octets[..6])).is_empty());
    }

    #[test]
    fn tsk762_la_vitesse_spline_d_un_pnj_devient_un_evenement() {
        let mut octets = vec![0b0000_0011, 0x34, 0x12];
        octets.extend(4.5f32.to_le_bytes());
        let events = dispatch_packet(paquet_ac(opcodes::SMSG_SPLINE_SET_RUN_SPEED, &octets));
        assert!(matches!(
            events.as_slice(),
            [WorldEvent::UnitSpeedChanged { guid: 0x1234, vitesse, .. }] if *vitesse == 4.5
        ));
        assert!(dispatch_packet(paquet_ac(opcodes::SMSG_SPLINE_SET_RUN_SPEED, &octets[..4])).is_empty());
    }

    #[test]
    fn tsk762_le_controle_retire_par_ac_devient_un_evenement() {
        let events = dispatch_packet(paquet_ac(opcodes::SMSG_CLIENT_CONTROL_UPDATE, &[0b0000_0011, 0x34, 0x12, 0]));
        assert!(matches!(
            events.as_slice(),
            [WorldEvent::ClientControlUpdate { guid: 0x1234, allow_move: false }]
        ));
        assert!(dispatch_packet(paquet_ac(opcodes::SMSG_CLIENT_CONTROL_UPDATE, &[0b0000_0011, 0x34, 0x12])).is_empty());
    }

    #[test]
    fn tsk762_un_root_ac_devient_un_evenement() {
        let mut o = vec![0b0000_0011, 0x34, 0x12];
        o.extend(6u32.to_le_bytes());
        let events = dispatch_packet(paquet_ac(opcodes::SMSG_FORCE_MOVE_ROOT, &o));
        assert!(matches!(events.as_slice(), [WorldEvent::ForcedRoot { guid: 0x1234, counter: 6, rooted: true }]));
        let events = dispatch_packet(paquet_ac(opcodes::SMSG_FORCE_MOVE_UNROOT, &o));
        assert!(matches!(events.as_slice(), [WorldEvent::ForcedRoot { rooted: false, .. }]));
        assert!(dispatch_packet(paquet_ac(opcodes::SMSG_FORCE_MOVE_ROOT, &o[..5])).is_empty());
    }

    #[test]
    fn tsk996_un_paquet_multiple_se_dispatche_morceau_par_morceau() {
        let notif = super::super::systeme::build_notification("Ici");
        let motd = super::super::systeme::build_motd(&["Bonjour"]);
        let mut p = Packet::new(opcodes::SMSG_MULTIPLE_PACKETS);
        for sous in [notif, motd] {
            p.write_u16(sous.data.len() as u16 + 2);
            p.write_u16(sous.opcode);
            p.write_bytes(&sous.data);
        }
        let events = dispatch_packet(Packet::with_data(p.opcode, p.data));
        assert_eq!(events.len(), 2);
        assert!(matches!(events[0], WorldEvent::Systeme(super::super::systeme::EvenementSysteme::Notification(ref t)) if t == "Ici"));
        assert!(matches!(events[1], WorldEvent::Systeme(super::super::systeme::EvenementSysteme::Motd(_))));
    }

    #[test]
    fn tsk762_un_etat_spline_ac_devient_un_evenement() {
        let events = dispatch_packet(paquet_ac(opcodes::SMSG_SPLINE_MOVE_ROOT, &[0b0000_0011, 0x34, 0x12]));
        assert!(matches!(
            events.as_slice(),
            [WorldEvent::UnitMoveState { guid: 0x1234, etat: super::super::spline_state::EtatDeSpline::Racine, actif: true }]
        ));
        assert!(dispatch_packet(paquet_ac(opcodes::SMSG_SPLINE_MOVE_ROOT, &[0b0000_0011, 0x34])).is_empty());
    }

    #[test]
    fn tsk760_paquets_tronques_ne_produisent_aucun_etat() {
        for opcode in [
            opcodes::SMSG_DESTROY_OBJECT,
            opcodes::SMSG_WEATHER,
            opcodes::SMSG_QUESTGIVER_QUEST_COMPLETE,
            opcodes::SMSG_QUESTGIVER_QUEST_INVALID,
            opcodes::SMSG_SEND_MAIL_RESULT,
        ] {
            assert!(dispatch_packet(paquet_ac(opcode, &[1, 2, 3])).is_empty(), "opcode 0x{opcode:03X}");
        }
    }

    #[test]
    fn cmsg_set_action_button_packet_format() {
        let button = 4u8; // slot 5
        let action = 1126u32; // Mark of the Wild
        let action_type = 0u8; // Spell

        let mut packet = crate::packet::Packet::new(opcodes::CMSG_SET_ACTION_BUTTON);
        packet.write_u8(button);
        let packet_data = (action & 0x00FF_FFFF) | ((action_type as u32) << 24);
        packet.write_u32(packet_data);

        assert_eq!(packet.opcode, 0x128);
        assert_eq!(packet.data.len(), 5);
        assert_eq!(packet.data[0], 4);
        assert_eq!(u32::from_le_bytes(packet.data[1..5].try_into().unwrap()), 1126);
    }

    /// TSK-811 C08 : `SMSG_POWER_UPDATE` (GUID compact 0x61, mana, 3447) devient une mise à jour de
    /// valeurs ; la rage se lit ÷ 10.
    #[test]
    fn tsk811_le_changement_de_ressource_devient_une_mise_a_jour_de_valeurs() {
        let evenements = dispatch_packet(paquet_ac(opcodes::SMSG_POWER_UPDATE, &[0x01, 0x61, 0, 0x77, 0x0D, 0, 0]));
        let [WorldEvent::Object(u)] = &evenements[..] else { panic!("un seul événement attendu") };
        let ObjectUpdate::Values { guid, fields } = &**u else { panic!("mise à jour de valeurs attendue") };
        assert_eq!(*guid, 0x61);
        assert_eq!(fields.powers[0], Some(3447));
        let rage = dispatch_packet(paquet_ac(opcodes::SMSG_POWER_UPDATE, &[0x01, 0x61, 1, 0xF4, 0x01, 0, 0]));
        let [WorldEvent::Object(u)] = &rage[..] else { panic!() };
        let ObjectUpdate::Values { fields, .. } = &**u else { panic!() };
        assert_eq!(fields.powers[1], Some(50), "500 sur le fil = 50 de rage");
        assert!(dispatch_packet(paquet_ac(opcodes::SMSG_POWER_UPDATE, &[0x01, 0x61, 9, 1, 0, 0, 0])).is_empty());
    }

    /// TSK-828 : la teleportation d'un AUTRE joueur (0x0C5, charge de mouvement diffuse, sans compteur)
    /// ne doit plus produire de `ForcedTeleport` (elle deplacait l'avatar local vers un point faux) ;
    /// seul l'accuse 0x0C7 destine au joueur le fait.
    #[test]
    fn la_teleportation_diffusee_d_un_autre_joueur_ne_force_pas_notre_position() {
        let mut charge = vec![0x01, 0x61];
        charge.extend_from_slice(&0u32.to_le_bytes()); // drapeaux
        charge.extend_from_slice(&0u16.to_le_bytes()); // drapeaux 2
        charge.extend_from_slice(&1234u32.to_le_bytes()); // temps
        for v in [-8913.0f32, 552.5, 94.0, 4.71] {
            charge.extend_from_slice(&v.to_le_bytes());
        }
        let evenements = dispatch_packet(paquet_ac(opcodes::MSG_MOVE_TELEPORT, &charge));
        assert!(!evenements.iter().any(|e| matches!(e, WorldEvent::ForcedTeleport { .. })));
    }
}

#[cfg(test)]
mod tests_tsk920_inconnus {
    use super::*;

    /// TSK-920 : SMSG_LEARNED_DANCE_MOVES (AzerothCore, entree en jeu) n'est plus compte comme inconnu.
    #[test]
    fn les_danses_apprises_ne_sont_pas_un_opcode_inconnu() {
        let p = Packet::with_data(opcodes::SMSG_LEARNED_DANCE_MOVES, vec![0; 8]);
        assert!(dispatch_packet(p).is_empty());
        let vus = OPCODES_INCONNUS.get_or_init(Default::default).lock().unwrap();
        assert!(!vus.contains(&opcodes::SMSG_LEARNED_DANCE_MOVES));
    }
}

