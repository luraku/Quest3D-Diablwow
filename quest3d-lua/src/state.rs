//! État partagé du jeu (0% Bevy) accessible par les bindings Lua et la simulation

use std::collections::HashMap;
use std::sync::Arc;

/// Informations de sort en cours d'incantation ou de canalisation pour une unité
/// Un objet de la fenetre de butin (TSK-681), tel que l'API le montre.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ObjetDeButin {
    /// Emplacement serveur (`CMSG_AUTOSTORE_LOOT_ITEM`).
    pub slot: u8,
    pub id: u32,
    pub nom: String,
    pub icone: String,
    pub quantite: u32,
    pub qualite: u32,
}

/// TSK-1151 : `PlaySoundFile` / `StopSound` : un fichier son a jouer ou une voix a arreter.
/// `disque` : chemin sur disque pour un fichier d'addon (`Interface\AddOns\...`), sinon le MPQ.
#[derive(Debug, Clone, PartialEq)]
pub enum IntentionSon {
    Jouer { poignee: u32, chemin: String, disque: Option<std::path::PathBuf>, canal: String },
    Arreter { poignee: u32, fondu_ms: Option<u32> },
}

/// Ce que le cadre de lecture (`ItemTextFrame`, TSK-688) demande a l'hote.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum IntentionLivre {
    /// `ItemTextPrevPage` / `ItemTextNextPage` : la page affichee a change,
    /// le cadre se redessine sur `ITEM_TEXT_READY`.
    PageTournee,
    /// `CloseItemText` sur un livre ouvert : l'hote annonce `ITEM_TEXT_CLOSED`.
    Fermer,
}

/// Une lecture que le joueur vient de demander (clic droit sur un livre) : l'hote
/// repart de zero et attend les pages du serveur.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OuvertureLivre {
    pub titre: String,
    /// Identifiant de support (`PageTextMaterial.dbc`), 0 si inconnu.
    pub matiere: u32,
}

/// Un membre du roster de guilde (TSK-659), tel que le serveur l'a donne.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MembreGuildeLua {
    pub guid: u64,
    pub nom: String,
    /// Indice de rang du serveur, de 0 (maitre).
    pub rang: i32,
    pub niveau: u32,
    /// Libelle de classe et jeton (`WARRIOR`).
    pub classe: String,
    pub jeton_classe: String,
    pub zone: String,
    pub note: String,
    pub note_officier: String,
    pub en_ligne: bool,
    /// Bit 1 absent, bit 2 occupe.
    pub statut: u8,
    pub jours_hors_ligne: f32,
}

/// Rang de guilde : nom (de `SMSG_GUILD_QUERY_RESPONSE`) et droits (`GR_RIGHT_*`, du roster).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RangGuildeLua {
    pub nom: String,
    pub droits: u32,
}

/// Haut fait du catalogue (`Achievement.dbc`, TSK-657).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HautFaitCatalogue {
    pub id: u32,
    pub nom: String,
    pub description: String,
    pub categorie: u32,
    pub points: u32,
    pub drapeaux: u32,
    /// Haut fait precedent de la meme chaine (0 : aucun).
    pub precedent: u32,
    /// Ordre d'affichage dans la categorie.
    pub ordre: u32,
    /// -1 les deux factions, 0 Horde, 1 Alliance.
    pub faction: i32,
    /// Chemin de l'icone (`SpellIcon.dbc`), vide si inconnue.
    pub icone: String,
    pub recompense: String,
}

/// Categorie du catalogue (`Achievement_Category.dbc`).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CategorieHautFait {
    pub id: u32,
    /// -1 pour une racine.
    pub parent: i32,
    pub nom: String,
    pub drapeaux: u32,
    pub ordre: u32,
}

/// Critere d'un haut fait (`Achievement_Criteria.dbc`).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CritereHautFait {
    pub id: u32,
    pub haut_fait: u32,
    pub genre: u32,
    pub asset: u32,
    /// Compteur a atteindre.
    pub requis: u32,
    pub nom: String,
    pub drapeaux: u32,
    pub ordre: u32,
}

/// Hauts faits du joueur, tels que le serveur les a donnes. Vide tant qu'il n'a rien envoye.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
pub struct HautsFaitsLua {
    pub catalogue: Vec<HautFaitCatalogue>,
    pub categories: Vec<CategorieHautFait>,
    pub criteres_catalogue: Vec<CritereHautFait>,
    /// Hauts faits suivis a l'ecran (dix au plus), choix local du joueur.
    pub suivis: Vec<u32>,
    /// (identifiant, annee, mois, jour) de chaque haut fait acquis.
    pub acquis: Vec<(u32, u32, u32, u32)>,
    /// Compteur de chaque critere en cours (identifiant du critere, valeur).
    pub criteres: Vec<(u32, u64)>,
    pub recu: bool,
    /// TSK-953 : hauts faits du joueur compare (`SetAchievementComparisonUnit`) : GUID, acquis, criteres.
    pub comparaison: Option<(u64, Vec<(u32, u32, u32, u32)>, Vec<(u32, u64)>)>,
    pub inspection_demandee: Option<u64>,
}

/// Evenement du calendrier tel que le serveur l'a donne (TSK-668).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct EvenementCalendrierLua {
    pub id: u64,
    pub titre: String,
    pub annee: u32,
    pub mois: u32,
    pub jour: u32,
    pub heure: u32,
    pub minute: u32,
    /// 0 raid, 1 donjon, 2 JcJ, 3 reunion, 4 autre.
    pub genre: u32,
    pub de_guilde: bool,
    /// Statut de mon invitation (0 invite, 1 accepte, ...), `None` pour mon propre evenement.
    pub statut: Option<u8>,
    pub invite_par: String,
    /// Mon invitation a cet evenement (0 pour un evenement que j'ai cree).
    pub invitation: u64,
    pub createur_guid: u64,
    /// 0 joueur, 1 evenement de guilde, 2 annonce de guilde.
    pub calendrier: u8,
    pub rang: u8,
}

/// Un invite d'un evenement ouvert ou en cours de creation (TSK-668).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct InviteCalendrierLua {
    pub guid: u64,
    pub nom: String,
    pub niveau: u32,
    pub classe: String,
    pub jeton_classe: String,
    /// `CalendarInviteStatus` du serveur : 0 invite, 1 accepte, 2 refuse, 3 confirme, 4 sorti, 5 reserve, 8 provisoire.
    pub statut: u8,
    /// 0 joueur, 1 moderateur, 2 proprietaire.
    pub rang: u8,
    pub invitation: u64,
    pub texte: String,
    pub de_guilde: bool,
    /// Heure de reponse (annee, mois, jour, heure, minute), absente tant qu'il n'a pas repondu.
    pub reponse: Option<(u32, u32, u32, u32, u32)>,
}

/// L'evenement que le calendrier a ouvert ou qu'il est en train de creer (TSK-668).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct EvenementOuvertLua {
    pub id: u64,
    pub brouillon: bool,
    pub titre: String,
    pub description: String,
    /// 0 raid, 1 donjon, 2 JcJ, 3 reunion, 4 autre.
    pub genre: u8,
    pub repetition: u8,
    pub max_invites: u32,
    pub donjon: i32,
    /// `CALENDAR_FLAG_*` du serveur ; le bit 0x2000 est local (approbation automatique) et ne part pas.
    pub drapeaux: u32,
    pub annee: u32,
    pub mois: u32,
    pub jour: u32,
    pub heure: u32,
    pub minute: u32,
    pub createur: String,
    pub createur_guid: u64,
    pub guilde: u32,
    /// 0 joueur, 1 evenement de guilde, 2 annonce de guilde.
    pub calendrier: u8,
    pub invitations: Vec<InviteCalendrierLua>,
    /// Identifiant de ma propre invitation (0 pour mon evenement ou un brouillon).
    pub ma_invitation: u64,
    pub selection: usize,
    pub tri: (String, bool),
    /// (decalage de mois, jour, indice) dans la grille quand l'evenement vient d'y etre ouvert.
    pub position: Option<(i32, u32, usize)>,
    pub modifie: bool,
}

/// Contenu d'un evenement a envoyer au serveur (creation ou modification).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ContenuCalendrierLua {
    pub titre: String,
    pub description: String,
    pub genre: u8,
    pub repetition: u8,
    pub max_invites: u32,
    pub donjon: i32,
    pub annee: u32,
    pub mois: u32,
    pub jour: u32,
    pub heure: u32,
    pub minute: u32,
    pub drapeaux: u32,
    /// (GUID, statut, rang) des pre-invites d'une creation.
    pub invites: Vec<(u64, u8, u8)>,
}

/// Geste d'edition du calendrier, avec les identifiants du serveur deja resolus.
#[derive(Debug, Clone, PartialEq)]
pub enum IntentionCalendrier {
    Relire,
    Evenement(u64),
    Ecrire { existant: Option<(u64, u64)>, contenu: ContenuCalendrierLua },
    Supprimer(u64),
    Copier { evenement: u64, invitation: u64, annee: u32, mois: u32, jour: u32, heure: u32, minute: u32 },
    Inviter { evenement: u64, invitation: u64, nom: String, pre: bool, guilde: bool },
    Repondre { evenement: u64, invitation: u64, statut: u8 },
    Inscrire { evenement: u64, provisoire: bool },
    RetirerInvite { invite: u64, invitation: u64, ma_invitation: u64, evenement: u64 },
    Statut { invite: u64, evenement: u64, invitation: u64, ma_invitation: u64, statut: u8 },
    Moderateur { invite: u64, evenement: u64, invitation: u64, ma_invitation: u64, rang: u8 },
}

/// Etat du calendrier (TSK-668). Vide tant que le serveur n'a rien envoye.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CalendrierLua {
    pub charge: bool,
    pub evenements: Vec<EvenementCalendrierLua>,
    /// Aujourd'hui, d'apres l'heure de la zone du serveur : (annee, mois, jour).
    pub aujourdhui: Option<(u32, u32, u32)>,
    pub en_attente: u32,
    /// Mois affiche, en mois a partir d'aujourd'hui (`CalendarSetMonth`).
    pub decalage_mois: i32,
    pub ouvert: Option<EvenementOuvertLua>,
    /// Evenement vise par le menu contextuel : (decalage de mois, jour, indice).
    pub contexte: Option<(i32, u32, usize)>,
    /// Evenement copie (id, invitation), a coller sur un autre jour.
    pub presse_papier: Option<(u64, u64)>,
    /// Un ordre est parti et la reponse n'est pas revenue (`CalendarIsActionPending`).
    pub action_en_cours: bool,
    /// TSK-816 : fetes du client (`Holidays.dbc`), dates mises a jour par le serveur.
    #[serde(default)]
    pub fetes: Vec<FeteCalendrierLua>,
    /// TSK-816 : verrous et remises de raid de `SMSG_CALENDAR_SEND_CALENDAR`, en date absolue.
    #[serde(default)]
    pub raids: Vec<RaidCalendrierLua>,
    /// TSK-816 : fete, verrou ou remise ouvert (`CalendarOpenEvent`) : (decalage de mois, jour, indice).
    #[serde(default)]
    pub special_ouvert: Option<(i32, u32, usize)>,
    /// TSK-816 : type de calendrier que l'hote annonce par `CALENDAR_OPEN_EVENT` (« HOLIDAY »...).
    #[serde(default)]
    pub special_a_annoncer: Option<String>,
    /// TSK-816 : heure du serveur a la derniere liste (annee, mois, jour, heure, minute), base des echeances de raid.
    #[serde(default)]
    pub maintenant: Option<(u32, u32, u32, u32, u32)>,
}

/// TSK-816 : une fete du calendrier, ses debuts (annee, mois, jour, heure, minute ; annee 0 = chaque annee)
/// et sa duree totale en minutes.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FeteCalendrierLua {
    pub id: u32,
    pub nom: String,
    pub description: String,
    /// Nom de texture sans chemin ni suffixe (`Calendar_Brewfest`) ; le FrameXML ajoute `Start`/`Ongoing`/`End`.
    pub texture: String,
    pub debuts: Vec<(u32, u32, u32, u32, u32)>,
    pub duree_minutes: u32,
}

/// TSK-816 : verrou (`reinitialisation == false`) ou remise de raid, a sa date absolue.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RaidCalendrierLua {
    pub carte: u32,
    pub nom: String,
    /// Difficulte du serveur, de 0 (raid : 10, 25, 10 h., 25 h.).
    pub difficulte: u32,
    pub instance: u64,
    pub reinitialisation: bool,
    pub annee: u32,
    pub mois: u32,
    pub jour: u32,
    pub heure: u32,
    pub minute: u32,
}

/// Charte de guilde ouverte ou en vente (TSK-686), telle que le serveur l'a annoncee.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CharteLua {
    pub ouverte: bool,
    pub guid: u64,
    pub id: u32,
    pub proprietaire_guid: u64,
    pub proprietaire: String,
    pub titre: String,
    pub requises: u32,
    pub maximum: u32,
    pub signataires: Vec<String>,
    /// Charte en vente chez le PNJ : (GUID du PNJ, prix en cuivre).
    pub vendeur: Option<(u64, u32)>,
}

/// Etat de la guilde du joueur (TSK-659). Vide tant que le serveur n'a rien annonce.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GuildeLua {
    pub dans_guilde: bool,
    pub nom: String,
    pub motd: String,
    pub info: String,
    pub rangs: Vec<RangGuildeLua>,
    pub membres: Vec<MembreGuildeLua>,
    /// Rang du joueur local, retrouve dans le roster par son nom.
    pub rang_local: Option<i32>,
    /// Invitation recue : (inviteur, guilde).
    pub invitation: Option<(String, String)>,
    pub selection: i32,
    pub nb_comptes: i32,
    pub charte: CharteLua,
    /// TSK-984 lot S : droits du joueur (`MSG_GUILD_PERMISSIONS`).
    pub permissions: Option<PermissionsGuildeLua>,
    /// TSK-996 : texte de chaque onglet du coffre (`MSG_QUERY_GUILD_BANK_TEXT`).
    #[serde(default)]
    pub textes_de_banque: HashMap<u8, String>,
    /// Rang en cours d'edition dans `GuildControlPopupFrame` (de 1), ses droits et son retrait d'or modifies.
    pub rang_edite: i32,
    pub droits_edites: u32,
    pub retrait_edite: u32,
    /// Journal des evenements (`MSG_GUILD_EVENT_LOG_QUERY`), du plus recent au plus ancien.
    pub journal_d_evenements: Vec<EvenementDeGuildeLua>,
    /// Journaux du coffre par onglet (de 0 ; 6 = l'or).
    pub journaux_de_banque: Vec<(u8, Vec<TransactionGuildeLua>)>,
    /// TSK-1346 (Cata) : actualites, epinglees puis de la plus recente a la plus ancienne.
    #[serde(default)]
    pub actualites: Vec<ActualiteGuildeLua>,
    /// TSK-1346 (Cata) : recompenses (objet, haut fait requis ou 0, masque de races, reputation minimale, cout en cuivre).
    #[serde(default)]
    pub recompenses: Vec<(u32, u32, u64, i32, u64)>,
    /// TSK-1346 (Cata) : defis par type (de 0) : fait, requis, or au niveau maximal, or.
    #[serde(default)]
    pub defis: Vec<(i32, i32, i32, i32)>,
    /// TSK-1346 : fiches (nom, icone, qualite) des objets cites par les recompenses et actualites, remplies par l'hote
    /// a mesure que les reponses arrivent (`GetItemInfo` ne connait que les objets possedes).
    #[serde(default)]
    pub objets_cites: HashMap<u32, (String, String, u32)>,
}

/// TSK-1346 : une actualite de guilde, nom du membre resolu et date decodee (jour et mois de 0, comme le client).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ActualiteGuildeLua {
    pub id: i32,
    pub genre: i32,
    pub epinglee: bool,
    pub qui: String,
    pub donnees: [i32; 2],
    pub jour_semaine: u32,
    pub jour: u32,
    pub mois: u32,
    pub annee: u32,
}

/// Un totem pose par le serveur : nom et icone resolus par l'hote, debut en secondes de `GetTime`.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TotemLua {
    pub guid: u64,
    pub spell_id: u32,
    pub nom: String,
    pub icone: String,
    pub debut: f64,
    pub duree_s: f64,
}

/// Droits du joueur dans sa guilde : rang, droits `GR_RIGHT_*`, retrait d'or par jour, onglets achetes et (droits, retraits) par onglet.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PermissionsGuildeLua {
    pub rang: u32,
    pub droits: u32,
    pub retrait_or: u32,
    pub onglets_achetes: u8,
    pub onglets: Vec<(u32, u32)>,
}

/// Une ligne du journal des evenements de guilde, noms resolus.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct EvenementDeGuildeLua {
    /// `invite`, `join`, `promote`, `demote`, `remove`, `quit`.
    pub genre: String,
    pub joueur1: String,
    pub joueur2: String,
    pub rang: u8,
    pub depuis_s: u32,
}

/// Une ligne du journal du coffre : `deposit`, `withdraw`, `move`, `repair`, `buyTab`.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TransactionGuildeLua {
    pub genre: String,
    pub joueur: String,
    pub objet: u32,
    pub nombre: u32,
    pub argent: u32,
    pub onglet1: u8,
    pub onglet2: u8,
    pub depuis_s: u32,
}

/// Geste de guilde note par Lua, envoye par l'hote.
#[derive(Debug, Clone, PartialEq)]
pub enum IntentionGuilde {
    Roster,
    Info,
    Inviter(String),
    Accepter,
    Refuser,
    Quitter,
    Dissoudre,
    Exclure(String),
    Promouvoir(String),
    Retrograder(String),
    Chef(String),
    Motd(String),
    NotePublique { nom: String, note: String },
    NoteOfficier { nom: String, note: String },
    TexteInfo(String),
    /// TSK-686 : charte de guilde.
    AcheterCharte(String),
    SignerCharte,
    ProposerCharte(String),
    RendreCharte,
    FermerCharte,
    /// TSK-984 lot S : droits, journaux et rangs.
    Permissions,
    JournalDeBanque(u8),
    JournalDEvenements,
    /// TSK-1346 (Cata) : `QueryGuildNews`, `RequestGuildRewards`, `RequestGuildChallengeInfo`.
    Actualites,
    Recompenses,
    Defis,
    DefinirRang { id: u32, droits: u32, nom: String, retrait_or: u32 },
    AjouterRang(String),
    SupprimerRang,
    /// TSK-545 : retire un objet du coffre vers le premier emplacement libre du sac (onglet et emplacement de 0).
    CoffreVersSac { onglet: u8, emplacement: u8, nombre: i32 },
    /// Deplace un objet d'un emplacement du coffre a un autre.
    CoffreDeplacer { de_onglet: u8, de_emplacement: u8, onglet: u8, emplacement: u8, nombre: i32 },
    /// TSK-996 : charte renommee ou refusee, texte d'un onglet du coffre.
    RenommerCharte(String),
    RefuserCharte,
    TexteDeBanque { onglet: u8, texte: String },
    DemanderTexteDeBanque(u8),
}

/// Une sauvegarde d'instance du joueur (TSK-788), telle que le serveur la donne.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct VerrouDeRaid {
    pub carte: u32,
    /// `Map.dbc` ; vide tant que le client n'a pas pu le lire.
    pub nom: String,
    /// GUID d'instance du serveur, jamais fabrique.
    pub instance: u64,
    /// Difficulte du serveur, de 0 : donjon 0 normal 1 heroique ; raid 0 a 3 (10, 25, 10 h., 25 h.).
    pub difficulte: u32,
    pub verrouille: bool,
    pub etendu: bool,
    /// Sur l'horloge de `GetTime` : echeance donnee par le serveur a la reception.
    pub fin: f64,
    pub raid: bool,
}

/// TSK-940 -- une entree de `WorldStateUI.dbc` : ce que `WorldStateFrame` (AlwaysUpFrame) affiche
/// pour un etat du monde, sur une carte et une zone.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct EntreeUiEtatDuMonde {
    pub id: u32,
    pub carte: u32,
    pub zone: u32,
    pub icone: String,
    /// Texte avec les `%NNNNw` a remplacer par la valeur de l'etat NNNN.
    pub texte: String,
    pub infobulle: String,
    /// L'etat qui decide de l'affichage (0 : cache).
    pub variable: u32,
    /// 0 texte, 1 capture (barre), 2 fenetre d'etat (Joug-d'hiver).
    pub genre: u32,
    pub icone_dynamique: String,
    pub infobulle_dynamique: String,
    pub ui_etendue: String,
    pub variables_etendues: [u32; 3],
}

/// TSK-940 -- une ligne du tableau des scores d'un champ de bataille, prete pour `GetBattlefieldScore`.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ScoreDeChamp {
    pub guid: u64,
    pub nom: String,
    pub coups_fatals: u32,
    pub kills_honorables: u32,
    pub morts: u32,
    pub honneur: u32,
    /// 0 Horde, 1 Alliance (convention de `GetBattlefieldScore`).
    pub faction: u32,
    pub race: String,
    pub classe: String,
    pub jeton_de_classe: String,
    pub degats: u32,
    pub soins: u32,
    pub objectifs: Vec<u32>,
}

/// TSK-941 -- un siege de `VehicleSeat.dbc` : drapeaux A (`0x800` pilote, `0x2000000` entree /
/// sortie libre, `0x4000000` changement de siege) et B.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SiegeDeVehicule {
    pub id: u32,
    pub drapeaux: u32,
    pub drapeaux_b: u32,
    /// GUID du passager connu sur ce siege (0 : vide ou inconnu).
    pub passager: u64,
}

pub const SIEGE_PILOTE: u32 = 0x0000_0800;
pub const SIEGE_ENTREE_OU_SORTIE: u32 = 0x0200_0000;
pub const SIEGE_CHANGEMENT: u32 = 0x0400_0000;

/// TSK-679 -- une minuterie miroir du serveur (`SMSG_START_MIRROR_TIMER`) : valeur et maximum en
/// millisecondes, `valeur` lue a `depuis` (`GetTime()`), `echelle` le sens et la vitesse (-1 decompte).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MinuterieMiroirLua {
    pub active: bool,
    pub valeur: u32,
    pub max: u32,
    pub echelle: i32,
    pub en_pause: bool,
    pub depuis: f64,
    pub sort: u32,
}

/// TSK-952 -- une rune du chevalier de la mort : genre (0 sang, 1 impie, 2 givre, 3 mort),
/// debut et duree de la recharge (secondes de jeu), prete.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RuneLua {
    pub genre: u8,
    pub debut: f64,
    pub duree: f64,
    pub prete: bool,
}

/// TSK-952 -- un compagnon ou une monture du grimoire : sort, nom, icone.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CompagnonLua {
    pub sort: u32,
    pub nom: String,
    pub icone: String,
}

/// TSK-950 -- un canal de discussion rejoint : id `ChatChannels.dbc` (0 : canal libre), nom
/// complet du serveur, membres (GUID, nom, drapeaux : 0x01 proprietaire, 0x02 moderateur,
/// 0x08 muet), drapeaux du canal, nombre de membres annonce.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CanalLua {
    pub id: u32,
    pub nom: String,
    pub membres: Vec<(u64, String, u8)>,
    pub drapeaux: u8,
    pub nombre: u32,
}

/// TSK-950 -- ce que l'interface des canaux demande (noms tels que l'interface les donne ; l'hote
/// resout l'id `ChatChannels.dbc` et le suffixe de zone des canaux du serveur).
/// TSK-1000 : requetes et signalements restants, un geste Lua chacun (`world::requetes`).
#[derive(Debug, Clone, PartialEq)]
pub enum IntentionRequete {
    /// `ComplainChat(lineID)` : auteur, type de message, age en secondes, texte.
    PlainteDeChat { auteur: u64, genre: u32, secondes: u32, texte: String },
    /// `ComplainInboxItem(i)` : nom de l'expediteur (resolu en GUID par l'hote), courrier.
    PlainteDeCourrier { expediteur: String, courrier: u32 },
    /// `ReportPlayerIsPVPAFK(unite)`.
    SignalerAbsent(u64),
    /// `SetSelectedDisplayChannel(id)` : roster affiche et surveille (`USERLIST_*` recus).
    AfficherCanal(String),
    SurveillerCanal(String),
    /// `ClearChannelWatch()`.
    CesserDeSurveiller(String),
    /// `DeclineChannelInvite(nom)`.
    RefuserInvitationDeCanal(String),
    /// `CalendarMassInviteGuild(min, max, rang)` / `CalendarMassInviteArenaTeam(i)` (identifiant serveur).
    InvitesDeGuilde { niveau_min: u32, niveau_max: u32, rang_min: u32 },
    InvitesDEquipe(u32),
    /// `CalendarContextEventComplain()` : evenement et createur signales.
    PlainteDeCalendrier { evenement: u64, guid: u64 },
    /// `SetSavedInstanceExtend(i, prolonger)`.
    ProlongerSauvegarde { carte: u32, difficulte: u32, prolonger: bool },
    /// `ReportBug(texte)` / `ReportSuggestion(texte)`.
    Bogue { suggestion: bool, texte: String },
    /// `SetTaxiBenchmarkMode(actif)` (`/timetest`).
    ModeDeReference(bool),
    /// `CancelLogout()`.
    AnnulerDeconnexion,
    /// `HearthAndResurrectFromArea()` (Joug-d'hiver).
    PierreEtResurrection,
    /// `AbandonSkill(id)` : un metier principal desappris.
    Desapprendre(u32),
    /// `GMReportLag(genre)` : la position est ajoutee par l'hote.
    RetardSignale(u32),
    /// TSK-1001 : `UseSoulstone()` (`CMSG_SELF_RES`), `CancelItemTempEnchantment(slot)`,
    /// `RemoveGlyphFromSocket(socket)` (emplacement de 0), `DismissCompanion("CRITTER")`.
    AutoResurrection,
    AnnulerEnchantementTemporaire(u32),
    RetirerGlyphe(u32),
    RenvoyerLaMascotte,
}

/// TSK-1000 : une ligne de chat telle que `ChatFrame` l'a recue (`lineID`, onzieme argument des
/// `CHAT_MSG_*`), pour `ComplainChat`.
#[derive(Debug, Clone, PartialEq)]
pub struct LigneDeChat {
    pub id: u32,
    pub auteur: u64,
    pub genre: u8,
    pub texte: String,
    /// Sur l'horloge de `GetTime`.
    pub heure: f64,
}
pub const LIGNES_DE_CHAT_GARDEES: usize = 300;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IntentionCanal {
    Rejoindre { nom: String, mot_de_passe: String },
    Quitter(String),
    Lister(String),
    MotDePasse { canal: String, mot_de_passe: String },
    Proprietaire(String),
    DefinirProprietaire { canal: String, joueur: String },
    Moderateur { canal: String, joueur: String },
    Demoderateur { canal: String, joueur: String },
    Muet { canal: String, joueur: String },
    NonMuet { canal: String, joueur: String },
    Inviter { canal: String, joueur: String },
    Expulser { canal: String, joueur: String },
    Bannir { canal: String, joueur: String },
    Debannir { canal: String, joueur: String },
    Annonces(String),
    Moderer(String),
}

/// TSK-941 -- ce que l'interface des vehicules demande.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IntentionVehicule {
    Sortir,
    SiegePrecedent,
    SiegeSuivant,
    ChangerDeSiege(i8),
    Ejecter(u64),
}

/// TSK-940 -- ce que l'interface JcJ demande au serveur.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IntentionPvp {
    DemanderScores,
    DemanderMinuteurUi,
    SoigneurDemander(u64),
    SoigneurRejoindre(u64),
    // TSK-954 : duel (le guid de l'arbitre est dans `duel`).
    AccepterDuel,
    RefuserDuel,
    // TSK-954 : equipes d'arene, par identifiant serveur.
    AreneDemanderEquipe(u32),
    AreneDemanderEffectif(u32),
    AreneInviter { id: u32, nom: String },
    AreneAccepter,
    AreneRefuser,
    AreneQuitter(u32),
    AreneExclure { id: u32, nom: String },
    AreneDissoudre(u32),
    AreneChef { id: u32, nom: String },
    /// `JoinBattlefield` chez un maitre d'arene : emplacement 0..=2, en groupe, cotee.
    RejoindreArene { emplacement: u8, en_groupe: bool, cotee: bool },
    // TSK-954 : Joug-d'hiver.
    JougReponseFile(bool),
    JougReponseEntree(bool),
    JougDemanderFile,
    JougSortir,
    /// TSK-996 : `RequestBattlegroundInstanceInfo` (type de champ) et salut d'un maitre de guerre.
    ListeDesChamps(u32),
    /// TSK-999 : `CMSG_PVP_QUEUE_STATS_REQUEST`, envoye avec la liste des instances.
    StatistiquesDeFile,
    SaluerLeMaitreDeGuerre(u64),
}

/// TSK-955 : une macro (`CreateMacro`), de compte ou de personnage.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MacroLua {
    pub nom: String,
    /// Nom de l'icone (`INV_Misc_QuestionMark`), sans chemin.
    pub icone: String,
    pub corps: String,
}

/// TSK-955 : un jeu d'equipement du gestionnaire (`SMSG_EQUIPMENT_SET_LIST`).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct JeuDEquipementLua {
    pub guid: u64,
    pub index: u32,
    pub nom: String,
    pub icone: String,
    /// Par emplacement 0..=18 : guid de l'objet, 1 pour un emplacement ignore, 0 pour vide.
    pub objets: [u64; 19],
    /// Entrees d'objet correspondantes (0 inconnue), posees par l'hote.
    pub entrees: [u32; 19],
}

/// TSK-955 : une gemme posee dans une chasse avant `AcceptSockets`.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GemmePosee {
    pub guid: u64,
    pub entree: u32,
    pub nom: String,
    pub icone: String,
    /// Couleurs que la gemme accepte (masque 1 meta, 2 rouge, 4 jaune, 8 bleue).
    pub couleurs: u32,
}

/// TSK-955 : l'objet ouvert dans la fenetre de sertissage.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SertissageLua {
    /// (sac, case) 1-based comme `PickupContainerItem` ; sac 0 : emplacement d'equipement.
    pub sac: u32,
    pub case: u32,
    pub guid: u64,
    pub entree: u32,
    pub nom: String,
    pub icone: String,
    pub qualite: u32,
    /// Couleur de chaque chasse (0 : pas de chasse).
    pub chasses: [u32; 3],
    /// Gemmes deja serties : (nom, icone), par l'enchantement de la chasse.
    pub gemmes_actuelles: [Option<(String, String)>; 3],
    pub nouvelles_gemmes: [Option<GemmePosee>; 3],
}

/// TSK-955 : la chaise du barbier : les choix en cours (coiffure, couleur, pilosite, peau).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BarbierLua {
    pub ouvert: bool,
    /// Valeurs portees par le personnage (`PLAYER_BYTES`).
    pub actuel: [u32; 4],
    /// Valeurs choisies dans la fenetre.
    pub choix: [u32; 4],
    /// Cout de base au niveau du joueur (`gtBarberShopCostBase.dbc`), en cuivre.
    pub cout_de_base: u32,
}

/// TSK-955 : un style du barbier (`BarberShopStyle.dbc`) : genre (0 coiffure, 1 pilosite, 3 peau... selon
/// la table), nom, race, sexe (0 masculin, 1 feminin), identifiant de la coiffure ou du poil, cout relatif.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct StyleDeBarbier {
    pub genre: u32,
    pub nom: String,
    pub race: u32,
    pub sexe: u32,
    pub donnee: u32,
    pub cout: f32,
}

/// TSK-955 : ce que les services demandent au serveur.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IntentionService {
    SertirGemmes { objet: u64, gemmes: [u64; 3] },
    EnregistrerJeu(JeuDEquipementLua),
    UtiliserJeu(JeuDEquipementLua),
    SupprimerJeu(u64),
    Coiffer { coiffure: u32, couleur: u32, pilosite: u32, peau: u32 },
    Posture(u32),
    BasculerHeaume,
    BasculerCape,
    Fourreau(u32),
    /// L'objet (0 : tout) et la banque de guilde ; le marchand est celui de la fenetre ouverte.
    Reparer { objet: u64, banque_de_guilde: bool },
    BasculerJcJ(Option<bool>),
    /// Les macros ont change : a ecrire dans les donnees de compte (4 : compte, 5 : personnage).
    EnregistrerMacros,
    DemanderDonneesDeCompte(u32),
    DemanderProchainCourrier,
}

/// TSK-972 : une ligne du compteur de degats : un acteur dans un segment de combat.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LigneDeCompteur {
    pub nom: String,
    pub degats: u64,
    pub soins: u64,
    pub surguerison: u64,
    pub degats_recus: u64,
    pub coups: u32,
    pub critiques: u32,
    /// (sort, total), les plus gros d'abord, dix au plus.
    pub par_sort: Vec<(String, u64)>,
}

/// TSK-972 : un segment de combat (du premier coup a cinq secondes sans coup).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SegmentDeCombatLua {
    pub nom: String,
    pub duree_s: f32,
    pub en_cours: bool,
    pub lignes: Vec<LigneDeCompteur>,
}

/// TSK-954 : ce que le gestionnaire de champ de bataille de monde (Joug-d'hiver) a dit.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct JougDHiverLua {
    pub bataille: u32,
    pub zone: u32,
    pub en_file: bool,
    pub entre: bool,
    pub echauffement: bool,
    /// Invitation a entrer en attente : delai en secondes.
    pub invitation_entree: Option<u32>,
}

/// Un objet mis aux des par le groupe (TSK-681), tel que `GroupLootFrame` le demande par son numero.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct JetDeButin {
    /// Numero propre au client (le serveur n'en donne pas) : source et emplacement ne sont uniques qu'ensemble.
    pub id: u32,
    pub source: u64,
    pub emplacement: u32,
    pub objet: u32,
    pub nom: String,
    pub icone: String,
    pub quantite: u32,
    pub qualite: u32,
    /// Sur l'horloge de `GetTime`.
    pub fin: f64,
    pub delai_ms: u32,
    /// 1 passer, 2 besoin, 4 cupidite, 8 desenchanter.
    pub masque: u8,
    /// `START_LOOT_ROLL` n'est tire qu'une fois la fiche de l'objet connue (ou renoncee).
    pub annonce: bool,
    /// Secondes ecoulees sans fiche d'objet.
    pub attente: f32,
}

/// Gestes du joueur dans la fenetre de butin, relayes au serveur par l'hote.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum IntentionButin {
    /// Emplacement serveur de l'objet, ou `None` pour l'argent.
    Prendre(Option<u8>),
    Fermer,
    /// `RollOnLoot(numero, choix)` : 0 passer, 1 besoin, 2 cupidite, 3 desenchanter.
    Jet { id: u32, choix: u8 },
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CastingInfo {
    pub name: String,
    pub name_subtext: String,
    pub text: String,
    pub texture: String,
    pub start_time: f64, // ms
    pub end_time: f64,   // ms
    pub is_trade_skill: bool,
    pub cast_id: u32,
    pub not_interruptible: bool,
}

/// Une ligne de l'onglet « Compétences » (TSK-542), dans la forme que
/// `GetSkillLineInfo` rend au FrameXML. Une ligne d'en-tête (« Armes »,
/// « Métiers ») n'a ni rang ni maximum : elle groupe les suivantes.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SkillLineData {
    pub name: String,
    pub is_header: bool,
    pub is_expanded: bool,
    pub rank: u32,
    pub max_rank: u32,
    pub modifier: i32,
}

/// TSK-628 -- ce que l'onglet « Réputation » demande au serveur.
///
/// La guerre, l'inactivité et la faction suivie sont tenues par le serveur :
/// les basculer seulement en mémoire rendrait une case cochée que la
/// connexion suivante démentirait. Le Lua dépose ici, le pont ECS envoie.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FactionRequest {
    AtWar { rep_list_id: u32, at_war: bool },
    Inactive { rep_list_id: u32, inactive: bool },
    /// `None` pour ne plus suivre aucune faction.
    Watched(Option<u32>),
}

/// Une ligne de l'onglet « Réputation » (TSK-542), dans la forme que
/// `GetFactionInfo` rend au FrameXML.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FactionData {
    pub faction_id: u32,
    /// TSK-628 -- l'index par lequel le serveur désigne cette faction
    /// (`ReputationListID`), `u32::MAX` pour une en-tête sans réputation.
    /// C'est lui qui repart au serveur pour la guerre ou la faction suivie.
    pub rep_list_id: u32,
    pub name: String,
    pub description: String,
    /// 1 = Haï … 8 = Exalté, comme `FACTION_BAR_COLORS` côté FrameXML.
    pub standing_id: u32,
    pub bar_min: i32,
    pub bar_max: i32,
    pub bar_value: i32,
    pub is_header: bool,
    pub is_collapsed: bool,
    pub at_war: bool,
    /// TSK-628 -- la case « en guerre » reste grisée sur une faction qui ne
    /// peut pas l'être (drapeau `PEACE_FORCED`) ou sur une en-tête nue.
    pub can_toggle_at_war: bool,
    pub is_inactive: bool,
    /// TSK-628 -- faux pour une en-tête de groupe sans réputation propre :
    /// `ReputationFrame` dessine alors un titre sans barre.
    pub has_rep: bool,
    /// TSK-628 -- ligne indentée sous une en-tête.
    pub is_child: bool,
    /// TSK-628 -- profondeur réelle dans l'arbre, que le FrameXML ne voit pas
    /// (il ne connaît que `is_child`) mais dont le pliage a besoin : replier
    /// une en-tête cache tout ce qui suit et descend plus bas qu'elle.
    pub depth: u8,
    pub is_watched: bool,
}

/// Une ligne de l'onglet « Monnaies » (TSK-629), dans la forme que
/// `GetCurrencyListInfo` rend au FrameXML (`Blizzard_TokenUI`).
/// TSK-645 -- Un talent de la grille, tel que `GetTalentInfo` le rend.
///
/// `tier` et `column` sont **1-based** : c'est la convention du FrameXML, qui
/// s'en sert directement comme indices de grille. Le DBC, lui, compte a partir
/// de zero -- la conversion se fait a l'entree, pas a la lecture.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TalentData {
    /// Identifiant `Talent.dbc`, ce que le serveur attend dans
    /// `CMSG_LEARN_TALENT`.
    pub id: u32,
    pub name: String,
    /// Chemin de texture de l'icone, ou nom nu si l'icone n'a pas ete resolue.
    pub icon: String,
    pub tier: u32,
    pub column: u32,
    pub current_rank: u32,
    pub max_rank: u32,
    /// Talent « d'exception » : un seul point, encadre d'or a l'ecran.
    pub is_exceptional: bool,
    /// Prerequis, en coordonnees de grille 1-based : `(tier, column, rang
    /// atteint)`. Le FrameXML en tire ses fleches de dependance.
    pub prereqs: Vec<(u32, u32, bool)>,
    /// Rang vise par l'apercu, avant validation (`AddPreviewTalentPoints`).
    /// Egal a `current_rank` tant que rien n'est en attente.
    pub preview_rank: u32,
    /// Description du sort de chaque rang, dans l'ordre des rangs. C'est ce
    /// que l'infobulle montre ; le client la tire de `Spell.dbc`, rang par
    /// rang, et non d'un texte unique pour le talent.
    #[serde(default)]
    pub rank_descriptions: Vec<String>,
}

/// TSK-645 -- Un arbre de talents (`TalentTab.dbc`), avec sa grille.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TalentTabData {
    pub id: u32,
    pub name: String,
    pub description: String,
    pub icon: String,
    /// Nom de la texture de fond (`WarriorArms`), sans chemin.
    pub background: String,
    pub talents: Vec<TalentData>,
}

impl TalentTabData {
    /// Points reellement depenses dans cet arbre.
    pub fn points_spent(&self) -> u32 {
        self.talents.iter().map(|t| t.current_rank).sum()
    }

    /// Points depenses en comptant l'apercu : c'est ce nombre qui ouvre les
    /// rangees suivantes pendant qu'on repartit ses points.
    pub fn preview_points_spent(&self) -> u32 {
        self.talents.iter().map(|t| t.preview_rank).sum()
    }
}

/// Une ligne de l'onglet « Monnaies » (TSK-629), dans la forme que
/// `GetCurrencyListInfo` rend au FrameXML (`Blizzard_TokenUI`).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CurrencyData {
    pub name: String,
    pub is_header: bool,
    pub is_expanded: bool,
    pub is_unused: bool,
    pub is_watched: bool,
    pub count: u32,
    /// 1 = Points d'arène, 2 = Points d'honneur, 0 = Emblème standard.
    pub extra_currency_type: u32,
    pub icon: String,
    pub item_id: u32,
}

// ============================================================================
// LFG / LFD (Recherche de donjons) -- TSK-646
// ============================================================================

/// Rôles choisis par le joueur pour la recherche de groupe.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LfgRoles {
    pub leader: bool,
    pub tank: bool,
    pub healer: bool,
    pub dps: bool,
}

/// Récompense spécifique d'un donjon LFG.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LfgRewardItem {
    pub name: String,
    pub texture: String,
    pub num_items: u32,
    pub is_bonus: bool,
    pub reward_type: u32,
}

/// Description d'un donjon (aléatoire, spécifique ou en-tête de catégorie).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LfgDungeonData {
    pub id: i32, // ID négatif pour les en-têtes de catégorie
    pub name: String,
    /// 1 = Donjon, 5 = Héroïque, 6 = Donjon aléatoire, 0 = En-tête
    pub type_id: u32,
    pub min_level: u32,
    pub max_level: u32,
    pub rec_level: u32,
    pub min_rec_level: u32,
    pub max_rec_level: u32,
    pub expansion_level: u32,
    pub group_id: i32,
    pub texture: String,
    pub difficulty: u32,
    pub max_players: u32,
    pub description: String,
    pub is_holiday: bool,
    // Récompenses
    pub done_today: bool,
    pub money_base: u32,
    pub xp_base: u32,
    pub rewards: Vec<LfgRewardItem>,
    pub num_currency_rewards: u32,
    // Verrouillage
    pub is_locked: bool,
    pub lock_reason: u32,
    pub lock_description: String,
}

/// Membre d'une proposition de groupe trouvée (`SMSG_LFG_PROPOSAL_UPDATE` : rôle et réponse, ni nom ni niveau).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LfgProposalMember {
    pub is_leader: bool,
    pub role: String, // "TANK", "HEALER", "DAMAGER"
    pub responded: bool,
    pub is_accepted: bool,
}

/// Proposition de donjon trouvé (`LFDDungeonReadyPopup`).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LfgProposal {
    pub exists: bool,
    pub type_id: u32,
    /// Numéro de proposition du serveur, renvoyé tel quel dans la réponse.
    pub id: u32,
    pub name: String,
    pub texture: String,
    /// Rôle attribué au joueur local.
    pub role: String,
    pub has_responded: bool,
    pub encounters: u32,
    pub members: Vec<LfgProposalMember>,
}

/// Statistiques de file d'attente (`GetLFGQueueStats`).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LfgQueueStats {
    pub has_data: bool,
    /// Rôles encore manquants (`SMSG_LFG_QUEUE_STATUS`).
    pub leader_needs: u32,
    pub tank_needs: u32,
    pub healer_needs: u32,
    pub dps_needs: u32,
    pub instance_type: u32,
    pub instance_name: String,
    pub average_wait: i32,
    pub tank_wait: i32,
    pub healer_wait: i32,
    pub damage_wait: i32,
    pub my_wait: i32,
    pub queued_time: u32,
}

/// Vérification des rôles du groupe (`SMSG_LFG_ROLE_CHECK_UPDATE`).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LfgRoleCheck {
    pub in_progress: bool,
    /// Identifiants de donjon (sans l'octet de genre) et leur genre (`LFGDungeons.dbc`).
    pub donjons: Vec<(u32, u32)>,
    pub membres: u32,
}

/// Proposition de vote d'exclusion (`VOTE_BOOT_PLAYER`).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LfgBootProposal {
    pub in_progress: bool,
    pub did_vote: bool,
    pub my_vote: bool,
    pub target_name: String,
    pub total_votes: u32,
    pub boot_votes: u32,
    pub time_left: u32,
    pub reason: String,
}

/// État global du système LFG / LFD.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LfgState {
    pub roles: LfgRoles,
    pub is_queued: bool,
    pub queued_dungeons: Vec<i32>,
    pub random_dungeons: Vec<LfgDungeonData>,
    pub specific_dungeons: Vec<LfgDungeonData>,
    pub queue_stats: HashMap<u32, LfgQueueStats>,
    pub proposal: Option<LfgProposal>,
    pub role_check: Option<LfgRoleCheck>,
    /// Dernier message du serveur sur la file (refus d'inscription, téléportation, fonction coupée).
    pub dernier_message: String,
    pub boot_proposal: Option<LfgBootProposal>,
    pub deserter_expiration: f64,
    pub cooldown_refund: u32,
    /// TSK-654 -- donjons aleatoires de `LFGDungeons.dbc` ; `random_dungeons`
    /// n'en garde que ceux que le serveur ouvre a ce personnage.
    pub catalogue_aleatoires: Vec<LfgDungeonData>,
    /// TSK-654 -- donjons fermes a ce personnage, avec la raison du serveur
    /// (`LFG_LOCKSTATUS_*`, indice de `LFG_INSTANCE_INVALID_CODES`).
    pub verrous: HashMap<i32, u32>,
    /// TSK-942 -- recompense du dernier donjon aleatoire termine (`SMSG_LFG_PLAYER_REWARD`),
    /// lue par `GetLFGCompletionReward` ; `None` tant que le serveur n'en a pas envoye.
    pub recompense_terminee: Option<RecompenseDeDonjon>,
    /// TSK-984 suite -- raids du navigateur de raids (`LFGDungeons.dbc` type 2, avec leurs en-tetes).
    pub raids: Vec<LfgDungeonData>,
    /// TSK-984 suite -- navigateur de raids : recherche en cours et derniere liste du serveur.
    pub lfr: LfrState,
}

/// Navigateur de raids (LFR) : raid cherche et inscrits annonces par `SMSG_LFG_UPDATE_LIST`.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LfrState {
    pub recherche: Option<u32>,
    pub joueurs: Vec<JoueurLfrLua>,
}

/// Un inscrit du navigateur de raids, noms resolus par l'hote.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct JoueurLfrLua {
    pub guid: u64,
    pub nom: String,
    pub niveau: u32,
    pub zone: String,
    pub classe: String,
    pub jeton_classe: String,
    pub commentaire: String,
    /// Nombre de membres de son groupe (0 : seul).
    pub membres: u32,
    pub chef: bool,
    pub tank: bool,
    pub soigneur: bool,
    pub degats: bool,
}

/// TSK-942 -- ce que `LFG_COMPLETION_REWARD` annonce : donjon, argent, experience, etrangers,
/// objets (id, affichage, nombre).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RecompenseDeDonjon {
    pub nom: String,
    pub argent: u32,
    pub experience: u32,
    pub etrangers: u32,
    pub objets: Vec<(u32, u32, u32)>,
}

/// Etat de depart de la recherche de donjons (TSK-654) : aucun donjon. Le
/// catalogue vient de `LFGDungeons.dbc`, les aleatoires et les verrous du
/// serveur (`SMSG_LFG_PLAYER_INFO`) ; une liste inventee se lisait comme vraie.
pub fn lfg_wotlk_par_defaut() -> LfgState {
    LfgState {
        roles: LfgRoles {
            leader: false,
            tank: false,
            healer: false,
            dps: true,
        },
        ..Default::default()
    }
}

/// Un noeud de vol pour la carte de taxi (TSK-662).
/// TSK-1130 : un point de vol du client (`TaxiNodes.dbc`) : id, carte, position monde (x, y), nom.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NoeudDeVol {
    pub id: u32,
    pub carte: u32,
    pub x: f32,
    pub y: f32,
    pub nom: String,
    /// `MountCreatureID` Horde (colonne 22) et Alliance (23) : 0 = point sans vol pour ce camp.
    pub monture_horde: u32,
    pub monture_alliance: u32,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TaxiNodeLua {
    pub id: u32,
    pub name: String,
    pub x: f32,
    pub y: f32,
    pub cost: u32,
    pub node_type: String,
    pub routes: Vec<(f32, f32, f32, f32)>,
    /// TSK-1130 : points traverses depuis le point courant (compris), jusqu'a celui-ci.
    #[serde(default)]
    pub chemin: Vec<u32>,
}

/// Un objet mis aux enchères à l'Hôtel des Ventes (TSK-661).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AuctionItemLua {
    pub auction_id: u32,
    pub name: String,
    pub texture: String,
    pub count: u32,
    pub quality: u32,
    pub can_use: bool,
    pub level: u32,
    pub min_bid: u32,
    pub min_increment: u32,
    pub buyout_price: u32,
    pub bid_amount: u32,
    pub high_bidder: String,
    /// L'enchere en tete est celle du joueur (le FrameXML n'affiche « Your bid » que pour elle).
    pub high_bidder_is_me: bool,
    pub owner_name: String,
    pub sale_status: u32,
    pub item_id: u32,
    pub has_all_info: bool,
    pub time_left: u32,
    pub item_link: String,
}

/// TSK-661 : l'objet pose sur la case de vente (`ClickAuctionSellItemButton`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VenteHotelLua {
    /// Case du sac (identifiants du Lua : sac, emplacement 1-based).
    pub sac: u32,
    pub emplacement: u32,
    pub objet: u32,
    pub nom: String,
    pub texture: String,
    pub qualite: u32,
    /// Quantite de la case.
    pub quantite: u32,
    /// Quantite de cet objet dans tous les sacs.
    pub total: u32,
    /// Prix de vente marchand a l'unite (0 : inconnu ou sans valeur) et taille maximale de pile.
    pub prix_unitaire: u32,
    pub pile_max: u32,
}

/// TSK-661 : `StartAuction`, a envoyer par l'hote (un `CMSG_AUCTION_SELL_ITEM` par pile).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DemandeVenteLua {
    pub hotel: u64,
    pub sac: u32,
    pub emplacement: u32,
    pub pile: u32,
    pub piles: u32,
    pub mise: u32,
    pub rachat: u32,
    /// Duree en minutes (720, 1440 ou 2880), comme le serveur l'attend.
    pub minutes: u32,
}

/// Critères de recherche d'enchères (TSK-661).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AuctionQueryRequestLua {
    pub name: String,
    pub min_level: u8,
    pub max_level: u8,
    pub inv_type: u32,
    pub class_filter: u32,
    pub subclass_filter: u32,
    pub page: u32,
    pub is_usable: bool,
    pub quality_index: i32,
    pub get_all: bool,
    /// TSK-1352 : Cata, filtres de categorie de l'interface 4.4 : (classe, sous-classe ou -1, masque d'emplacements).
    #[serde(default)]
    pub filtres_cata: Vec<(i32, i32, u64)>,
}

/// Description d'un type de champ de bataille (TSK-656).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BattlegroundTypeLua {
    pub id: u32,
    pub name: String,
    pub can_enter: bool,
    pub is_holiday: bool,
    pub is_random: bool,
    pub map_description: String,
    pub max_players: u32,
    pub game_type: String,
    pub icon_texture: String,
    pub short_description: String,
    pub min_level: u32,
    pub max_level: u32,
}

/// Statut d'un slot de file de champ de bataille (TSK-656).
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct BattlefieldStatusLua {
    pub queue_slot: u32,
    pub status: String, // "none", "queued", "confirm", "active"
    pub map_name: String,
    pub instance_id: u32,
    pub min_level: u32,
    pub max_level: u32,
    pub team_size: u32,
    pub is_registered_match: bool,
    pub time_waited_ms: u32,
    pub avg_wait_time_ms: u32,
    pub time_to_remove_ms: u32,
    /// Type de champ de bataille de la file : `CMSG_BATTLEFIELD_PORT` le
    /// reclame pour entrer ou quitter (TSK-656).
    #[serde(default)]
    pub bg_type_id: u32,
}

/// Membre d'une équipe d'arène (TSK-656).
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ArenaTeamMemberLua {
    pub name: String,
    pub rank: u32,
    pub level: u32,
    pub class_name: String,
    pub online: bool,
    pub played: u32,
    pub win: u32,
    pub season_played: u32,
    pub season_win: u32,
    pub personal_rating: u32,
}

/// Équipe d'arène (2v2, 3v3 ou 5v5, TSK-656).
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ArenaTeamLua {
    /// TSK-954 : identifiant serveur, rang, et si le joueur en est le capitaine.
    pub team_id: u32,
    pub team_rank: u32,
    pub is_captain: bool,
    pub team_name: String,
    pub team_size: u32, // 2, 3, 5
    pub team_rating: u32,
    pub team_played: u32,
    pub team_wins: u32,
    pub season_team_played: u32,
    pub season_team_wins: u32,
    pub player_played: u32,
    pub player_season_played: u32,
    pub player_rating: u32,
    pub background_color: (f32, f32, f32),
    pub emblem_style: u32,
    pub emblem_color: (f32, f32, f32),
    pub border_style: u32,
    pub border_color: (f32, f32, f32),
    pub members: Vec<ArenaTeamMemberLua>,
}

/// Statistiques JcJ globales du joueur (TSK-656).
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct PvpStatsLua {
    pub lifetime_hk: u32,
    pub lifetime_cp: u32,
    pub lifetime_max_rank: u32,
    pub yesterday_hk: u32,
    pub yesterday_cp: u32,
    pub session_hk: u32,
    pub session_cp: u32,
    pub honor_currency: u32,
    pub arena_currency: u32,
    pub arena_season: u32,
}

/// Champs de bataille officiels WotLK 3.3.5a par défaut (TSK-656).
pub fn battlegrounds_wotlk_par_defaut() -> Vec<BattlegroundTypeLua> {
    vec![
        BattlegroundTypeLua {
            id: 32,
            name: "Champ de bataille aléatoire".into(),
            can_enter: true,
            is_holiday: false,
            is_random: true,
            map_description: "Rejoignez la file d'attente pour un champ de bataille aléatoire et remportez des récompenses d'honneur supplémentaires.".into(),
            max_players: 40,
            game_type: "Aléatoire".into(),
            icon_texture: "Interface\\Icons\\Achievement_Arena_2v2_7".into(),
            short_description: "Participez à une bataille aléatoire.".into(),
            min_level: 10,
            max_level: 80,
        },
        BattlegroundTypeLua {
            id: 2,
            name: "Goulet des Chanteguerres".into(),
            can_enter: true,
            is_holiday: false,
            is_random: false,
            map_description: "Capturez le drapeau ennemi et ramenez-le à votre base tout en défendant le vôtre.".into(),
            max_players: 10,
            game_type: "Capture du drapeau".into(),
            icon_texture: "Interface\\Icons\\Spell_Nature_BloodLust".into(),
            short_description: "10 contre 10 — Capture de drapeau".into(),
            min_level: 10,
            max_level: 80,
        },
        BattlegroundTypeLua {
            id: 3,
            name: "Bassin d'Arathi".into(),
            can_enter: true,
            is_holiday: false,
            is_random: false,
            map_description: "Prenez le contrôle des 5 ressources stratégiques pour amasser des points de victoire.".into(),
            max_players: 15,
            game_type: "Contrôle de ressources".into(),
            icon_texture: "Interface\\Icons\\INV_BannerPVP_02".into(),
            short_description: "15 contre 15 — Contrôle territorial".into(),
            min_level: 20,
            max_level: 80,
        },
        BattlegroundTypeLua {
            id: 7,
            name: "L'Œil du cyclone".into(),
            can_enter: true,
            is_holiday: false,
            is_random: false,
            map_description: "Capturez les quatre tours et conservez le drapeau central dans les Terres foudroyées de l'Outreterre.".into(),
            max_players: 15,
            game_type: "Hybride tours/drapeau".into(),
            icon_texture: "Interface\\Icons\\Spell_Nature_EyeOfTheStorm".into(),
            short_description: "15 contre 15 — Tours et drapeau".into(),
            min_level: 61,
            max_level: 80,
        },
        BattlegroundTypeLua {
            id: 1,
            name: "Vallée d'Alterac".into(),
            can_enter: true,
            is_holiday: false,
            is_random: false,
            map_description: "Grande bataille territoriale à 40 contre 40 visant à détruire les tours ennemies et vaincre le général adverse.".into(),
            max_players: 40,
            game_type: "Guerre à grande échelle".into(),
            icon_texture: "Interface\\Icons\\INV_Jewelry_Necklace_21".into(),
            short_description: "40 contre 40 — Siège et conquête".into(),
            min_level: 51,
            max_level: 80,
        },
        BattlegroundTypeLua {
            id: 9,
            name: "Rivage des Anciens".into(),
            can_enter: true,
            is_holiday: false,
            is_random: false,
            map_description: "Attaquez ou défendez la forteresse des titans en utilisant des engins de siège sur la plage de Norfendre.".into(),
            max_players: 15,
            game_type: "Assaut amphibie".into(),
            icon_texture: "Interface\\Icons\\Achievement_BG_win_StrandofAncients".into(),
            short_description: "15 contre 15 — Véhicules et démolition".into(),
            min_level: 71,
            max_level: 80,
        },
        BattlegroundTypeLua {
            id: 30,
            name: "Île des Conquérants".into(),
            can_enter: true,
            is_holiday: false,
            is_random: false,
            map_description: "Prenez d'assaut les remparts de la forteresse ennemie avec des canonnières et des catapultes.".into(),
            max_players: 40,
            game_type: "Siège de forteresse".into(),
            icon_texture: "Interface\\Icons\\Achievement_BG_IsleOfConquest_node_all".into(),
            short_description: "40 contre 40 — Siège complet".into(),
            min_level: 71,
            max_level: 80,
        },
    ]
}

/// Description d'un objet en cours d'échange (TSK-664 / TradeFrame).
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct TradeItemLua {
    pub name: String,
    pub texture: String,
    pub num_items: u32,
    pub quality: u32,
    pub is_usable: bool,
    pub enchantment: Option<String>,
    pub item_link: String,
    pub bag: u8,
    pub slot: u8,
}

/// État complet de l'échange entre deux joueurs (TSK-664 / TradeFrame).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TradeStateLua {
    pub is_open: bool,
    pub partner_guid: Option<u64>,
    pub partner_name: String,
    pub player_items: [Option<TradeItemLua>; 7],
    pub target_items: [Option<TradeItemLua>; 7],
    pub player_money: u32,
    pub target_money: u32,
    pub player_accepted: bool,
    pub target_accepted: bool,
    pub potential_bind_enchant: bool,
}

impl Default for TradeStateLua {
    fn default() -> Self {
        Self {
            is_open: false,
            partner_guid: None,
            partner_name: "Cible".to_string(),
            player_items: Default::default(),
            target_items: Default::default(),
            player_money: 0,
            target_money: 0,
            player_accepted: false,
            target_accepted: false,
            potential_bind_enchant: false,
        }
    }
}

/// Statistiques d'honneur d'un joueur inspecté (TSK-663 / Blizzard_InspectUI).
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct InspectHonorLua {
    pub today_hk: u32,
    pub today_honor: u32,
    pub yesterday_hk: u32,
    pub yesterday_honor: u32,
    pub lifetime_hk: u32,
    pub lifetime_rank: u32,
}

/// Équipe d'arène d'un joueur inspecté (TSK-663 / Blizzard_InspectUI).
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct InspectArenaTeamLua {
    pub team_name: String,
    pub team_size: u32, // 2, 3, 5
    pub team_rating: u32,
    pub team_played: u32,
    pub team_wins: u32,
    pub player_played: u32,
    pub player_rating: u32,
    pub background_color: (f32, f32, f32),
    pub emblem_style: i32,
    pub emblem_color: (f32, f32, f32),
    pub border_style: i32,
    pub border_color: (f32, f32, f32),
}

/// État complet de l'inspection d'un autre joueur (TSK-663 / Blizzard_InspectUI).
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct InspectStateLua {
    pub unit: Option<String>,
    pub guid: Option<u64>,
    pub has_honor_data: bool,
    pub honor: InspectHonorLua,
    pub arena_teams: [Option<InspectArenaTeamLua>; 3],
    /// 19 emplacements d'équipement de la cible inspectée (1..=19).
    pub equipment: [Option<ItemData>; 19],
    /// Onglets de talents de la cible inspectée.
    pub talent_tabs: Vec<TalentTabData>,
}

/// Devises standard WoW 3.3.5a (WotLK) par défaut (donjons, raids, JcJ).
pub fn devises_wotlk_par_defaut() -> Vec<CurrencyData> {
    vec![
        CurrencyData {
            name: "Donjons & Raids".into(),
            is_header: true,
            is_expanded: true,
            ..Default::default()
        },
        CurrencyData {
            name: "Emblème de givre".into(),
            is_header: false,
            is_expanded: false,
            is_unused: false,
            is_watched: false,
            count: 0,
            extra_currency_type: 0,
            icon: "Interface/Icons/Spell_Frost_FrostEmblem".into(),
            item_id: 49426,
        },
        CurrencyData {
            name: "Emblème de triomphe".into(),
            is_header: false,
            is_expanded: false,
            is_unused: false,
            is_watched: false,
            count: 0,
            extra_currency_type: 0,
            icon: "Interface/Icons/Spell_Holy_SummonChampion".into(),
            item_id: 47241,
        },
        CurrencyData {
            name: "Emblème de conquête".into(),
            is_header: false,
            is_expanded: false,
            is_unused: false,
            is_watched: false,
            count: 0,
            extra_currency_type: 0,
            icon: "Interface/Icons/Spell_Holy_ChampionsBond".into(),
            item_id: 45624,
        },
        CurrencyData {
            name: "Emblème de vaillance".into(),
            is_header: false,
            is_expanded: false,
            is_unused: false,
            is_watched: false,
            count: 0,
            extra_currency_type: 0,
            icon: "Interface/Icons/Spell_Holy_ProclaimChampion".into(),
            item_id: 40753,
        },
        CurrencyData {
            name: "Emblème d'héroïsme".into(),
            is_header: false,
            is_expanded: false,
            is_unused: false,
            is_watched: false,
            count: 0,
            extra_currency_type: 0,
            icon: "Interface/Icons/Spell_Holy_ProclaimChampion_02".into(),
            item_id: 40752,
        },
        CurrencyData {
            name: "Joueur contre Joueur".into(),
            is_header: true,
            is_expanded: true,
            ..Default::default()
        },
        CurrencyData {
            name: "Points d'honneur".into(),
            is_header: false,
            is_expanded: false,
            is_unused: false,
            is_watched: false,
            count: 0,
            extra_currency_type: 2,
            icon: "Interface/PVPFrame/PVP-HonorPoints-Icon".into(),
            item_id: 43308,
        },
        CurrencyData {
            name: "Points d'arène".into(),
            is_header: false,
            is_expanded: false,
            is_unused: false,
            is_watched: false,
            count: 0,
            extra_currency_type: 1,
            icon: "Interface/PVPFrame/PVP-ArenaPoints-Icon".into(),
            item_id: 43307,
        },
    ]
}

// ============================================================================
// Glyphes (Blizzard_GlyphUI) -- TSK-647
// ============================================================================

/// État d'un emplacement de glyphe (TSK-647 / Blizzard_GlyphUI).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GlyphSocketData {
    /// Vrai si l'emplacement est déverrouillé selon le niveau du joueur.
    pub enabled: bool,
    /// 1 = GLYPHTYPE_MAJOR, 2 = GLYPHTYPE_MINOR
    pub glyph_type: u32,
    /// Sort lié au glyphe posé (si présent).
    pub spell_id: Option<u32>,
    /// Nom de la texture d'icône (si présent).
    pub icon: Option<String>,
    /// Nom du glyphe pour l'infobulle (si présent).
    pub name: Option<String>,
    /// Description d'effet pour l'infobulle (si présent).
    pub tooltip: Option<String>,
}

/// 6 emplacements par défaut WotLK (3 majeurs, 3 mineurs).
pub fn glyphes_wotlk_par_defaut() -> Vec<GlyphSocketData> {
    vec![
        // Emplacement 1 : Majeur (Haut, lvl 15)
        GlyphSocketData { enabled: false, glyph_type: 1, spell_id: None, icon: None, name: None, tooltip: None },
        // Emplacement 2 : Mineur (Bas, lvl 15)
        GlyphSocketData { enabled: false, glyph_type: 2, spell_id: None, icon: None, name: None, tooltip: None },
        // Emplacement 3 : Majeur (Haut-Gauche, lvl 30)
        GlyphSocketData { enabled: false, glyph_type: 1, spell_id: None, icon: None, name: None, tooltip: None },
        // Emplacement 4 : Mineur (Bas-Droite, lvl 50)
        GlyphSocketData { enabled: false, glyph_type: 2, spell_id: None, icon: None, name: None, tooltip: None },
        // Emplacement 5 : Majeur (Haut-Droite, lvl 80)
        GlyphSocketData { enabled: false, glyph_type: 1, spell_id: None, icon: None, name: None, tooltip: None },
        // Emplacement 6 : Mineur (Bas-Gauche, lvl 70)
        GlyphSocketData { enabled: false, glyph_type: 2, spell_id: None, icon: None, name: None, tooltip: None },
    ]
}

/// Données d'une unité WoW (Joueur, Cible, Focus, PNJ, Monstre)
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct UnitData {
    pub guid: u64,
    pub name: String,
    pub class_name: String,
    pub class_id: u8,
    pub race_name: String,
    pub race_id: u8,
    pub level: u32,
    pub health: u32,
    pub max_health: u32,
    pub power: u32,
    pub max_power: u32,
    /// Mana de base du serveur (`UNIT_FIELD_BASE_MANA`), 0 si inconnue (TSK-791).
    #[serde(default)]
    pub base_mana: u32,
    /// Vie de base du serveur (`UNIT_FIELD_BASE_HEALTH`), 0 si inconnue (TSK-811).
    #[serde(default)]
    pub base_health: u32,
    pub power_type: u8, // 0 = Mana, 1 = Rage, 2 = Focus, 3 = Energy, 6 = Runic Power
    pub is_dead: bool,
    pub can_attack: bool,
    pub exists: bool,
    pub speed: f32,
    pub casting: Option<CastingInfo>,
    pub channeling: Option<CastingInfo>,
    /// TSK-541 : auras de l'unite, dans l'ordre des cases du serveur.
    #[serde(default)]
    pub auras: Vec<AuraLua>,
    /// TSK-714 : `UNIT_DYNAMIC_FLAGS` du serveur (0x04 tapee, 0x08 tapee par le joueur,
    /// 0x80 tapee par toute la liste de menace), 0 si inconnus.
    #[serde(default)]
    pub dynamic_flags: u32,
    /// TSK-727 : reaction de l'unite envers le joueur, 1 (hai) a 8 (exalte) comme `UnitReaction`,
    /// 0 si l'hote ne la connait pas (repli sur `can_attack`).
    #[serde(default)]
    pub reaction: u8,
    /// TSK-727 : faction (`Faction.dbc`) du gabarit de l'unite, 0 si inconnue : la reputation du
    /// joueur avec elle (`factions`) l'emporte sur la reaction du gabarit, comme le client.
    #[serde(default)]
    pub faction_id: u32,
    /// TSK-727 : `UNIT_FIELD_CHARMEDBY` non nul (charme, possession).
    #[serde(default)]
    pub charme: bool,
}

impl Default for UnitData {
    fn default() -> Self {
        Self {
            guid: 0,
            name: "Unknown".into(),
            class_name: "Warrior".into(),
            class_id: 1,
            race_name: "Human".into(),
            race_id: 1,
            level: 1,
            health: 100,
            max_health: 100,
            power: 100,
            max_power: 100,
            base_mana: 0,
            base_health: 0,
            power_type: 0,
            is_dead: false,
            can_attack: false,
            exists: false,
            speed: 7.0,
            casting: None,
            channeling: None,
            auras: Vec::new(),
            dynamic_flags: 0,
            reaction: 0,
            faction_id: 0,
            charme: false,
        }
    }
}

/// Métadonnées d'un sort dans le grimoire du joueur
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SpellData {
    pub id: u32,
    pub name: String,
    pub rank: String,
    pub icon: String,
    pub cost: u32,
    pub power_type: u8,
    pub cast_time_ms: u32,
    pub min_range: f32,
    pub max_range: f32,
    pub cooldown_duration: f32,
    pub cooldown_start_time: f32,
    pub is_usable: bool,
    pub is_current: bool,
}

/// TSK-813 C08 : exigences de forme d'un sort (`Spell.dbc` 3.3.5a : `Stances` colonne 12, `StancesNot`
/// colonne 14, `SPELL_ATTR0_NOT_SHAPESHIFT` 0x1_0000 de la colonne 4, `SPELL_ATTR2_NOT_NEED_SHAPESHIFT`
/// 0x8_0000 de la colonne 6).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExigenceDeForme {
    pub formes: u32,
    pub formes_interdites: u32,
    pub hors_forme: bool,
    pub forme_facultative: bool,
}

/// Raison d'un refus de forme, nommee comme l'erreur du serveur (`SpellCastResult`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusDeForme {
    /// `SPELL_FAILED_NOT_SHAPESHIFT` : interdit dans la forme actuelle.
    InterditEnForme,
    /// `SPELL_FAILED_ONLY_SHAPESHIFT` : demande une forme que le joueur n'a pas.
    FormeRequise,
}

impl ExigenceDeForme {
    /// AC `SpellInfo::CheckShapeshift` (3.3.5) pour la forme `forme` (0 : aucune) ; `posture` : la forme
    /// porte `SHAPESHIFT_FLAG_STANCE` (les sorts y sont traites comme hors forme).
    pub fn verifier(&self, forme: u8, posture: bool) -> Option<RefusDeForme> {
        let masque = if forme == 0 { 0 } else { 1u32 << (forme - 1) };
        if masque & self.formes_interdites != 0 {
            return Some(RefusDeForme::InterditEnForme);
        }
        if masque & self.formes != 0 {
            return None;
        }
        let comme_en_forme = forme != 0 && !posture;
        if comme_en_forme {
            if self.hors_forme {
                // `autoUnshift` : le client quitte la forme avant le sort (TSK-1067), il reste lancable.
                return None;
            }
            if self.formes != 0 {
                return Some(RefusDeForme::FormeRequise);
            }
        } else if !self.forme_facultative && self.formes != 0 {
            return Some(RefusDeForme::FormeRequise);
        }
        None
    }
}

impl LuaGameState {
    /// TSK-813 C08 : le sort est-il refuse dans la forme actuelle ? `None` : rien ne l'empeche (ou sort
    /// inconnu de la table). Un sort que le client lance apres avoir quitte la forme n'est pas refuse.
    pub fn refus_de_forme(&self, sort: u32) -> Option<RefusDeForme> {
        let exigence = self.exigences_de_forme.get(&sort)?;
        let forme = self.contexte_de_cout.forme;
        exigence.verifier(forme, self.formes_postures.contains(&forme))
    }

    /// TSK-1067 : `autoUnshift` du client : sort de forme active (a annuler avant) si `sort` y serait
    /// refuse par le serveur (AC `SpellInfo::CheckShapeshift` : forme hors posture, masque sans elle,
    /// `NOT_SHAPESHIFTED`).
    pub fn forme_a_quitter(&self, sort: u32) -> Option<u32> {
        let forme = self.contexte_de_cout.forme;
        if forme == 0 || self.formes_postures.contains(&forme) {
            return None;
        }
        let masque = *self.sorts_hors_forme.get(&sort)?;
        if masque & (1u32 << (forme - 1)) != 0 {
            return None;
        }
        self.formes_connues.iter().find(|f| f.forme == forme).map(|f| f.sort)
    }

    /// TSK-807 : ordre au familier. Le serveur ne renvoie aucun retour d'etat apres une commande ou
    /// une posture ; le client d'origine affiche donc lui-meme le nouvel etat des l'envoi.
    pub fn ordonner_au_familier(&mut self, bouton: u32) {
        match (bouton >> 24) as u8 {
            0x07 if (bouton & 0xFFFFFF) <= 2 => self.pet_commande = (bouton & 0xFF) as u8,
            0x06 if (bouton & 0xFFFFFF) <= 2 => self.pet_posture = (bouton & 0xFF) as u8,
            _ => {}
        }
        self.pending_pet_actions.push(bouton);
    }
}

impl Default for SpellData {
    fn default() -> Self {
        Self {
            id: 0,
            name: "Attack".into(),
            rank: "".into(),
            icon: "Spell_Nature_Lightning".into(),
            cost: 0,
            power_type: 0,
            cast_time_ms: 0,
            min_range: 0.0,
            max_range: 5.0,
            cooldown_duration: 0.0,
            cooldown_start_time: 0.0,
            is_usable: true,
            is_current: false,
        }
    }
}

/// Etape du dialogue avec un PNJ (TSK-544), telle que le serveur l'a
/// ouverte ; `Aucun` quand il est ferme.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum EtapeDialogue {
    #[default]
    Aucun,
    Menu,
    Detail,
    Progression,
    Recompense,
}

/// Une quete proposee ou en cours dans un menu de dialogue.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct QueteDuMenu {
    pub titre: String,
    pub niveau: i32,
    pub triviale: bool,
    pub repetable: bool,
    pub terminee: bool,
}

/// Un objet de quete : requis, recompense ou recompense au choix.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ObjetDeQuete {
    pub nom: String,
    pub icone: String,
    pub nombre: u32,
    pub qualite: i32,
}

/// Ce que `GossipFrame` et `QuestFrame` lisent du dialogue en cours.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DialogueLua {
    pub etape: EtapeDialogue,
    pub texte_pnj: String,
    /// (texte, type du client : `gossip`, `vendor`, `taxi`...)
    pub options: Vec<(String, String)>,
    pub quetes_proposees: Vec<QueteDuMenu>,
    pub quetes_en_cours: Vec<QueteDuMenu>,
    pub titre: String,
    pub texte: String,
    pub objectifs: String,
    pub groupe_suggere: u32,
    pub choix: Vec<ObjetDeQuete>,
    pub recompenses: Vec<ObjetDeQuete>,
    pub requis: Vec<ObjetDeQuete>,
    pub argent: u32,
    pub xp: u32,
    pub terminable: bool,
    /// TSK-1150 : identifiant de la quete affichee (detail, progression, recompense), 0 sinon (`GetQuestID`).
    #[serde(default)]
    pub quete: u32,
}

/// Un geste du joueur dans un dialogue, a envoyer par l'hote (TSK-544).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum IntentionDialogue {
    /// Indices 1.. dans l'ordre du menu.
    Option(u32),
    QueteProposee(u32),
    QueteEnCours(u32),
    Accepter,
    /// `CompleteQuest` : passer de la progression a la recompense.
    Terminer,
    /// `GetQuestReward(choix)` ; 0 sans choix.
    Recompense(u32),
    /// `CloseGossip` : ferme le menu de dialogue, pas une fenetre de quete.
    /// `GossipFrame` l'appelle dans son `OnHide`, donc aussi quand il se
    /// cache pour laisser place au detail d'une quete : fermer tout effacait
    /// ce detail s'il arrivait du serveur dans la meme image.
    FermerMenu,
    /// `DeclineQuest` / `CloseQuest` : ferme la fenetre de quete seulement.
    FermerQuete,
}

/// TSK-545 : cle interne de la banque dans `LuaGameState::bags`. Le
/// FrameXML la designe par `BANK_CONTAINER = -1` ; les sacs de banque gardent
/// leurs numeros du client (5 a 11).
pub const SAC_BANQUE: u32 = 100;
/// TSK-999 : classes d'objets (`ItemClass`) utiles aux gestes d'inventaire.
pub const CLASSE_CONTENEUR: u32 = 1;
pub const CLASSE_PROJECTILE: u32 = 6;
/// TSK-999 : les cadeaux emballes de 3.3.5 (`Gift`, `Wrapped Gift`...), qui s'ouvrent par `CMSG_OPEN_ITEM`.
pub const CADEAUX_EMBALLES: [u32; 6] = [5043, 5044, 17303, 17304, 17305, 21831];
pub fn est_un_cadeau(entree: u32) -> bool {
    CADEAUX_EMBALLES.contains(&entree)
}
/// TSK-999 : un papier cadeau se reconnait a son nom (anglais ou francais).
pub fn est_un_papier_cadeau(nom: &str) -> bool {
    let n = nom.to_ascii_lowercase();
    n.contains("wrapping paper") || n.contains("papier cadeau")
}

/// Cle interne d'un conteneur designe par le FrameXML.
/// TSK-994 suite 2 : classes d'objets soumises aux maitrises (`SMSG_SET_PROFICIENCY`).
pub const CLASSE_ARME: u32 = 2;
pub const CLASSE_ARMURE: u32 = 4;

/// TSK-994 suite 2 : l'objet demande une maitrise que le joueur n'a pas. Sans liste de maitrises
/// recue pour sa classe, rien n'est refuse (le serveur tranchera).
pub fn maitrise_manquante(s: &LuaGameState, entree: u32) -> bool {
    let Some(t) = s.item_templates.get(&entree) else { return false };
    if t.inventory_type == 0 || (t.class != CLASSE_ARME && t.class != CLASSE_ARMURE) {
        return false;
    }
    match s.competences_d_objets.get(&(t.class as u8)) {
        Some(masque) => masque & (1u32 << t.subclass.min(31)) == 0,
        None => false,
    }
}

pub fn cle_de_sac(bag: i32) -> u32 {
    if bag == -1 { SAC_BANQUE } else { bag.max(0) as u32 }
}

/// Un courrier de la boite (TSK-548), tel que `GetInboxHeaderInfo` le lit.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LettreLua {
    pub id: u32,
    pub modele: u32,
    pub expediteur: String,
    pub sujet: String,
    pub corps: String,
    pub argent: u32,
    pub contre_remboursement: u32,
    pub jours: f32,
    pub lue: bool,
    /// (nom, icone, nombre, qualite, guid bas de l'objet)
    pub objets: Vec<(String, String, u32, u32, u32)>,
}

/// Un geste du joueur a la boite aux lettres (TSK-548).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum IntentionCourrier {
    Lire { id: u32 },
    PrendreArgent { id: u32 },
    PrendreObjet { id: u32, objet: u32 },
    Supprimer { id: u32, modele: u32 },
    /// Pieces jointes : cases de sac (conteneur interne, case 1..).
    Envoyer { destinataire: String, sujet: String, corps: String, argent: u32, pieces: Vec<(u32, u32)>, contre_remboursement: u32 },
    /// TSK-548 : renvoie la lettre a son expediteur.
    Retourner { id: u32 },
    /// TSK-999 : `TakeInboxTextItem` -- le texte du courrier devient une lettre dans les sacs.
    CreerLettre { id: u32 },
    Fermer,
}

/// Une recette de metier telle que `TradeSkillFrame` la lit (TSK-547).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RecetteLua {
    pub sort: u32,
    pub objet: u32,
    pub nom: String,
    pub icone: String,
    /// `optimal`, `medium`, `easy`, `trivial`.
    pub difficulte: String,
    pub nombre_min: u32,
    pub nombre_max: u32,
    /// (nom, icone, requis, possede)
    pub composants: Vec<(String, String, u32, u32)>,
    /// Combien de fois on peut la fabriquer avec ce qu'on porte.
    pub fabricables: u32,
    /// Outils et lieu requis (forge, enclume, marteau...) et si le joueur les a : ce que rend
    /// `GetTradeSkillTools`, par paires.
    pub outils: Vec<(String, bool)>,
    /// Niveau requis de l'objet fabrique (filtre de niveau de la recherche, `~20` ou `10-20`).
    pub niveau: u32,
}

/// Filtres de `TradeSkillFrame` : « composants disponibles », recherche par nom ou par niveau.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FiltreMetier {
    pub fabricables_seuls: bool,
    pub nom: String,
    /// (min, max) ; (0, 0) : pas de filtre.
    pub niveau: (u32, u32),
}

impl FiltreMetier {
    pub fn garde(&self, r: &RecetteLua) -> bool {
        (!self.fabricables_seuls || r.fabricables > 0)
            && (self.nom.is_empty() || r.nom.to_lowercase().contains(&self.nom.to_lowercase()))
            && (self.niveau == (0, 0) || (self.niveau.0..=self.niveau.1).contains(&r.niveau))
    }
}

/// Metier ouvert (TSK-547).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MetierLua {
    pub nom: String,
    pub rang: u32,
    pub rang_max: u32,
    pub recettes: Vec<RecetteLua>,
}

/// Un geste du joueur dans la fenetre des metiers (TSK-547).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum IntentionMetier {
    /// Fabriquer `nombre` fois la recette (sort).
    Fabriquer { sort: u32, nombre: u32 },
    Arreter,
    Fermer,
}

/// Un article du marchand (TSK-546), tel que `GetMerchantItemInfo` le rend.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ArticleDeMarchand {
    pub emplacement: u32,
    pub entree: u32,
    pub nom: String,
    pub icone: String,
    /// Prix d'un lot, en cuivre.
    pub prix: u32,
    /// Taille du lot vendu.
    pub lot: u32,
    /// Stock restant, -1 si illimite.
    pub disponible: i32,
    pub cout_etendu: bool,
}

/// Un geste du joueur chez le marchand, a envoyer par l'hote (TSK-546).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum IntentionMarchand {
    /// Index 1.. dans la liste, nombre d'objets demandes.
    Acheter { index: u32, quantite: u32 },
    /// Vendre le contenu d'une case (conteneur interne, case 1..).
    Vendre { sac: u32, case: u32 },
    /// TSK-723 -- `BuybackItem(i)` : racheter la ligne 1.. de l'onglet Rachat.
    Racheter { index: u32 },
    Fermer,
    /// TSK-994 : `ContainerRefundItemPurchase(sac, case)` et demande d'infos de remboursement.
    Rembourser { sac: u32, case: u32 },
    DemanderRemboursement { sac: u32, case: u32 },
}

/// TSK-994 : remboursement possible d'un objet (`GetContainerItemPurchaseInfo`).
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct RemboursementLua {
    pub argent: u32,
    pub honneur: u32,
    pub arene: u32,
    pub objets: Vec<(u32, u32)>,
    pub secondes: u32,
}

/// Un geste du joueur a la banque, a envoyer par l'hote (TSK-545).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum IntentionBanque {
    /// `PurchaseSlot` : acheter le sac de banque suivant.
    AcheterSac,
    /// `CloseBankFrame`.
    Fermer,
}

/// Un objectif d'une quete du journal (`GetQuestLogLeaderBoard`, TSK-544).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ObjectifDuJournal {
    /// Texte deja compose, compteur compris (« Red Burlap Bandana: 3/8 »).
    pub texte: String,
    /// `monster`, `item`, `object` : le type que le client rend.
    pub genre: String,
    pub fini: bool,
}

/// Une quete du journal, telle que l'hote l'a composee a partir de
/// l'emplacement du serveur et de la fiche de la quete (TSK-544).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct QueteDuJournal {
    pub quest_id: u32,
    /// Emplacement 0..24 du journal du serveur (abandon).
    pub emplacement: u8,
    pub titre: String,
    pub niveau: i32,
    /// `zoneOrSort` : cle de l'en-tete sous lequel la quete se range.
    pub groupe: i32,
    pub entete: String,
    /// Zone racine de l'aire de la quete (vide pour une categorie), comparee
    /// a `GetRealZoneText` pour les quetes de la carte courante.
    pub zone: String,
    pub groupe_suggere: u32,
    pub terminee: bool,
    pub echouee: bool,
    pub description: String,
    pub objectifs: String,
    /// Texte montre une fois les objectifs remplis (`GetQuestLogCompletionText`).
    pub texte_de_fin: String,
    pub tableaux: Vec<ObjectifDuJournal>,
    pub recompenses: Vec<ObjetDeQuete>,
    pub choix: Vec<ObjetDeQuete>,
    pub argent: i32,
    pub xp: u32,
}

/// Une ligne du journal tel que `QuestLogFrame` le parcourt : en-tetes de
/// zone et quetes, celles d'un en-tete replie en moins.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LigneDuJournal {
    Entete { groupe: i32, index_de_quete: usize },
    Quete(usize),
}

/// Un geste du joueur dans le journal, a envoyer par l'hote (TSK-544).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum IntentionJournal {
    /// `AbandonQuest` sur la quete retenue par `SetAbandonQuest`.
    Abandonner { emplacement: u8, quest_id: u32 },
    /// TSK-744 : `QueryQuestsCompleted()` demande au serveur de renvoyer l'historique complet (0x500).
    InterrogerQuetesTerminees,
}

/// Une aura telle que `UnitAura` la rend (TSK-541).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AuraLua {
    pub spell_id: u32,
    pub nom: String,
    pub rang: String,
    pub icone: String,
    pub empilement: u32,
    /// `Magic`, `Curse`, `Disease`, `Poison`.
    pub dissipation: Option<String>,
    /// Secondes ; 0 pour une aura sans fin.
    pub duree: f64,
    /// Sur l'horloge de `GetTime` ; 0 pour une aura sans fin.
    pub expiration: f64,
    /// `player` quand le joueur l'a posee.
    pub lanceur: Option<String>,
    pub nefaste: bool,
}

/// TSK-755 : une ligne de `WorldMapArea.dbc`. `aire` vaut 0 pour la carte
/// d'un continent. Les bornes sont en coordonnees monde : `gauche`/`droite`
/// sur Y, `haut`/`bas` sur X.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CarteLua {
    /// Identifiant de la ligne `WorldMapArea` (cle de `WorldMapOverlay.MapAreaID`).
    pub id: u32,
    pub map_id: u32,
    pub aire: u32,
    pub fichier: String,
    pub nom: String,
    pub gauche: f32,
    pub droite: f32,
    pub haut: f32,
    pub bas: f32,
}

/// Une couche de detail de carte (`WorldMapOverlay.dbc`) : peinte par-dessus la carte de la zone
/// quand le joueur a explore l'une de ses aires.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OverlayLua {
    pub carte_id: u32,
    /// Chemin des tuiles, sans extension ni numero (`Interface\\WorldMap\\...`).
    pub texture: String,
    pub largeur: u32,
    pub hauteur: u32,
    pub dx: i32,
    pub dy: i32,
    /// `AreaTable.AreaBit` des aires qui la devoilent (0 : sans objet).
    pub bits: [u32; 4],
}

/// Zone du joueur (TSK-541) : `GetZoneText`, `GetSubZoneText`,
/// `GetZonePVPInfo`. `masque_faction` est le `FactionGroupMask` d'AreaTable
/// (2 Alliance, 4 Horde).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ZoneLua {
    /// TSK-755 : identifiant `AreaTable` de la zone racine (0 si inconnue).
    pub aire_racine: u32,
    pub zone: String,
    pub sous_zone: String,
    pub masque_faction: u32,
    pub sanctuaire: bool,
}

/// TSK-759 : un type de pistage du menu de la minicarte (`GetTrackingInfo`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TypePistage {
    /// Cle stable (ex. `"vendeur"`), celle que l'hote lit pour tracer les marques.
    pub cle: String,
    /// Nom du type ; `nom_global` (ex. `MINIMAP_TRACKING_BANKER`), si present dans le client,
    /// le remplace pour suivre la langue de l'interface.
    pub nom: String,
    pub nom_global: Option<String>,
    pub texture: String,
}

/// TSK-759 : pistage de la minicarte. Les types viennent de l'hote ; l'etat actif est tenu
/// ici (`SetTracking` / `GetTrackingInfo`).
#[derive(Debug, Clone, Default)]
pub struct PistageLua {
    pub types: Vec<TypePistage>,
    pub actifs: std::collections::BTreeSet<String>,
    /// Change depuis la derniere lecture de l'hote (`MINIMAP_UPDATE_TRACKING` a declencher).
    pub modifie: bool,
}

/// Une demande de la fenetre d'aide pour le serveur (TSK-660).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum IntentionTicket {
    Creer(String),
    MettreAJour(String),
    Supprimer,
    Demander,
    DemanderStatut,
    /// TSK-993 : `CMSG_GMRESPONSE_RESOLVE`, la reponse du MJ est lue et le ticket clos.
    Resoudre,
    /// TSK-993 suite 2 : `CMSG_GMSURVEY_SUBMIT`, l'enquete de satisfaction remplie.
    Enquete { enquete: u32, reponses: Vec<(u32, u8, String)>, commentaire: String },
}

/// TSK-995 : gestes du joueur pour le serveur (`AcceptLevelGrant`, `GrantLevel`, cabrage de monture).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum IntentionJoueur {
    AccepterNiveau(u64),
    /// Offrir un niveau a la cible courante.
    OffrirNiveau,
    CabrerLaMonture,
}

/// TSK-993 : gestes du tutoriel pour le serveur (`FlagTutorial`, `ClearTutorials`, `ResetTutorials`).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum IntentionTutoriel {
    Voir(u32),
    Effacer,
    Remettre,
}

/// TSK-807 : un familier de l'ecurie du chasseur.
#[derive(Debug, Clone, PartialEq)]
pub struct FamilierEcurie {
    pub numero: u32,
    pub creature: u32,
    pub niveau: u32,
    pub nom: String,
}

/// TSK-839 : descriptions de sorts avec leurs jetons remplaces (`Spell.dbc`), publiees une fois par l'hote
/// (le Lua les lit pour les infobulles d'auras, de talents et de sorts).
static DESCRIPTIONS_DE_SORTS: std::sync::OnceLock<HashMap<u32, String>> = std::sync::OnceLock::new();

pub fn publier_les_descriptions(table: HashMap<u32, String>) {
    let _ = DESCRIPTIONS_DE_SORTS.set(table);
}

pub fn description_du_sort(id: u32) -> Option<&'static str> {
    DESCRIPTIONS_DE_SORTS.get().and_then(|t| t.get(&id)).map(String::as_str)
}

/// TSK-807 : caracteristiques du familier (`UnitStat('pet', i)`, `UnitArmor('pet')`...).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FeuilleFamilier {
    pub caracteristiques: [u32; 5],
    pub armure: u32,
    pub puissance: u32,
}

/// TSK-807 : une famille de creature (`CreatureFamily.dbc`) : nom, icone, regimes, arbre de talents.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FamilleCreature {
    pub nom: String,
    pub icone: String,
    /// Masque `PetFoodMask` : bit n = regime n+1 (viande, poisson, fromage, pain, champignon, fruit,
    /// viande crue, poisson cru).
    pub regime: u32,
    /// `PetTalentType` : 0 Ferocite, 1 Tenacite, 2 Ruse.
    pub talent: i32,
}

impl FamilleCreature {
    const REGIMES: [&'static str; 8] = ["Meat", "Fish", "Cheese", "Bread", "Fungus", "Fruit", "Raw Meat", "Raw Fish"];

    pub fn regimes(&self) -> Vec<&'static str> {
        Self::REGIMES.iter().enumerate().filter(|(i, _)| self.regime & (1 << i) != 0).map(|(_, n)| *n).collect()
    }

    pub fn arbre(&self) -> Option<&'static str> {
        match self.talent {
            0 => Some("Ferocity"),
            1 => Some("Tenacity"),
            2 => Some("Cunning"),
            _ => None,
        }
    }
}

/// Geste de l'ecurie, a envoyer par l'hote (`CMSG_STABLE_*`).
#[derive(Debug, Clone, PartialEq)]
pub enum IntentionEcurie {
    Lister,
    MettreEnEcurie,
    Rappeler(u32),
    Echanger(u32),
    AcheterEmplacement,
    Abandonner,
    Renommer(String),
}

/// L'ecurie telle que le dernier `MSG_LIST_STABLED_PETS` l'a decrite. Indice 0 = familier actif,
/// 1..=4 = emplacements (le serveur ne donne pas l'indice : ils sont poses dans l'ordre recu).
#[derive(Debug, Clone, PartialEq)]
pub struct EcurieLua {
    pub maitre: u64,
    pub emplacements: u8,
    pub actif: Option<FamilierEcurie>,
    pub en_ecurie: Vec<FamilierEcurie>,
    /// Familier selectionne (`GetSelectedStablePet`), -1 si aucun.
    pub selection: i32,
    /// Familier tenu au curseur (`PickupStablePet`).
    pub curseur: Option<i32>,
}

impl EcurieLua {
    pub const MAX_EMPLACEMENTS: u8 = 4;

    pub fn familier(&self, i: i32) -> Option<&FamilierEcurie> {
        match i {
            0 => self.actif.as_ref(),
            1..=4 => self.en_ecurie.get(i as usize - 1),
            _ => None,
        }
    }

    /// Prix du prochain emplacement (`StableSlotPrices`), 0 quand tous sont achetes.
    pub fn prix_du_suivant(&self) -> u32 {
        quest3d_net_prix(self.emplacements)
    }

    /// `ClickStablePet(i)` : avec un familier au curseur, le depose (echange ou mise en ecurie) ;
    /// sinon selectionne. Rend (selection changee, ordre a envoyer).
    pub fn cliquer(&mut self, i: i32) -> (bool, Option<IntentionEcurie>) {
        if !(0..=4).contains(&i) || (i >= 1 && i > self.emplacements as i32) {
            return (false, None);
        }
        if let Some(source) = self.curseur.take() {
            let ordre = match (source, i) {
                // Familier actif depose dans un emplacement : vide -> mise en ecurie ; occupe -> echange.
                (0, d) if d >= 1 => match self.familier(d) {
                    Some(f) => Some(IntentionEcurie::Echanger(f.numero)),
                    None => Some(IntentionEcurie::MettreEnEcurie),
                },
                // Familier en ecurie depose sur l'actif : echange, ou rappel s'il n'y a pas d'actif.
                (s, 0) if s >= 1 => self.familier(s).map(|f| {
                    if self.actif.is_some() { IntentionEcurie::Echanger(f.numero) } else { IntentionEcurie::Rappeler(f.numero) }
                }),
                _ => None,
            };
            return (false, ordre);
        }
        self.selection = i;
        (self.familier(i).is_some(), None)
    }

    pub fn ramasser(&mut self, i: i32) {
        if self.familier(i).is_some() {
            self.curseur = Some(i);
        }
    }
}

fn quest3d_net_prix(emplacements: u8) -> u32 {
    // `StableSlotPrices.dbc` du serveur : 5 pa, 5 po, 50 po, 150 po (en cuivre).
    [500u32, 50_000, 500_000, 1_500_000].get(emplacements as usize).copied().unwrap_or(0)
}

/// Un ami, tel que `GetFriendInfo` le rend (TSK-658).
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct AmiLua {
    pub guid: u64,
    pub nom: String,
    pub niveau: u32,
    /// Nom de classe localise, vide hors ligne.
    pub classe: String,
    /// Nom de zone, vide hors ligne.
    pub zone: String,
    pub en_ligne: bool,
    /// « <AFK> », « <DND> » ou vide.
    pub statut: String,
    pub note: String,
}

/// Une ligne de la recherche « Qui ».
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct JoueurQuiLua {
    pub nom: String,
    pub guilde: String,
    pub niveau: u32,
    pub race: String,
    pub classe: String,
    pub zone: String,
    /// Jeton de classe (`WARRIOR`...), pour la couleur.
    pub jeton_classe: String,
}

/// Une demande du `FriendsFrame` pour le serveur.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum IntentionSociale {
    DemanderContacts,
    AjouterAmi(String),
    RetirerAmi(u64),
    AjouterIgnore(String),
    RetirerIgnore(u64),
    Qui(String),
    /// TSK-984 lot S : `/whois` (reserve aux MJ sur un serveur reel).
    Whois(String),
    /// TSK-658 : note d'un ami (GUID du contact, texte).
    NoteAmi(u64, String),
    /// TSK-788 : sauvegardes d'instance et difficulte (valeurs du serveur, de 0).
    DemanderSauvegardes,
    ReinitialiserInstances,
    DifficulteDonjon(u32),
    DifficulteRaid(u32),
    /// TSK-939 : `RespondInstanceLock(accepte)`.
    RepondreVerrou(bool),
    /// TSK-779 : commandes de groupe, de temps de jeu et de jet de des.
    InviterGroupe(String),
    ExclureGroupe(String),
    /// TSK-999 : `UninviteUnit(nom, motif)` -- exclusion par GUID avec motif (`CMSG_GROUP_UNINVITE_GUID`).
    ExclureAvecMotif { nom: String, motif: String },
    /// TSK-999 : `LeaveParty()` sans groupe forme -- annule l'invitation en cours (`CMSG_GROUP_CANCEL`).
    AnnulerInvitation,
    /// TSK-999 : `SwapRaidSubgroup(i, j)` -- les deux membres echangent de sous-groupe.
    EchangerSousGroupes(String, String),
    QuitterGroupe,
    ChefDeGroupe(String),
    /// Methode de butin (`group`, `freeforall`, `master`, `roundrobin`,
    /// `needbeforegreed`) et nom du maitre du butin, le cas echeant.
    ModeButin { methode: String, maitre: Option<String> },
    SeuilButin(u32),
    /// Raid : conversion du groupe, deplacement dans un sous-groupe (0 a 7), assistant.
    ConvertirEnRaid,
    SousGroupe { nom: String, groupe: u8 },
    Assistant { nom: String, actif: bool },
    /// Marque de raid : symbole serveur (0 a 7), cible (0 pour retirer la marque).
    MarqueDeRaid { symbole: u8, guid: u64 },
    /// TSK-938 : verification de disponibilite, affectation tank / assist, maitre du butin.
    LancerDisponibilite,
    RepondreDisponibilite(bool),
    Affectation { role: u8, guid: u64, actif: bool },
    DonnerLeButin { emplacement: u8, candidat: u64 },
    /// Propose la quete (numero) au groupe ; accepte la quete proposee par un membre.
    PartagerQuete(u32),
    ConfirmerQuete(u32),
    /// `ConfirmSummon` (true) ou `CancelSummon` (false) : repond a l'invocation en attente.
    RepondreInvocation { invocateur: u64, accepte: bool },
    AccepterGroupe,
    RefuserGroupe,
    TempsJoue,
    Jet { min: u32, max: u32 },
}

/// Un onglet du grimoire : General, puis une ligne de competence de classe.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct OngletGrimoire {
    pub nom: String,
    pub icone: String,
    /// Sorts de l'onglet, au rang le plus haut connu, dans l'ordre d'affichage.
    pub sorts: Vec<u32>,
}

/// `SPELLMOD_COST` (AC `SpellDefines.h:90`).
pub const SPELLMOD_COUT: u8 = 14;

/// Ressource « vie » dans `SortDuGrimoire::ressource` : `PowerType` -2 de `Spell.dbc`,
/// lu comme `u32` puis tronqué à `u8` (TSK-811).
pub const RESSOURCE_VIE: u8 = 254;

/// Tout ce qui, côté serveur, change le coût d'un sort au-delà de `Spell.dbc` (AC
/// `SpellInfo::CalcPowerCost`, TSK-811). Alimenté par les champs privés du joueur et par
/// `SMSG_SET_FLAT/PCT_SPELL_MODIFIER`.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ContexteDeCout {
    /// `UNIT_FIELD_POWER_COST_MODIFIER`, par indice d'école (0 physique … 6 arcane).
    pub plat_par_ecole: [i32; 7],
    /// `UNIT_FIELD_POWER_COST_MULTIPLIER` : le coût est multiplié par `1 + valeur`.
    pub pct_par_ecole: [f32; 7],
    /// Talents : (opération, bit de famille) -> total cumulé plat. L'opération est un
    /// `SpellModOp` : 14 coût, 10 temps d'incantation, 5 portée…
    pub talents_plat: HashMap<(u8, u8), i32>,
    /// Talents : (opération, bit de famille) -> total cumulé en pourcentage.
    pub talents_pct: HashMap<(u8, u8), i32>,
    /// Vitesse de l'arme en main droite, en ms (`UNIT_FIELD_BASEATTACKTIME`), 0 si inconnue.
    /// La vitesse propre à une forme de métamorphose n'est pas lue.
    pub vitesse_arme_ms: u32,
    /// Forme de métamorphose du joueur (`SpellShapeshiftForm.dbc`), 0 si aucune (TSK-812).
    pub forme: u8,
}

impl ContexteDeCout {
    /// Retient (ou retire, si `valeur` vaut 0) le total d'un bit de famille.
    pub fn enregistrer_talent(&mut self, plat: bool, op: u8, bit: u8, valeur: i32) {
        let table = if plat { &mut self.talents_plat } else { &mut self.talents_pct };
        if valeur == 0 {
            table.remove(&(op, bit));
        } else {
            table.insert((op, bit), valeur);
        }
    }
}

/// Ce que le grimoire montre d'un sort.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct SortDuGrimoire {
    pub nom: String,
    /// « Rank 3 », « Passive », ou vide.
    pub rang: String,
    pub icone: String,
    pub passif: bool,
    /// Coût flat, type de ressource (`PowerType` : 0 mana, 1 rage, 3 énergie…),
    /// temps d'incantation en ms et portée (min, max) en mètres, tels que
    /// `Spell.dbc` les donne ; 0 quand la table n'en a pas (TSK-791).
    pub cout: u32,
    /// Coût en pourcentage de la mana de base quand il n'y a pas de coût fixe.
    pub cout_pourcent: u32,
    pub ressource: u8,
    pub incantation_ms: u32,
    pub portee_min: f32,
    pub portee_max: f32,
    /// Masque d'école (`SchoolMask`, 1 physique, 2 sacré, 4 feu…), choisit le modificateur
    /// de coût par école (TSK-811).
    pub ecole: u8,
    /// Masque de famille de sorts (`SpellFamilyFlags`, 96 bits), pour les talents (TSK-811).
    pub famille: [u32; 3],
    /// Le sort draine toute la ressource (`SPELL_ATTR1_USE_ALL_MANA`) : Imposition des mains.
    pub tout_le_mana: bool,
    /// Le coût grandit avec la vitesse d'arme (`SPELL_ATTR4_WEAPON_SPEED_COST_SCALING`).
    pub vitesse_d_arme: bool,
    /// `SpellFamilyName` (famille de classe : 3 mage, 4 guerrier…), pour ne laisser agir sur
    /// un sort que les talents de sa famille, comme `SpellInfo::IsAffected` (TSK-812).
    pub famille_nom: u32,
    /// TSK-513 : description de `Spell.dbc`, jetons remplaces et modificateurs de talents du joueur
    /// (`SPELLMOD_ALL_EFFECTS`, `SPELLMOD_EFFECT1..3`, `SPELLMOD_DURATION`) appliques ; vide sans table.
    #[serde(default)]
    pub description: String,
}

/// Une forme que le joueur sait prendre, dans l'ordre du grimoire (TSK-813).
#[derive(Debug, Clone, Default)]
pub struct FormeConnue {
    pub sort: u32,
    /// Numéro de `SpellShapeshiftForm.dbc`.
    pub forme: u8,
    pub nom: String,
    pub icone: String,
}

/// Slot d'action dans la barre d'action (1-120)
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ActionSlotData {
    pub slot: u32,
    pub action_type: String, // "spell", "item", "macro"
    pub id: u32,
    pub name: String,
    pub texture: String,
    pub cooldown_start: f32,
    pub cooldown_duration: f32,
    pub is_usable: bool,
    pub is_in_range: bool,
    /// Pas de portee a verifier (pas de cible, sort sur soi, objet, case vide) :
    /// `IsActionInRange` rend alors nil et le bouton n'affiche aucun indicateur.
    #[serde(default)]
    pub sans_portee: bool,
}

/// Données d'un objet d'inventaire
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ItemData {
    pub id: u32,
    pub name: String,
    pub icon: String,
    pub quality: u32,
    pub count: u32,
    pub is_locked: bool,
    /// TSK-632 -- de quoi ecrire une infobulle. `None` partout tant que la
    /// reponse du serveur n'est pas arrivee : l'infobulle montre alors le nom
    /// seul, plutot que des zeros inventes.
    #[serde(default)]
    pub item_level: Option<u32>,
    #[serde(default)]
    pub required_level: Option<u32>,
    /// Durabilite courante et maximale de *cet* exemplaire.
    #[serde(default)]
    pub durability: Option<(u32, u32)>,
    /// Paires (type de caracteristique, valeur), telles qu'envoyees.
    #[serde(default)]
    pub stats: Vec<(u32, i32)>,
}

/// TSK-632 -- le modele d'un objet, tel que
/// `SMSG_ITEM_QUERY_SINGLE_RESPONSE` le decrit. `None` veut dire « le
/// serveur ne l'a pas envoye », pas « zero ».
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ItemTemplate {
    pub name: String,
    pub quality: u32,
    pub class: u32,
    pub subclass: u32,
    pub inventory_type: u32,
    pub icon: String,
    pub item_level: Option<u32>,
    pub required_level: Option<u32>,
    pub max_durability: Option<u32>,
    pub stats: Vec<(u32, i32)>,
    /// TSK-750 : armure, degats (min, max) et delai en ms, tels que le serveur les decrit.
    #[serde(default)]
    pub armor: Option<i32>,
    #[serde(default)]
    pub damage: Option<(f32, f32)>,
    #[serde(default)]
    pub delay_ms: Option<u32>,
    /// TSK-781 : sort a l'utilisation de l'objet (0 : aucun) ; sa recharge est celle de l'objet.
    #[serde(default)]
    pub use_spell: u32,
    /// TSK-955 : couleur de chaque chasse (1 meta, 2 rouge, 4 jaune, 8 bleue ; 0 sans) et `GemProperties.dbc`.
    #[serde(default)]
    pub socket_colors: [u32; 3],
    #[serde(default)]
    pub gem_properties: u32,
    /// TSK-750 : ce que l'infobulle d'origine ecrit en plus. `liaison` : `Bonding` (1 ramasse,
    /// 2 equipe, 3 utilise, 4 quete) ; `drapeaux` : `Flags` du modele (0x0800_0000 lie au compte).
    #[serde(default)]
    pub liaison: Option<u32>,
    #[serde(default)]
    pub drapeaux: u32,
    /// Masque des classes autorisees, `None` ou toutes les classes : pas de ligne « Classes : ».
    #[serde(default)]
    pub classes: Option<u32>,
    /// `MaxCount` (1 = « Unique »).
    #[serde(default)]
    pub nombre_max: Option<u32>,
    /// Resistances sacre, feu, nature, givre, ombre, arcanes.
    #[serde(default)]
    pub resistances: [i32; 6],
    #[serde(default)]
    pub blocage: Option<u32>,
    #[serde(default)]
    pub description: String,
    /// Nom de la sous-classe tel que `ItemSubClass.dbc` le donne (« Sword », « Plate »).
    #[serde(default)]
    pub nom_de_sous_classe: Option<String>,
    /// Effets de l'objet : (declencheur, texte du sort). Declencheur 0 utilise, 1 equipe, 2 chance
    /// au toucher (`ItemSpelltriggerType`) ; texte = description de `Spell.dbc`, jetons remplaces.
    #[serde(default)]
    pub effets: Vec<(u32, String)>,
}

/// Données d'un royaume WoW (GlueXML / RealmList)
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct RealmData {
    pub name: String,
    pub num_characters: u32,
    pub invalid: bool,
    pub realm_type: u32, // 1 = Normal, 4 = PvP, 6 = RP, 8 = RPPvP
    pub load: u32,       // 0 = Low, 1 = Medium, 2 = High, 3 = Full
    pub locked: bool,
    pub major: u32,
    pub minor: u32,
    pub revision: u32,
    pub build: u32,
}

/// Données d'un personnage de la liste de sélection (GlueXML / CharacterSelect)
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct CharacterSelectData {
    pub name: String,
    pub race: String,
    pub class: String,
    pub level: u32,
    pub zone: String,
    pub sex: u8, // 0 = Male, 1 = Female
    pub ghost: bool,
    pub pvp: bool,
    pub flags: u32,
    pub force_name_change: bool,
    /// TSK-998 : services payants disponibles (personnalisation, changement de race, de faction).
    pub pcc: bool,
    pub prc: bool,
    pub pfc: bool,
    /// TSK-1031 : identifiants `ChrRaces` et `ChrClasses`, pour le decor d'origine (`GetSelectBackgroundModel`).
    #[serde(default)]
    pub race_id: u8,
    #[serde(default)]
    pub class_id: u8,
    /// TSK-1283 : GUID du personnage (15e valeur de `GetCharacterInfo` en 4.4).
    #[serde(default)]
    pub guid: u64,
}

/// État de création de personnage (GlueXML / CharacterCreate)
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct CharacterCreateState {
    pub selected_race: u8,
    pub selected_class: u8,
    pub selected_sex: u8,
    pub skin_color: u8,
    pub face_type: u8,
    pub hair_style: u8,
    pub hair_color: u8,
    pub facial_hair: u8,
    pub facing: f32,
}

/// Fiche de personnage : les champs d'unité que le serveur envoie déjà
/// (TSK-542 étape 3, palier A).
///
/// `resistances[0]` est l'armure, les indices 1 à 6 les six écoles magiques :
/// c'est la convention de `UNIT_FIELD_RESISTANCES` telle que le serveur
/// l'émet, et celle que WoWee suit dans `lua_unit_api.cpp`. La ranger
/// autrement obligerait à décaler de part et d'autre du pont.
///
/// Ne porte que ce qui arrive réellement du réseau. Les notes de combat
/// (critique, esquive, parade, les vingt-cinq `CR_*`) viennent de champs
/// `PLAYER_*` que `update_object.rs` ne lit pas encore : les inventer ici
/// afficherait des chiffres faux avec l'aplomb des vrais.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PlayerSheet {
    /// Force, Agilité, Endurance, Intelligence, Esprit (`UNIT_FIELD_STAT0..4`).
    pub stats: [u32; 5],
    /// Armure en 0, résistances des six écoles en 1 à 6.
    pub resistances: [u32; 7],
    pub attack_power: u32,
    pub ranged_attack_power: u32,
    /// `UnitSex` : 1 = neutre, 2 = masculin, 3 = féminin. Le champ réseau
    /// (`BYTES_0`) compte à partir de 0, d'où la conversion au pont.
    pub gender: u8,
    /// Palier B -- les statistiques de combat, telles que le serveur les
    /// envoie. Aucune n'est recalculée ici : le client d'origine ne le fait pas
    /// non plus pour celles-là.
    pub crit_percentage: f32,
    pub ranged_crit_percentage: f32,
    /// Une par école ; l'index 0 est le physique, comme côté réseau. Les
    /// appels du FrameXML comptent à partir de 1, la conversion se fait au pont.
    pub spell_crit_percentage: [f32; 7],
    pub dodge_percentage: f32,
    pub parry_percentage: f32,
    pub block_percentage: f32,
    /// En points d'expertise ; le pourcent en vaut le quart.
    pub expertise: u32,
    pub offhand_expertise: u32,
    /// Les 25 cotes de combat, indexées à partir de 0 ici et à partir de 1
    /// dans le FrameXML (`CR_WEAPON_SKILL = 1`).
    pub combat_ratings: [u32; 25],
    pub spell_damage_done: [u32; 7],
    /// TSK-839 : malus de degats par ecole (negatifs) et multiplicateur (`PLAYER_FIELD_MOD_DAMAGE_DONE_NEG`
    /// / `_PCT`) ; un multiplicateur nul veut dire « jamais recu » et vaut 1 au pont.
    #[serde(default)]
    pub damage_done_neg: [i32; 7],
    #[serde(default)]
    pub damage_done_pct: [f32; 7],
    /// TSK-619 : `PLAYER_SHIELD_BLOCK` et penetration des sorts (`-PLAYER_FIELD_MOD_TARGET_RESISTANCE`).
    #[serde(default)]
    pub shield_block: u32,
    #[serde(default)]
    pub spell_penetration: i32,
    /// TSK-619 : competence de defense (valeur, bonus de competence), `None` si le serveur ne l'a pas
    /// encore envoyee ; le bonus de cote de defense s'y ajoute au pont.
    #[serde(default)]
    pub defense: Option<(u32, i32)>,
    pub spell_healing_done: u32,
    /// TSK-1408 : maitrise (pourcentage) et niveau d'objet moyen `[ensemble, equipe]` (Cata).
    #[serde(default)]
    pub mastery: f32,
    #[serde(default)]
    pub average_item_level: [f32; 2],
    /// Vitesse d'arme en millisecondes, `[main, off-hand]`. Zero ne peut pas
    /// etre une vraie vitesse : il signe un champ jamais recu, et les ponts
    /// s'en servent pour distinguer l'absence du zero.
    pub base_attack_time: [u32; 2],
    pub ranged_attack_time: u32,
    /// Degats d'arme deja modifies par le serveur (arme + puissance).
    pub min_damage: f32,
    pub max_damage: f32,
    pub min_offhand_damage: f32,
    pub max_offhand_damage: f32,
    pub min_ranged_damage: f32,
    pub max_ranged_damage: f32,
    /// Mana regenere par seconde hors combat, puis en incantation.
    pub mana_regen: f32,
    pub mana_regen_interrupted: f32,
    /// Le serveur envoie une vitesse de main gauche (2000 ms) meme sans arme
    /// a gauche. `PaperDollFrame_SetAttackSpeed` ne teste que la presence
    /// d'une vitesse : la repondre toujours affiche une ligne a deux armes
    /// pour tout le monde. C'est l'emplacement equipe qui tranche.
    pub has_offhand: bool,
}

/// TSK-619 -- `gtCombatRatings.dbc`, reduite a ce qu'il faut pour convertir :
/// la cote a depenser pour valoir un point de pourcentage, par cote et par
/// niveau.
///
/// La table est un tableau plat de 32 cotes x 100 niveaux, indexe par
/// `cote * NIVEAUX + niveau - 1`. Les cotes comptent a partir de 0 ici, comme
/// le fichier ; le FrameXML compte a partir de 1 (`CR_WEAPON_SKILL = 1`) et la
/// conversion se fait au pont, comme pour les autres champs de la fiche.
#[derive(Debug, Clone, PartialEq)]
pub struct CombatRatingRatios {
    ratios: Vec<f32>,
}

impl CombatRatingRatios {
    /// Niveaux couverts par le fichier. Ce n'est pas le niveau maximum du jeu
    /// (80) : la table en porte cent, dont vingt que personne n'atteint.
    pub const NIVEAUX: usize = 100;
    /// Cotes couvertes par le fichier.
    pub const COTES: usize = 32;

    /// Refuse une table dont la forme n'est pas celle attendue plutot que de
    /// la lire de travers : une table mal decoupee rendrait des pourcentages
    /// plausibles et faux, ce qui est pire que pas de table du tout.
    pub fn depuis_valeurs(ratios: Vec<f32>) -> Result<Self, String> {
        let attendu = Self::COTES * Self::NIVEAUX;
        if ratios.len() != attendu {
            return Err(format!(
                "gtCombatRatings.dbc : {} valeurs lues, {attendu} attendues ({} cotes x {} niveaux)",
                ratios.len(),
                Self::COTES,
                Self::NIVEAUX
            ));
        }
        Ok(Self { ratios })
    }

    /// Cote a depenser pour un point de pourcentage. `cote` compte a partir de
    /// 1, comme dans le FrameXML. `None` signale une cote ou un niveau hors
    /// table -- pas un ratio nul.
    pub fn ratio(&self, cote: u32, niveau: u32) -> Option<f32> {
        if cote == 0 || cote as usize > Self::COTES || niveau == 0 {
            return None;
        }
        let niveau = (niveau as usize).min(Self::NIVEAUX);
        self.ratios
            .get((cote as usize - 1) * Self::NIVEAUX + niveau - 1)
            .copied()
    }

    /// Pourcentage rendu par `valeur` points de cote. Un ratio nul ou negatif
    /// ne peut pas etre divise : la table le porte pour les cotes qui ne se
    /// convertissent pas, et zero pourcent est alors la bonne reponse.
    pub fn bonus(&self, cote: u32, niveau: u32, valeur: u32) -> Option<f32> {
        let ratio = self.ratio(cote, niveau)?;
        if ratio <= 0.0 {
            return Some(0.0);
        }
        Some(valeur as f32 / ratio)
    }
}

/// État global injecté par le client de jeu vers le runtime Lua
#[derive(Debug, Clone)]
#[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
pub struct LuaGameState {
    pub player: UnitData,
    /// TSK-542 -- ce que la fiche de personnage affiche du joueur.
    pub player_sheet: PlayerSheet,
    /// TSK-619 -- la table de conversion cote -> pourcentage, quand le client
    /// a su la lire. `None` veut dire « pas de table », ce qui n'est pas la
    /// meme chose qu'une cote nulle : l'un est une donnee absente, l'autre une
    /// mesure. Les ponts qui convertissent gardent la distinction.
    pub combat_rating_ratios: Option<Arc<CombatRatingRatios>>,
    /// TSK-619 : tables `gtChanceTo*Crit*` et `gtOCTClassCombatRatingScalar`, `None` sans client.
    pub tables_de_conversion: Option<Arc<crate::conversions::TablesDeConversion>>,
    /// TSK-589 : l'objet sac porte dans chaque emplacement de sac (cle : conteneur 1..4, 5..11).
    pub sacs_portes: HashMap<u32, ItemData>,
    /// TSK-813 C08 : ce que chaque sort connu exige de la forme (`Stances`, `StancesNot`, attributs).
    pub exigences_de_forme: HashMap<u32, ExigenceDeForme>,
    pub target: Option<UnitData>,
    pub focus: Option<UnitData>,
    pub pet: Option<UnitData>,
    /// TSK-807 : barre d'actions du familier (`SMSG_PET_SPELLS`), boutons bruts `id | type << 24`.
    pub pet_boutons: [u32; 10],
    /// Recharges des sorts du familier : sort -> (debut en `GetTime()`, duree en secondes).
    pub pet_recharges: HashMap<u32, (f64, f64)>,
    /// Experience `(actuelle, prochain niveau)` et feuille de caracteristiques du familier, telles que le serveur les donne.
    pub pet_xp: Option<(u32, u32)>,
    /// Vitesses imposees par le serveur (m/s), indexees comme `TypeVitesse` : joueur et familier.
    pub vitesses_joueur: [Option<f32>; 9],
    pub vitesses_familier: [Option<f32>; 9],
    pub pet_feuille: Option<FeuilleFamilier>,
    pub pet_barre: bool,
    /// Posture (0 passif, 1 defensif, 2 agressif) et etat de commande (0 rester, 1 suivre, 2 attaquer) du serveur.
    pub pet_posture: u8,
    /// Bonheur du familier de chasseur (1 mecontent, 2 content, 3 heureux), 0 si inconnu.
    pub pet_bonheur: u8,
    pub pet_commande: u8,
    /// Ordres du Lua au familier : bouton brut `id | type << 24`, envoye par l'hote en `CMSG_PET_ACTION`.
    pub pending_pet_actions: Vec<u32>,
    /// TSK-807 : ecurie ouverte (`None` = fermee) et gestes en attente d'envoi.
    pub ecurie: Option<EcurieLua>,
    pub pending_ecurie: Vec<IntentionEcurie>,
    /// Maitre dont la liste doit etre redemandee (apres un resultat d'ordre).
    pub pending_ecurie_maitre_a_relister: Option<u64>,
    /// `TogglePetAutocast` : (sort, nouvel etat), envoye en `CMSG_PET_SPELL_AUTOCAST`.
    pub pending_pet_autocast: Vec<(u32, bool)>,
    /// TSK-997 : case de la barre du familier en main (`PickupPetAction`), paires `(position, bouton)` a
    /// envoyer (`CMSG_PET_SET_ACTION`), arret d'attaque demande, totems a detruire (emplacements 0..3),
    /// refus de butin et son envoi en attente.
    pub pet_action_en_main: Option<(usize, u32)>,
    /// TSK-997 suite : le grimoire du familier (`SMSG_PET_SPELLS`), livre `pet` de `PickupSpell`.
    pub pet_sorts: Vec<u32>,
    pub pending_pet_set_actions: Vec<(u32, u32)>,
    pub pet_stop_attack: bool,
    pub totems_a_detruire: Vec<u8>,
    pub refus_de_butin: bool,
    pub refus_de_butin_a_envoyer: Option<bool>,
    /// TSK-544 -- le PNJ du dialogue ouvert, que `GossipFrame` lit sous
    /// l'unite `npc` et `QuestFrame` sous `questnpc`.
    pub interlocuteur: Option<UnitData>,
    pub units_by_guid: HashMap<u64, UnitData>,
    /// TSK-779 : les membres du groupe hors le joueur local, dans l'ordre du
    /// serveur (`party1`, `party2`…), tels que `SMSG_GROUP_LIST` les liste.
    /// Les points de vie viennent de l'entite distante quand elle est connue.
    pub groupe: Vec<UnitData>,
    pub groupe_en_ligne: Vec<bool>,
    /// Role de chaque membre (bits du serveur : 2 tank, 4 soigneur, 8 degats) et du joueur local.
    pub groupe_roles: Vec<u8>,
    pub role_local: u8,
    /// Raid (TSK-787) : type du groupe (bit 2 = raid), sous-groupe et drapeaux de chaque membre
    /// (1 assistant, 2 tank principal, 4 assistant principal) et du joueur local.
    pub type_de_groupe: u8,
    pub groupe_sous: Vec<u8>,
    pub groupe_drapeaux: Vec<u8>,
    pub sous_groupe_local: u8,
    pub drapeaux_locaux: u8,
    /// Numero de la quete qu'un membre vient de proposer (0 si aucune), repris par `ConfirmAcceptQuest`.
    pub quete_proposee: u32,
    /// Invocation en attente (`SMSG_SUMMON_REQUEST`) : (invocateur, nom, zone, instant de reception en s, delai en s).
    pub invocation_proposee: Option<(u64, String, String, f64, f64)>,
    pub chef_du_groupe: u64,
    /// TSK-938 : verification de disponibilite en cours : (initiateur, instant de debut en s
    /// depuis l'epoque, reponses par GUID). `None` hors verification.
    pub disponibilite: Option<(u64, f64, HashMap<u64, bool>)>,
    /// TSK-938 : joueurs auxquels le maitre du butin peut donner (`SMSG_LOOT_MASTER_LIST`).
    pub candidats_du_butin: Vec<u64>,
    /// TSK-938 : GUID de la source du butin ouvert (cadavre, coffre), pour `GiveMasterLoot`.
    pub butin_source: u64,
    /// Methode de butin du serveur : 0 libre, 1 tour de role, 2 maitre,
    /// 3 groupe, 4 besoin avant cupidite.
    pub methode_de_butin: u8,
    pub maitre_du_butin: u64,
    pub seuil_de_butin: u8,
    pub spells_by_id: HashMap<u32, SpellData>,
    pub spells_by_name: HashMap<String, u32>,
    /// Grimoire (TSK-444) : onglets et fiches des sorts connus, construits par
    /// l'hote depuis `SkillLineAbility.dbc` et les sorts appris.
    pub grimoire: Vec<OngletGrimoire>,
    pub grimoire_sorts: HashMap<u32, SortDuGrimoire>,
    /// Données du serveur qui modifient le coût des sorts (TSK-811).
    pub contexte_de_cout: ContexteDeCout,
    /// Vitesse d'attaque imposée par chaque forme, en ms (`SpellShapeshiftForm.dbc` colonne 22),
    /// remplie une fois au chargement du grimoire (TSK-812).
    pub vitesses_de_forme: HashMap<u8, u32>,
    /// TSK-1069 : page de barre d'action de chaque forme (`GetBonusBarOffset`).
    pub barres_de_forme: HashMap<u8, u32>,
    /// Les formes que les sorts connus font prendre : `GetNumShapeshiftForms` (TSK-813).
    pub formes_connues: Vec<FormeConnue>,
    /// TSK-1067 : sorts connus refuses en forme (`NOT_SHAPESHIFTED`) -> masque `Stances` qui les autorise.
    pub sorts_hors_forme: HashMap<u32, u32>,
    /// TSK-1067 : formes qui sont des postures (le serveur n'y refuse pas ces sorts).
    pub formes_postures: std::collections::HashSet<u8>,
    /// `UpdateSpells()` a ete appele : l'hote doit tirer `SPELLS_CHANGED`.
    pub grimoire_a_rafraichir: bool,
    /// TSK-694 : touches WoW (`SHIFT-B`) -> commande de `Bindings.xml`, jeu
    /// courant. Ecrites par `SetBinding`, lues par `GetBindingKey` et le
    /// dispatch de l'hote.
    pub touches: std::collections::BTreeMap<String, String>,
    /// Touches d'usine (`LoadBindings(DEFAULT_BINDINGS)`), fournies par l'hote :
    /// le client 3.3.5a ne les declare ni dans `Bindings.xml` ni dans ses MPQ.
    pub touches_par_defaut: std::collections::BTreeMap<String, String>,
    /// Touches enregistrees par jeu (1 compte, 2 personnage), chargees par l'hote.
    pub touches_enregistrees: HashMap<u8, std::collections::BTreeMap<String, String>>,
    /// Jeu actif (`GetCurrentBindingSet`) : 1 compte, 2 personnage.
    pub jeu_de_touches: u8,
    /// `SaveBindings(jeu)` appele : l'hote persiste `touches` sous ce jeu.
    pub touches_a_sauver: Option<u8>,
    /// Actions du moteur demandees par une commande (`Quest3D_Action`) :
    /// (nom de l'action, touche enfoncee). Videe par l'hote a chaque image.
    pub actions_demandees: Vec<(String, bool)>,
    /// `TakeScreenshot()` / `Screenshot()` appele : l'hote capture l'ecran.
    pub capture_demandee: bool,
    /// Experience du joueur : courante, pour le niveau suivant, de repos.
    pub xp: u32,
    pub xp_max: u32,
    pub xp_repos: u32,
    /// Fenetre de butin (TSK-681) : ouverte, argent en cuivre, objets.
    pub butin_ouvert: bool,
    pub butin_argent: u32,
    pub butin_objets: Vec<ObjetDeButin>,
    pub butin_peche: bool,
    pub intentions_butin: Vec<IntentionButin>,
    /// Objets mis aux des par le groupe, et prochain numero a attribuer.
    pub jets_de_butin: Vec<JetDeButin>,
    pub prochain_jet: u32,
    /// TSK-788 : sauvegardes d'instance et difficultes choisies (valeurs du serveur, de 0).
    pub verrous_de_raid: Vec<VerrouDeRaid>,
    pub guilde: GuildeLua,
    /// TSK-984 lot C : totems du joueur (`SMSG_TOTEM_CREATED`), emplacements 0 a 3.
    pub totems: [Option<TotemLua>; 4],
    /// TSK-984 suite : sort a repetition en cours (Tir automatique, Tir de baguette, Lancer).
    pub tir_automatique: Option<u32>,
    pub calendrier: CalendrierLua,
    pub hauts_faits: HautsFaitsLua,
    /// TSK-668 : `OpenCalendar()` ou `CalendarGetNumPendingInvites` ont demande une relecture.
    pub pending_calendrier: bool,
    pub intentions_calendrier: Vec<IntentionCalendrier>,
    pub intentions_guilde: Vec<IntentionGuilde>,
    /// Carte courante quand c'est une instance : nom et genre `Map.dbc` (1 donjon, 2 raid, 3 champ de bataille, 4 arene).
    pub instance_courante: Option<(String, u32)>,
    pub difficulte_donjon: u32,
    pub difficulte_raid: u32,
    /// TSK-939 : difficulte de la carte ou se trouve le joueur (`SMSG_INSTANCE_DIFFICULTY`),
    /// `None` tant que le serveur ne l'a pas dite.
    pub difficulte_instance: Option<u32>,
    /// TSK-939 : proposition de verrou en cours : (instant de reception en s depuis l'epoque,
    /// delai en ms, masque des rencontres vaincues).
    pub verrou_propose: Option<(f64, u32, u32)>,
    /// Livre ou lettre en cours de lecture (TSK-688) : pages deja recues, titre
    /// (nom de l'objet), nom de la matiere (`PageTextMaterial.dbc`), page
    /// affichee (0-based).
    pub livre_pages: Vec<String>,
    pub livre_titre: Option<String>,
    pub livre_matiere: Option<String>,
    pub livre_page: usize,
    pub intentions_livre: Vec<IntentionLivre>,
    /// TSK-1151 : sons de fichier demandes et arrets, poignee suivante, dossier de chaque addon
    /// (nom en minuscules) pour resoudre `Interface\AddOns\<addon>\...`.
    pub intentions_son: Vec<IntentionSon>,
    pub prochaine_poignee_son: u32,
    pub dossiers_des_addons: HashMap<String, std::path::PathBuf>,
    pub ouvertures_livre: Vec<OuvertureLivre>,
    /// Social (TSK-658) : amis, ignores, resultats « Qui », et les demandes
    /// en attente d'envoi.
    pub amis: Vec<AmiLua>,
    pub ignores: Vec<(u64, String)>,
    pub qui: Vec<JoueurQuiLua>,
    pub qui_total: u32,
    /// `SetWhoToUI` : les resultats « Qui » vont au panneau (vrai) ou au chat (faux, le defaut).
    pub qui_vers_l_interface: bool,
    pub ami_choisi: u32,
    pub ignore_choisi: u32,
    pub intentions_sociales: Vec<IntentionSociale>,
    /// Marques de raid posees : cible -> index Lua (1 a 8). Source : `MSG_RAID_TARGET_UPDATE`.
    pub marques_de_raid: std::collections::HashMap<u64, u8>,
    /// Aide (TSK-660) : demandes de tickets MJ en attente d'envoi.
    pub intentions_ticket: Vec<IntentionTicket>,
    /// TSK-993 suite 2 : enquete MJ en cours de remplissage : numero, reponses par question, commentaire.
    pub enquete_mj: (u32, Vec<(u32, u8, String)>, String),
    /// TSK-993 : tutoriels vus (`SMSG_TUTORIAL_FLAGS`, 256 bits), gestes a envoyer, heure Unix du
    /// serveur et secondes avant la remise des quetes journalieres (`GetQuestResetTime`), derniere
    /// reponse de MJ (texte du ticket, reponse).
    pub tutoriels: [u32; 8],
    pub intentions_tutoriel: Vec<IntentionTutoriel>,
    pub heure_du_serveur_unix: u32,
    pub prochaine_remise_quotidienne: u32,
    pub reponse_du_mj: Option<(String, String)>,
    /// TSK-994 : remboursements connus par entree d'objet, entrees deja demandees, enchantements
    /// temporaires `(entree -> (emplacement, fin en current_time))`, durees d'objets `(entree -> fin)`,
    /// competences d'objets (classe -> masque de sous-classes), recharges par objet (GUID -> sort).
    pub remboursements: HashMap<u32, RemboursementLua>,
    pub remboursements_demandes: std::collections::HashSet<u32>,
    pub enchantements_temporaires: HashMap<u32, (u32, f64)>,
    pub durees_objets: HashMap<u32, f64>,
    pub competences_d_objets: HashMap<u8, u32>,
    pub recharges_par_objet: HashMap<u64, u32>,
    /// TSK-994 suite : la meme recharge par entree d'objet, lisible par `GetContainerItemCooldown`.
    pub recharges_par_entree: HashMap<u32, u32>,
    /// TSK-616 : `SpellStopCasting` / `ClearTarget` venus d'Echap, a
    /// executer par l'hote (paquet et etat local).
    pub annuler_incantation: bool,
    pub effacer_cible: bool,
    /// TSK-1112 : `TargetUnit(unit)`, GUID a selectionner par l'hote.
    pub cible_demandee: Option<u64>,
    /// TSK-544 : dialogue avec un PNJ en cours, et gestes a envoyer.
    pub dialogue: DialogueLua,
    pub intentions_dialogue: Vec<IntentionDialogue>,
    /// TSK-544 : journal des quetes, dans l'ordre des emplacements du serveur.
    pub journal: Vec<QueteDuJournal>,
    /// En-tetes replies, par `zoneOrSort`.
    /// Replier ou deplier un en-tete change la liste : le client annonce
    /// alors `QUEST_LOG_UPDATE`, tire par l'hote a son tour suivant.
    pub journal_a_annoncer: bool,
    pub journal_replies: std::collections::HashSet<i32>,
    /// Ligne selectionnee (1..), 0 : aucune.
    pub journal_selection: usize,
    /// Quete retenue par `SetAbandonQuest`.
    pub journal_a_abandonner: Option<u32>,
    /// Quetes suivies (`AddQuestWatch`), par identifiant.
    pub journal_suivies: Vec<u32>,
    /// TSK-744 : Historique des quêtes complétées du joueur (AzerothCore 0x500/0x501).
    pub quetes_terminees: std::collections::HashSet<u32>,
    /// Quêtes complétées complètes pour affichage dans l'onglet 2 du journal.
    pub journal_terminees: Vec<QueteDuJournal>,
    /// Onglet actif du journal (1 = en cours, 2 = terminées).
    pub journal_onglet: u8,
    pub intentions_journal: Vec<IntentionJournal>,
    /// TSK-545 : banque ouverte par le serveur (`SMSG_SHOW_BANK`).
    pub banque_ouverte: bool,
    /// Sacs de banque achetes (`PLAYER_BYTES_2`), 0 a 7.
    pub sacs_de_banque_achetes: u32,
    /// Prix du n-ieme sac (`BankBagSlotPrices.dbc`), en cuivre, index 0 = premier.
    pub prix_des_sacs_de_banque: Vec<u32>,
    pub intentions_banque: Vec<IntentionBanque>,
    /// TSK-546 : marchand ouvert (`SMSG_LIST_INVENTORY`) et son catalogue.
    pub marchand_ouvert: bool,
    pub marchand: Vec<ArticleDeMarchand>,
    /// TSK-723 -- onglet Rachat, dans l'ordre de l'anneau du serveur : `emplacement`
    /// est le creneau de `CMSG_BUYBACK_ITEM` (74..85), `prix` le prix total
    /// (prix de vente x quantite), `lot` la quantite.
    pub rachat: Vec<ArticleDeMarchand>,
    pub intentions_marchand: Vec<IntentionMarchand>,
    /// TSK-547 : metier ouvert, selection (1..), fabrications restantes.
    pub metier: Option<MetierLua>,
    pub metier_selection: usize,
    pub metier_repetitions: u32,
    pub intentions_metier: Vec<IntentionMetier>,
    /// Filtres en cours ; `metier_filtre_change` : l'hote tire `TRADE_SKILL_FILTER_UPDATE`.
    pub metier_filtre: FiltreMetier,
    pub metier_filtre_change: bool,
    /// TSK-548 : boite aux lettres ouverte, courriers, envoi en preparation.
    pub courrier_ouvert: bool,
    pub courriers: Vec<LettreLua>,
    /// Pieces jointes a l'envoi : case de sac par emplacement (12).
    pub courrier_pieces: Vec<Option<(u32, u32)>>,
    pub courrier_argent: u32,
    /// TSK-548 : contre-remboursement (cuivre) demande au destinataire pour les pieces jointes.
    pub courrier_cod: u32,
    pub intentions_courrier: Vec<IntentionCourrier>,
    /// TSK-541 : sorts dont le joueur annule l'aura (clic droit), a envoyer.
    pub auras_a_annuler: Vec<u32>,
    /// TSK-541 : ou se trouve le joueur, lu par l'hote dans l'ADT et
    /// `AreaTable.dbc`.
    pub zone_courante: ZoneLua,
    /// TSK-759 : types de pistage et types actifs.
    pub pistage: PistageLua,
    /// Heure du serveur (heures, minutes), `GetGameTime`.
    pub heure_de_jeu: (u32, u32),
    /// Orientation du joueur en radians, 0 au nord, sens trigonometrique
    /// (`GetPlayerFacing`).
    pub orientation_joueur: f32,
    /// TSK-761 -- curseur en unites d'interface, origine en bas a gauche (`GetCursorPosition`).
    pub curseur: (f32, f32),
    /// TSK-761 -- couches de detail des cartes et zones explorees du joueur (brouillard).
    pub overlays: Vec<OverlayLua>,
    pub zones_explorees: Vec<u32>,
    /// TSK-683 : Position du joueur en coordonnées monde WoW (X, Y) pour la carte du monde.
    pub position_joueur_monde: Option<(f32, f32)>,
    /// TSK-683 : Continent et zone affichés sur la carte du monde.
    pub map_continent: u32,
    pub map_zone: u32,
    pub map_area_id: u32,
    /// TSK-755 : lignes de `WorldMapArea.dbc` et carte (`Map.dbc`) du joueur.
    pub cartes: Vec<CarteLua>,
    pub map_id_joueur: u32,
    pub action_slots: HashMap<u32, ActionSlotData>,
    /// TSK-705 : sorts/actions posés ou ramassés dans la barre d'action par le joueur (PlaceAction / PickupAction),
    /// en attente de synchronisation vers l'ECS (Spellbook.bars) et le serveur (CMSG_SET_ACTION_BUTTON).
    pub pending_action_placements: Vec<(u32, Option<ActionSlotData>)>,
    pub bags: HashMap<u32, Vec<Option<ItemData>>>, // 0 = Backpack, 1-4 = Bag containers
    /// TSK-632 -- les modeles d'objet decrits par le serveur, par entree.
    /// Source unique : `GetItemInfo` y repond, et `GameTooltip:SetBagItem`
    /// y lit ce que le client vrai lirait dans sa base d'objets.
    pub item_templates: HashMap<u32, ItemTemplate>,
    /// TSK-781 : recharges en cours, par sort : (debut, duree) en secondes `GetTime()`.
    pub recharges: HashMap<u32, (f64, f64)>,
    /// Recharge globale en cours (debut en s `GetTime()`, duree), `None` hors recharge.
    pub recharge_globale: Option<(f64, f64)>,
    /// TSK-802 : sorts soumis a la recharge globale (`StartRecoveryTime` > 0 dans `Spell.dbc`) ;
    /// `None` tant que la table n'est pas lue (tout sort sauf 6603 la montre alors).
    pub sorts_a_recharge_globale: Option<std::sync::Arc<std::collections::HashSet<u32>>>,
    /// TSK-542 palier C -- les dix-neuf emplacements d'equipement, indexes
    /// comme le FrameXML les numerote (`INVSLOT_HEAD = 1`), moins un. `None`
    /// veut dire emplacement vide *ou* objet pas encore decrit par le serveur :
    /// les deux se voient pareil a l'ecran, la difference est dans le journal.
    pub equipment: [Option<ItemData>; 19],
    pub money: u32, // en cuivre (ex: 12543 = 1g 25s 43c)
    pub cursor_item: Option<ItemData>,
    pub cursor_bag_slot: Option<(u32, u32)>, // (bag_id, slot_id) 1-based source
    pub cursor_split_count: Option<u32>, // Quantité fractionnée lors d'un SplitContainerItem
    /// Sac équipé pris sur le curseur depuis la barre des sacs : l'indice de son
    /// emplacement, de 0 à 3. Distinct de `cursor_bag_slot`, qui désigne une case
    /// de conteneur — ici la source est un emplacement d'équipement.
    pub cursor_equipped_bag: Option<u32>,
    /// TSK-622 -- piece d'equipement prise sur le curseur depuis la fiche de
    /// personnage : le numero d'emplacement tel que le FrameXML le compte
    /// (`INVSLOT_HEAD = 1` a `INVSLOT_TABARD = 19`). Distinct de
    /// `cursor_equipped_bag`, qui ne vise que les quatre emplacements de sacs.
    pub cursor_equipped_slot: Option<u32>,
    pub cursor_action: Option<ActionSlotData>, // Action en cours de déplacement (PickupAction / PlaceAction)
    /// TSK-997 suite : livre d'origine (`spell` ou `pet`) et emplacement d'un sort pris au grimoire, pour
    /// `GetCursorInfo` (`"spell", index, livre, id`) ; `None` pour une action prise sur une barre.
    pub cursor_livre: Option<(String, u32)>,
    pub chat_messages: Vec<(String, String, String)>, // (channel, sender, message)
    pub current_time: f32,
    pub framerate: f32,
    pub locale: String,
    
    // Commandes émises depuis Lua vers le jeu (queues)
    pub pending_casts: Vec<(u32, Option<String>)>,
    /// TSK-807 : familles de creature (`CreatureFamily.dbc`) et famille connue de chaque creature (entree).
    pub familles_creature: HashMap<u32, FamilleCreature>,
    pub famille_par_creature: HashMap<u32, u32>,
    /// Entree de creature du familier actif (0 si inconnue) : son GUID de familier ne la porte pas.
    pub pet_entree: u32,
    /// TSK-807 : « Nourrir le familier » a ete lance, l'objet a nourrir se choisit dans un sac.
    pub nourrissage_attendu: bool,
    /// `AttackTarget`/`StartAttack` (true) et `StopAttack` (false) : auto-attaque demandee par le Lua (macros, addons).
    pub pending_attaques: Vec<bool>,
    pub pending_actions: Vec<u32>,
    pub pending_chat_messages: Vec<(String, String)>,
    pub pending_played_sounds: Vec<String>,
    pub pending_item_uses: Vec<(u32, u32)>, // (bag, slot)
    pub pending_item_moves: Vec<(u32, u32, u32, u32)>, // (from_bag, from_slot, to_bag, to_slot)
    pub pending_item_splits: Vec<(u32, u32, u32, u32, u32)>, // (from_bag, from_slot, to_bag, to_slot, count)
    /// TSK-747 : destructions demandees par `DeleteCursorItem` (bag, slot, quantite ; 0 = pile entiere).
    pub pending_item_destroys: Vec<(u32, u32, u32)>,
    /// Équipement d'un sac dans l'un des quatre emplacements du personnage :
    /// `(from_bag, from_slot, equip_index)`, `equip_index` allant de 0 à 3.
    ///
    /// Distinct de `pending_item_moves` : la destination n'est pas une case de
    /// conteneur mais un emplacement d'équipement, que `lua_bag_slot_to_network`
    /// ne sait pas exprimer.
    pub pending_bag_equips: Vec<(u32, u32, u32)>,
    /// Échange de deux sacs équipés : `(from_equip_index, to_equip_index)`, tous
    /// deux de 0 à 3. Émis quand un sac pris à la barre des sacs est reposé sur
    /// un autre emplacement de sac.
    pub pending_bag_swaps: Vec<(u32, u32)>,
    /// TSK-622 -- retrait d'une piece d'equipement vers une case de sac :
    /// `(inventory_slot, to_bag, to_slot)`, `inventory_slot` compte comme le
    /// FrameXML (1 a 19). La destination est une case de conteneur, la source
    /// un emplacement d'equipement : aucune des files existantes ne sait
    /// exprimer ce couple.
    pub pending_item_unequips: Vec<(u32, u32, u32)>,
    /// TSK-622 -- geste inverse, depuis une case de sac vers un emplacement
    /// d'equipement : `(from_bag, from_slot, inventory_slot)`. Le meme
    /// `PickupInventoryItem` produit les deux, selon ce que porte le curseur.
    pub pending_item_equips: Vec<(u32, u32, u32)>,
    /// TSK-622 -- echange de deux pieces portees : `(from_slot, to_slot)`, tous
    /// deux comptes comme le FrameXML.
    pub pending_equip_swaps: Vec<(u32, u32)>,
    /// TSK-999 -- un objet qui n'est pas un sac, depose sur un emplacement de sac : le serveur
    /// le range dans ce sac (`CMSG_AUTOSTORE_BAG_ITEM`) : `(from_bag, from_slot, equip_index)`.
    pub pending_autostore_bag: Vec<(u32, u32, u32)>,
    /// TSK-999 -- `EquipCursorItem(slot)` : l'objet au curseur va a l'emplacement porte demande
    /// (`CMSG_AUTOEQUIP_ITEM_SLOT`) : `(from_bag, from_slot, inventory_slot)`.
    pub pending_equip_to_slot: Vec<(u32, u32, u32)>,
    /// TSK-999 -- clic droit sur un objet de la banque pendant qu'elle est ouverte : il revient dans
    /// les sacs (`CMSG_AUTOSTORE_BANK_ITEM`) : `(bag, slot)` ; TSK-1001 : depuis un sac du joueur,
    /// c'est `pending_autobank` (`CMSG_AUTOBANK_ITEM`).
    pub pending_autostore_bank: Vec<(u32, u32)>,
    /// TSK-999 -- ouverture d'un objet a butin ou d'un cadeau emballe (`CMSG_OPEN_ITEM`) : `(bag, slot)`.
    pub ouvertures_d_objet: Vec<(u32, u32)>,
    /// TSK-999 -- papier cadeau en main (sac, case) : le prochain objet clique est emballe.
    pub papier_cadeau: Option<(u32, u32)>,
    /// TSK-999 -- emballage (`CMSG_WRAP_ITEM`) : `(sac_du_papier, case_du_papier, sac, case)`.
    pub pending_wrap: Vec<(u32, u32, u32, u32)>,
    /// TSK-999 -- munitions choisies par clic droit (`CMSG_SET_AMMO`) : entree de l'objet.
    pub munitions_a_poser: Vec<u32>,
    /// TSK-999 -- `LeaveBattlefield(slot)` depuis un champ en cours (`CMSG_LEAVE_BATTLEFIELD`).
    pub pending_leave_battlefield: Option<u8>,
    pub pending_quit: bool,
    pub pending_logout: bool,
    /// TSK-766 : `RepopMe()` (bouton « Libérer l'esprit » de la boite DEATH) -> `CMSG_REPOP_REQUEST`.
    pub pending_repop: bool,
    /// TSK-1143 : gardien des ames qui demande confirmation (`SMSG_SPIRIT_HEALER_CONFIRM`), en attente
    /// d'`AcceptXPLoss()` ; puis guid a activer (`CMSG_SPIRIT_HEALER_ACTIVATE`), releve par l'hote.
    pub soigneur_a_confirmer: Option<u64>,
    pub pending_spirit_healer: Option<u64>,
    /// TSK-921 : resurrection proposee (`SMSG_RESURRECT_REQUEST`) : GUID du lanceur, son nom,
    /// par un gardien des ames (maladie). `ResurrectGetOfferer` / `ResurrectHasSickness` la lisent.
    pub resurrection_proposee: Option<(u64, String, bool)>,
    /// TSK-921 : reponse donnee par `AcceptResurrect()` / `DeclineResurrect()` (GUID, acceptee),
    /// relevee par l'hote -> `CMSG_RESURRECT_RESPONSE`.
    pub pending_resurrect_response: Option<(u64, bool)>,
    /// TSK-794 : page courante de la barre principale (1..=6) et drapeau
    /// d'annonce `ACTIONBAR_PAGE_CHANGED` pour l'hote.
    pub action_page: u32,
    /// TSK-795 : les quatre barres supplementaires (bas gauche, bas droite,
    /// droite, droite 2) et drapeau « a sauvegarder / envoyer au serveur ».
    pub barres_laterales: [bool; 4],
    pub barres_a_sauver: bool,
    pub page_changee: bool,
    /// TSK-781 : aubergiste dont la liaison est proposee (`CONFIRM_BINDER`) et clic sur « Accepter ».
    pub binder_guid: u64,
    pub pending_binder_confirm: bool,
    /// TSK-779 / TSK-789 : `FollowUnit` (`/follow`) : unite a suivre (GUID, nom), prise par l'hote
    /// (`suivi_d_unite`), qui la rejoint et annonce `AUTOFOLLOW_BEGIN` / `AUTOFOLLOW_END`.
    pub suivi_demande: Option<(u64, String)>,

    // Audio & Musique
    pub music_volume: f32,
    pub sound_volume: f32,

    // État GlueXML (Login, Realms, CharSelect, CharCreate)
    pub saved_account_name: String,
    pub realms: Vec<RealmData>,
    pub characters: Vec<CharacterSelectData>,
    pub selected_character_index: usize,
    pub char_create_state: CharacterCreateState,
    /// TSK-1432 : apparences offertes a la creation, par (race `ChrRaces`, sexe 0/1) : (section, variation, couleur,
    /// chevalier de la mort seulement). Sections : 0 peau (couleur), 1 visage (variation, couleur = peau), 3 coiffure
    /// (variation, couleur = couleur des cheveux) d'apres `CharSections.dbc` ; 2 pilosite (variation) d'apres
    /// `CharacterFacialHairStyles.dbc`. Rempli par l'hote ; vide sans client, et les options d'apparence ne bougent pas.
    pub apparences_creation: HashMap<(u8, u8), Vec<(u8, u8, u8, bool)>>,
    pub current_glue_screen: String,
    pub pending_login: Option<(String, String)>, // (account, password)
    pub pending_realm_change: Option<usize>,
    pub pending_char_select: Option<usize>,
    pub pending_char_create: Option<(String, u8, u8, u8)>, // (name, race, class, sex)
    /// TSK-1291 : creation 4.4 (Cata) : nom, identifiants `ChrRaces` et `ChrClasses`, genre (0 homme, 1 femme).
    pub pending_char_create_cata: Option<(String, u8, u8, u8)>,
    pub pending_char_delete: Option<usize>,
    /// TSK-998 : `RenameCharacter(index, nom)` ; service payant en cours (`CustomizeExistingCharacter`) ;
    /// `CreateCharacter(nom)` en mode payant : (index, nom, race choisie, sexe).
    pub pending_char_rename: Option<(usize, String)>,
    pub paid_change: Option<usize>,
    pub pending_paid_change: Option<(usize, String, u8, u8)>,
    pub pending_enter_world: bool,
    /// TSK-550 : `CancelLogin` / `StatusDialogClick` -- abandonner
    /// l'authentification ou la connexion au royaume en cours.
    pub pending_cancel_login: bool,
    /// TSK-550 : `DisconnectFromServer` -- quitter le royaume (retour de
    /// l'ecran des personnages a celui de connexion).
    pub pending_disconnect: bool,
    /// TSK-519 : cadres que le Lua declare porteurs du modele 3D du personnage,
    /// par `SetCharSelectModelFrame` et `SetCharCustomizeFrame`. Le client s'en
    /// sert pour savoir ou rendre le personnage ; ici on retient le nom, le
    /// rendu restant a brancher.
    pub char_select_model_frame: Option<String>,
    pub char_customize_frame: Option<String>,
    /// TSK-1031 : scenes M2 demandees par le GlueXML (`SetCharSelectBackground`,
    /// `SetCharCustomizeBackground`), rendues par `decor_avant_jeu` en mode « origine ».
    pub fond_selection: Option<String>,
    pub fond_creation: Option<String>,
    /// TSK-519 : l'ecran de connexion de Quest3D porte trois reglages que celui
    /// de WotLK n'a pas — le serveur, son port, et la provenance des assets
    /// (`mpq` par defaut). Le client d'origine les tient de son `realmlist.wtf`
    /// et de son installation ; ici c'est l'utilisateur qui les saisit, et
    /// l'hote les persiste dans `connection.json`.
    pub server_host: String,
    pub server_port: String,
    pub pipeline_mode: String,

    // Talents (TSK-645)
    /// Les trois arbres de la classe du joueur, dans l'ordre des onglets.
    /// Remplis par l'hote depuis `Talent.dbc`/`TalentTab.dbc` et les rangs
    /// connus du serveur ; vides tant que le client n'est pas monte.
    pub talent_tabs: Vec<TalentTabData>,
    /// Points non depenses, apercu compris.
    pub unspent_talent_points: u32,
    /// TSK-807 : arbres, points libres et demandes d'apprentissage du familier.
    pub pet_talent_tabs: Vec<TalentTabData>,
    pub pet_unspent_talent_points: u32,
    pub pending_learn_pet_talents: Vec<(u32, u32)>,
    /// TSK-837 : maitre qui propose la remise a zero des talents, et accord donne par le joueur.
    pub talent_wipe_npc: Option<u64>,
    pub pending_talent_wipe_confirm: bool,
    /// Double specialisation : 1 ou 2 groupes, dont un actif. 1-based.
    pub num_talent_groups: u32,
    pub active_talent_group: u32,
    /// TSK-1347 : arbre principal de chaque groupe (Cata, `TalentTab.ID`, 0 si aucun ; index 0-based).
    pub arbres_principaux: Vec<u32>,
    /// TSK-1362 : rangs de chaque groupe de talents (`id -> rang`, index 0-based) : la fenetre des talents montre aussi
    /// la specialisation inactive (`GetTalentInfo(..., talentGroup)`).
    pub rangs_des_groupes: Vec<std::collections::HashMap<u32, u32>>,
    /// Talents que le Lua demande d'apprendre, en attente d'envoi au serveur
    /// (`CMSG_LEARN_TALENT`). Le pont ECS vide cette file. `(id de talent,
    /// rang demande)` -- meme forme que `WorldCommand::LearnTalent`.
    pub pending_learn_talents: Vec<(u32, u32)>,
    /// Groupe de specialisation que le Lua demande d'activer.
    pub pending_talent_group: Option<u32>,
    /// TSK-1347 : Cata, arbre principal choisi (rang d'affichage 0..2), a envoyer avant les talents.
    pub pending_primary_tree: Option<i32>,
    /// Glyphes du groupe actif (TSK-647 / Blizzard_GlyphUI), 6 emplacements.
    pub glyph_sockets: Vec<GlyphSocketData>,
    /// Glyphes de chaque groupe de spécialisation (indexé 0-based par groupe).
    pub talent_group_glyphs: Vec<Vec<GlyphSocketData>>,

    // Options vidéo (TSK-593)
    /// Résolutions proposées par le menu des options graphiques, formatées
    /// `LARGEURxHAUTEUR` comme le fait le client d'origine. Renseignée par le
    /// moteur a partir des modes réels des moniteurs.
    pub screen_resolutions: Vec<String>,
    /// Index **1-based** de la résolution courante dans `screen_resolutions`,
    /// `0` tant qu'aucune ne correspond : c'est la convention de
    /// `GetCurrentResolution` côté FrameXML.
    pub current_resolution: u32,
    /// Fréquences de rafraîchissement proposées, en hertz.
    pub refresh_rates: Vec<u32>,
    /// Changement de résolution demandé par le menu : index 1-based.
    pub pending_resolution: Option<u32>,

    /// Lignes de compétence du personnage (TSK-542), dans l'ordre d'affichage,
    /// en-têtes comprises. Vide tant que le moteur ne les a pas déposées depuis
    /// `PLAYER_SKILL_INFO_1_1` : l'onglet est alors vide, et le dit.
    pub skills: Vec<SkillLineData>,
    /// Réputations connues du personnage (TSK-542), même convention que `skills`.
    pub factions: Vec<FactionData>,
    /// Ligne sélectionnée dans l'onglet « Compétences », 1-based, 0 = aucune.
    pub selected_skill: u32,
    /// Ligne sélectionnée dans l'onglet « Réputation », 1-based, 0 = aucune.
    pub selected_faction: u32,
    /// TSK-628 -- demandes de l'onglet « Réputation » en attente d'envoi.
    pub pending_faction_requests: Vec<FactionRequest>,

    /// Monnaies / Devises du personnage (TSK-629 / Blizzard_TokenUI), dans l'ordre d'affichage.
    pub currencies: Vec<CurrencyData>,
    /// Ligne sélectionnée dans l'onglet « Monnaies », 1-based, 0 = aucune.
    pub selected_currency: u32,

    // LFG / LFD Recherche de donjons (TSK-646)
    pub lfg: LfgState,
    pub pending_lfg_join: Option<(u32, Vec<i32>)>,
    pub pending_lfg_leave: bool,
    /// TSK-984 suite -- navigateur de raids : `Some(Some(raid))` s'inscrire, `Some(None)` se retirer.
    pub pending_lfr: Option<Option<u32>>,
    pub pending_lfg_proposal_response: Option<bool>,
    pub pending_lfg_roles: Option<LfgRoles>,
    pub pending_lfg_teleport: Option<bool>,
    /// TSK-646 : vote d'exclusion (`SetLFGBootVote`).
    pub pending_lfg_boot_vote: Option<bool>,
    /// TSK-654 -- demande de verrous en attente (vrai : ceux du groupe).
    pub pending_lfg_lock_request: Vec<bool>,

    // Maître de vol et Trajets Aériens (TSK-662)
    pub current_taxi_npc_guid: Option<u64>,
    pub current_taxi_node_id: Option<u32>,
    pub taxi_nodes: Vec<TaxiNodeLua>,
    pub pending_take_taxi: Option<(u64, u32)>,

    // Hôtel des Ventes (TSK-661)
    pub current_auctioneer_guid: Option<u64>,
    /// TSK-838 : `CloseAuctionHouse()` demande a l'hote de fermer la fenetre et de tirer `AUCTION_HOUSE_CLOSED`.
    pub hotel_a_fermer: bool,
    pub current_auction_house_id: u32,
    pub auction_items: Vec<AuctionItemLua>,
    pub auction_total_count: u32,
    pub auction_owner_items: Vec<AuctionItemLua>,
    pub auction_bidder_items: Vec<AuctionItemLua>,
    pub auction_sell_item: Option<VenteHotelLua>,
    /// TSK-661 : criteres de tri par liste (`list`, `owner`, `bidder`), le principal en premier.
    pub auction_sorts: HashMap<String, Vec<(String, bool)>>,
    /// TSK-661 : prix de vente marchand et taille de pile par entree d'objet (copies du cache de noms).
    pub item_prix_vente: HashMap<u32, u32>,
    pub item_pile: HashMap<u32, u32>,
    pub pending_auction_bid: Option<(u64, u32, u32)>,
    pub pending_auction_sell: Option<DemandeVenteLua>,
    pub pending_auction_cancel: Option<(u64, u32)>,
    pub pending_auction_query: Option<AuctionQueryRequestLua>,
    pub selected_auction_list_index: u32,
    pub selected_auction_bidder_index: u32,
    pub selected_auction_owner_index: u32,
    pub pending_auction_query_owner: bool,
    pub pending_auction_query_bidder: bool,
    /// TSK-838 : page demandee de « mes ventes » et « mes encheres » (`GetOwnerAuctionItems(page)`, 50 lots par page).
    pub auction_page_owner: u32,
    pub auction_page_bidder: u32,
    /// TSK-838 : encheres ou le joueur a ete surencheri (`SMSG_AUCTION_BIDDER_NOTIFICATION`), renvoyees au serveur
    /// avec `CMSG_AUCTION_LIST_BIDDER_ITEMS` pour que l'onglet Encheres les montre encore.
    pub auction_surencheres: Vec<u32>,

    // JcJ / Champs de bataille et Arènes (TSK-656)
    pub battleground_types: Vec<BattlegroundTypeLua>,
    pub battlefield_status: [Option<BattlefieldStatusLua>; 4],
    pub pvp_stats: PvpStatsLua,
    pub arena_teams: [Option<ArenaTeamLua>; 3],
    pub selected_arena_team: u32,
    /// TSK-954 : duel en cours ou propose (arbitre, adversaire), invitation d'equipe d'arene
    /// (invitant, equipe), maitre d'arene de la liste ouverte, etat du Joug-d'hiver.
    pub duel: Option<(u64, u64)>,
    pub invitation_d_arene: Option<(String, String)>,
    pub maitre_d_arene: Option<u64>,
    pub joug: JougDHiverLua,
    /// Identifiants d'equipe deja demandes au serveur (une seule demande par equipe).
    pub equipes_d_arene_demandees: [u32; 3],
    // TSK-955 : services du personnage.
    pub macros_de_compte: Vec<MacroLua>,
    pub macros_de_personnage: Vec<MacroLua>,
    pub jeux_d_equipement: Vec<JeuDEquipementLua>,
    pub emplacements_ignores: [bool; 19],
    /// Guids des objets equipes (0..=18) et de chaque case de sac ((sac 0..=4, case 1-based) -> guid), poses par l'hote.
    pub guids_equipes: [u64; 19],
    pub guids_de_sac: HashMap<(u32, u32), u64>,
    /// Enchantements de gemme par guid d'objet (chasses 1..=3), poses par l'hote.
    pub gemmes_par_guid: HashMap<u64, [u32; 3]>,
    /// `GemProperties.dbc` : id -> (enchantement, couleurs) ; `SpellItemEnchantment.dbc` : enchantement -> (gemme, nom).
    pub proprietes_de_gemme: HashMap<u32, (u32, u32)>,
    pub enchantements_de_gemme: HashMap<u32, (u32, String)>,
    pub sertissage: Option<SertissageLua>,
    pub barbier: BarbierLua,
    /// TSK-1422 : portraits 3D demandes par `SetPortraitTexture` : jeton d'unite (`target`) -> guid de la creature.
    pub portraits_3d: HashMap<String, u64>,
    /// TSK-1420 : cabines d'essayage, par nom du modele (`DressUpModel`).
    pub cabines: HashMap<String, crate::api::cabine::CabineLua>,
    /// TSK-1421 : entraineur ouvert (`SMSG_TRAINER_LIST`), filtres et selection, et gestes du joueur.
    pub entraineur: crate::api::entraineur::EntraineurLua,
    pub intentions_entraineur: Vec<crate::api::entraineur::IntentionEntraineur>,
    pub styles_de_barbier: Vec<StyleDeBarbier>,
    /// Expediteurs des courriers non lus (`MSG_QUERY_NEXT_MAIL_TIME`), le plus recent en tete.
    pub courriers_en_attente: Vec<String>,
    /// Posture (`SMSG_STANDSTATE_UPDATE`) : 0 debout, 1 assis.
    pub posture: u8,
    /// `PLAYER_FLAGS` : 0x200 JcJ, 0x400 heaume cache, 0x800 cape cachee.
    pub drapeaux_joueur: u32,
    /// Fourreau demande : 0 range, 1 melee, 2 distance.
    pub fourreau: u32,
    /// Guid du marchand ouvert (reparation).
    pub marchand_guid: u64,
    pub intentions_service: Vec<IntentionService>,
    /// Dernier jeu d'equipement utilise : (reussi, nom), pour `EQUIPMENT_SWAP_FINISHED`.
    pub dernier_jeu_utilise: (bool, String),
    /// Les macros ont change : l'hote les ecrit aussi dans `WTF/SavedVariables/macros-cache.txt`.
    pub macros_a_ecrire: bool,
    /// TSK-960 : transmogrification visuelle locale : entree d'objet affichee par emplacement
    /// d'equipement (0..=18, 0 : aucune), et drapeau de sauvegarde.
    pub transmog: [u32; 19],
    pub transmog_modifiee: bool,
    /// TSK-962 : commandes `/profil` et autres ordres `Quest3D_*` a l'hote : (commande, argument).
    pub intentions_quest3d: Vec<(String, String)>,
    /// TSK-961 : camera principale lue par l'hote chaque trame : (x, y, z monde serveur, lacet, tangage en radians).
    pub camera_lue: (f32, f32, f32, f32, f32),
    /// TSK-977 : lecture automatique des textes (synthese vocale) active.
    pub tts_automatique: bool,
    /// TSK-978 : texte traduit -> texte original (pour `Quest3D_OriginalText`).
    pub textes_originaux: std::collections::HashMap<String, String>,
    /// TSK-979 : meteo locale lue par l'hote (type, intensite), heure du jour (heures decimales),
    /// trame (ms, images par seconde), memoire du processus (Mo), chronos des systemes
    /// (nom, appels, moyenne ms, pire ms).
    pub meteo_lue: (u32, f32),
    pub heure_lue: f32,
    pub trame_lue: (f64, f64),
    pub memoire_lue: f64,
    pub profil_lu: Vec<(String, u32, f64, f64)>,
    /// TSK-979 : permissions `## X-Quest3D-Permissions` par addon (nom en minuscules).
    pub permissions_quest3d: std::collections::HashMap<String, Vec<String>>,
    /// TSK-979 : opcodes recus que des addons ecoutent (`Quest3D_RegisterPacketListener`).
    pub opcodes_ecoutes: std::collections::HashSet<u16>,
    /// TSK-972 : compteur de degats, segment courant en tete puis les precedents (le plus recent d'abord).
    pub compteur_de_degats: Vec<SegmentDeCombatLua>,
    pub selected_battleground: u32,
    pub pending_battlemaster_join: Option<(u32, bool)>,
    pub pending_battlefield_port: Option<(u8, u32, u8)>,
    /// TSK-940 : etats du monde (`SMSG_INIT_WORLD_STATES` / `SMSG_UPDATE_WORLD_STATE`) et le lieu
    /// (carte, zone, zone fine) qu'ils decrivent.
    pub etats_du_monde: HashMap<u32, u32>,
    pub lieu_des_etats: (u32, u32, u32),
    /// `WorldStateUI.dbc` du client, pose par l'hote.
    pub ui_etats_du_monde: Vec<EntreeUiEtatDuMonde>,
    /// Heure du serveur pour les minuteurs d'etat (s depuis l'epoque, `WORLD_STATE_UI_TIMER_UPDATE`).
    pub minuteur_ui: u32,
    /// Tableau des scores : lignes, arene ou non, equipes d'arene (note, nouvelle note, mmr, nom),
    /// vainqueur (0 Horde, 1 Alliance, 2 nul) quand la partie est finie.
    pub scores_de_champ: Vec<ScoreDeChamp>,
    pub champ_arene: bool,
    pub equipes_d_arene: Vec<(u32, u32, u32, String)>,
    pub vainqueur_du_champ: Option<u32>,
    /// Porteurs de drapeau (guid, x, y) ; instances ouvertes du maitre de guerre ; gardien de zone
    /// (guid, instant de sa prochaine resurrection en s depuis l'epoque).
    pub positions_de_champ: Vec<(u64, f32, f32)>,
    pub instances_de_champ: Vec<u32>,
    pub soigneur_de_zone: Option<(u64, f64)>,
    pub intentions_pvp: Vec<IntentionPvp>,
    /// TSK-941 : le vehicule du joueur (GUID, `Vehicle.dbc` id), ses sieges, l'indicateur de sieges
    /// (texture de fond, sieges virtuels (index, x, y)) et le siege occupe (pilote ou non).
    pub vehicule: Option<(u64, u32)>,
    pub vehicule_sieges: Vec<SiegeDeVehicule>,
    pub vehicule_indicateur: (u32, String, Vec<(u32, f32, f32)>),
    pub vehicule_pilote: bool,
    pub intentions_vehicule: Vec<IntentionVehicule>,
    /// TSK-950 : canaux rejoints (dans l'ordre : l'indice 1-base est le numero affiche), canaux
    /// du serveur (`ChatChannels.dbc`, poses par l'hote), demandes de l'interface, emotes a
    /// envoyer (jeton `EmotesText`, unite cible), canal selectionne dans la fenetre des canaux.
    pub canaux: Vec<CanalLua>,
    pub canaux_du_serveur: Vec<(u32, String)>,
    pub intentions_canal: Vec<IntentionCanal>,
    /// TSK-1000 : requetes et signalements restants ; lignes de chat recues ; or encore retirable au
    /// coffre de guilde (-1 : sans limite, 0 tant que le serveur n'a rien dit).
    pub intentions_requete: Vec<IntentionRequete>,
    pub lignes_de_chat: Vec<LigneDeChat>,
    pub retrait_restant_guilde: i32,
    /// TSK-1001 : auras du familier a retirer (`CMSG_PET_CANCEL_AURA`), sort de resurrection propre
    /// (`PLAYER_SELF_RES_SPELL`, 0 : aucun), mascotte invoquee (`UNIT_FIELD_CRITTER`, 0 : aucune),
    /// depot a la banque depuis un sac (`CMSG_AUTOBANK_ITEM`) : `(bag, slot)`.
    pub auras_du_familier_a_annuler: Vec<u32>,
    pub self_res_spell: u32,
    pub mascotte_guid: u64,
    pub pending_autobank: Vec<(u32, u32)>,
    pub intentions_emote: Vec<(String, String)>,
    pub canal_selectionne: u32,
    /// TSK-952 : points de combo (cible, points), runes, listes de menace (unite -> (plus haute,
    /// (unite, menace x100))), unites de la rencontre (`boss1`..), compagnons et montures,
    /// demandes (sort a lancer, descente), glyphe pris en main (sac, case) et emplacement vise,
    /// runes a annoncer (indices, pour `RUNE_POWER_UPDATE` / `RUNE_TYPE_UPDATE`).
    pub combo: (u64, u8),
    pub runes: Vec<RuneLua>,
    /// TSK-679 : minuteries miroir par genre (0 fatigue, 1 souffle, 2 feu), `GetMirrorTimerInfo`.
    pub minuteries_miroir: [MinuterieMiroirLua; 3],
    /// TSK-545 : coffre de guilde ouvert (`Blizzard_GuildBankUI`) et gestes du joueur.
    pub coffre_guilde: crate::api::coffre_guilde::CoffreGuildeLua,
    pub menaces: HashMap<u64, (Option<u64>, Vec<(u64, u32)>)>,
    pub rencontre: Vec<(u64, u8)>,
    pub compagnons: Vec<CompagnonLua>,
    pub montures: Vec<CompagnonLua>,
    pub intentions_compagnon: Vec<u32>,
    pub descente_demandee: bool,
    /// TSK-1093 : le joueur est monte (`UNIT_FIELD_MOUNTDISPLAYID` non nul) : `IsMounted()`.
    pub joueur_monte: bool,
    pub glyphe_en_main: Option<(u32, u32)>,
    pub pending_glyph_socket: Option<u32>,
    pub runes_a_annoncer: Vec<(u8, bool)>,
    /// TSK-953 : titres (`CharTitles.dbc` : bit, nom masculin, nom feminin), masque des titres
    /// connus, titre choisi (bit, 0 aucun), choix demande.
    pub titres: Vec<(u32, String, String)>,
    pub titres_connus: [u32; 6],
    pub titre_choisi: u32,
    pub intention_titre: Option<i32>,
    /// TSK-951 : points d'interet des quetes (quete -> (objectif, carte, zone WorldMapArea,
    /// points monde)) et demande de rafraichissement posee par `QuestMapUpdateAllQuests`.
    pub pois_de_quete: HashMap<u32, Vec<(i32, u32, u32, Vec<(f32, f32)>)>>,
    pub demande_de_pois: bool,
    /// TSK-942 : masque de phase du joueur (`SMSG_SET_PHASE_SHIFT`), 1 par defaut.
    pub masque_de_phase: u32,
    /// TSK-942 : position du cadavre sur la carte (`SMSG_CORPSE_MAP_POSITION_QUERY_RESPONSE`).
    pub position_du_cadavre: Option<(f32, f32)>,
    /// TSK-1000 : a la mort, le client demande la position du cadavre pour la carte (`CMSG_CORPSE_MAP_POSITION_QUERY`).
    pub cadavre_a_situer: bool,
    /// TSK-995 : lieu de liberation (`GetDeathReleasePosition`), fin du delai de recuperation du
    /// cadavre (`GetCorpseRecoveryDelay`, en `current_time`), point d'interet de dialogue (x, y, icone,
    /// nom), gain d'experience actif, reactions forcees, ami qui offre un niveau, gestes du joueur.
    pub lieu_de_liberation: Option<(f32, f32)>,
    pub fin_de_recuperation_du_cadavre: f64,
    pub poi_de_dialogue: Option<(f32, f32, u32, String)>,
    pub gain_d_xp_actif: bool,
    pub reactions_forcees: Vec<(u32, u32)>,
    pub niveau_offert_par: Option<u64>,
    pub intentions_joueur: Vec<IntentionJoueur>,
    /// TSK-996 : commentaire de recherche de groupe a envoyer (`SetLFGComment`).
    pub commentaire_lfg: Option<String>,
    /// Messages systeme du champ de bataille a verser au chat (joueur arrive, parti, refus).
    pub messages_de_champ: Vec<String>,
    /// TSK-1130 : vol en taxi en cours (trajectoire imposee par le serveur), pour `UnitOnTaxi`.
    pub sur_un_taxi: bool,
    /// TSK-1130 : drapeaux de mouvement du joueur (`FLYING`, `SWIMMING`) pour `IsFlying` / `IsSwimming`.
    pub en_vol: bool,
    pub a_la_nage: bool,
    /// En l'air sans voler (saut, chute), pour `IsFalling` (StaticPopup DEATH).
    pub en_chute: bool,
    /// TSK-1130 : tous les points de vol du client et le prix de chaque trajet direct (`TaxiPath.dbc`).
    pub noeuds_de_vol: Vec<NoeudDeVol>,
    pub prix_des_trajets: HashMap<(u32, u32), u32>,
    /// TSK-1136 : nom de chaque aire (`AreaTable.dbc`), pour les messages d'exploration.
    pub noms_des_aires: HashMap<u32, String>,

    // Échange sécurisé entre joueurs (TSK-664 / TradeFrame)
    pub trade: TradeStateLua,
    pub pending_initiate_trade: Option<u64>,
    pub pending_accept_trade: bool,
    /// TSK-664 : `BeginTrade` (le defie accepte la proposition d'echange -> `CMSG_BEGIN_TRADE`).
    pub pending_begin_trade: bool,
    /// TSK-664 : annulation de l'acceptation (`CancelTradeAccept` -> `CMSG_UNACCEPT_TRADE`).
    pub pending_unaccept_trade: bool,
    pub pending_cancel_trade: bool,
    pub pending_set_trade_item: Option<(u8, u8, u8)>,
    pub pending_clear_trade_item: Option<u8>,
    pub pending_set_trade_gold: Option<u32>,

    // Inspection de joueur (TSK-663 / Blizzard_InspectUI)
    pub inspect: InspectStateLua,
    pub pending_inspect: Option<String>,
    pub pending_clear_inspect: bool,
    pub pending_request_inspect_honor: bool,


    /// TSK-633 -- geometrie resolue de chaque widget nomme, en unites
    /// d'interface : `(gauche, bas, largeur, hauteur)`, Y vers le haut comme
    /// dans le client.
    ///
    /// `SetPoint` ne range que des ancres ; la position reelle naît de
    /// `solve_layout`, du côté de l'arene. Sans ce retour, `GetLeft` et ses
    /// pairs n'ont rien à lire, et un `OnEnter` qui demande de quel côté
    /// ancrer son infobulle meurt avant de rien afficher.
    ///
    /// Un widget absent de la table n'a pas encore ete resolu : les
    /// accesseurs rendent alors `nil`, comme le client pour un cadre jamais
    /// affiche. Un zero serait une mesure, et se comparerait a tort a
    /// `GetScreenWidth() / 2`.
    pub geometrie_resolue: HashMap<String, (f32, f32, f32, f32)>,
}

impl LuaGameState {
    /// TSK-544 / TSK-744 : les lignes du journal, comme le client les numerote -- un
    /// en-tete par groupe (ordre alphabetique des en-tetes, comme WoWee),
    /// puis ses quetes dans l'ordre du serveur, sauf si l'en-tete est replie.
    /// Si `journal_onglet == 2`, affiche les quêtes terminées.
    pub fn lignes_du_journal(&self) -> Vec<LigneDuJournal> {
        let liste = if self.journal_onglet == 2 {
            &self.journal_terminees
        } else {
            &self.journal
        };
        let mut groupes: Vec<(i32, &str, usize)> = Vec::new();
        for (i, q) in liste.iter().enumerate() {
            if !groupes.iter().any(|(g, _, _)| *g == q.groupe) {
                groupes.push((q.groupe, q.entete.as_str(), i));
            }
        }
        groupes.sort_by(|a, b| a.1.cmp(b.1).then(a.0.cmp(&b.0)));
        let mut lignes = Vec::new();
        for (groupe, _, premiere) in groupes {
            lignes.push(LigneDuJournal::Entete { groupe, index_de_quete: premiere });
            if self.journal_replies.contains(&groupe) {
                continue;
            }
            for (i, q) in liste.iter().enumerate() {
                if q.groupe == groupe {
                    lignes.push(LigneDuJournal::Quete(i));
                }
            }
        }
        lignes
    }

    /// La quete d'une ligne (1..), `None` pour un en-tete ou hors bornes.
    pub fn quete_de_la_ligne(&self, ligne: usize) -> Option<&QueteDuJournal> {
        let liste = if self.journal_onglet == 2 {
            &self.journal_terminees
        } else {
            &self.journal
        };
        match self.lignes_du_journal().get(ligne.checked_sub(1)?)? {
            LigneDuJournal::Quete(i) => liste.get(*i),
            LigneDuJournal::Entete { .. } => None,
        }
    }
}

impl Default for LuaGameState {
    fn default() -> Self {
        let player = UnitData {
            exists: true,
            ..Default::default()
        };

        let mut bags = HashMap::new();
        bags.insert(0, vec![None; 16]); // Sac à dos 16 emplacements par défaut

        Self {
            player,
            player_sheet: PlayerSheet::default(),
            combat_rating_ratios: None,
            tables_de_conversion: None,
            sacs_portes: HashMap::new(),
            exigences_de_forme: HashMap::new(),
            equipment: Default::default(),
            target: None,
            focus: None,
            pet: None,
            pet_boutons: [0; 10],
            pet_recharges: HashMap::new(),
            pet_xp: None,
            vitesses_joueur: [None; 9],
            vitesses_familier: [None; 9],
            pet_feuille: None,
            pet_barre: false,
            pet_posture: 0,
            pet_bonheur: 0,
            pet_commande: 0,
            pending_pet_actions: Vec::new(),
            ecurie: None,
            pending_ecurie: Vec::new(),
            pending_ecurie_maitre_a_relister: None,
            pending_pet_autocast: Vec::new(),
            pet_action_en_main: None,
            pet_sorts: Vec::new(),
            pending_pet_set_actions: Vec::new(),
            pet_stop_attack: false,
            totems_a_detruire: Vec::new(),
            refus_de_butin: false,
            refus_de_butin_a_envoyer: None,
            interlocuteur: None,
            units_by_guid: HashMap::new(),
            groupe: Vec::new(),
            groupe_en_ligne: Vec::new(),
            groupe_roles: Vec::new(),
            quete_proposee: 0,
            invocation_proposee: None,
            type_de_groupe: 0,
            groupe_sous: Vec::new(),
            groupe_drapeaux: Vec::new(),
            sous_groupe_local: 0,
            drapeaux_locaux: 0,
            role_local: 0,
            chef_du_groupe: 0,
            disponibilite: None,
            candidats_du_butin: Vec::new(),
            butin_source: 0,
            methode_de_butin: 3,
            maitre_du_butin: 0,
            seuil_de_butin: 2,
            spells_by_id: HashMap::new(),
            spells_by_name: HashMap::new(),
            grimoire: Vec::new(),
            grimoire_sorts: HashMap::new(),
            contexte_de_cout: ContexteDeCout::default(),
            vitesses_de_forme: HashMap::new(),
            barres_de_forme: HashMap::new(),
            formes_connues: Vec::new(),
            sorts_hors_forme: HashMap::new(),
            formes_postures: Default::default(),
            grimoire_a_rafraichir: false,
            touches: Default::default(),
            touches_par_defaut: Default::default(),
            touches_enregistrees: Default::default(),
            jeu_de_touches: 1,
            touches_a_sauver: None,
            actions_demandees: Vec::new(),
            capture_demandee: false,
            xp: 0,
            xp_max: 0,
            xp_repos: 0,
            butin_ouvert: false,
            butin_argent: 0,
            butin_objets: Vec::new(),
            butin_peche: false,
            intentions_butin: Vec::new(),
            jets_de_butin: Vec::new(),
            verrous_de_raid: Vec::new(),
            guilde: GuildeLua::default(),
            totems: Default::default(),
            tir_automatique: None,
            calendrier: CalendrierLua::default(),
            hauts_faits: HautsFaitsLua::default(),
            pending_calendrier: false,
            intentions_calendrier: Vec::new(),
            intentions_guilde: Vec::new(),
            instance_courante: None,
            difficulte_donjon: 0,
            difficulte_raid: 0,
            difficulte_instance: None,
            verrou_propose: None,
            prochain_jet: 1,
            livre_pages: Vec::new(),
            livre_titre: None,
            livre_matiere: None,
            livre_page: 0,
            intentions_livre: Vec::new(),
            intentions_son: Vec::new(),
            prochaine_poignee_son: 0,
            dossiers_des_addons: HashMap::new(),
            ouvertures_livre: Vec::new(),
            amis: Vec::new(),
            ignores: Vec::new(),
            qui: Vec::new(),
            qui_total: 0,
            qui_vers_l_interface: false,
            ami_choisi: 0,
            ignore_choisi: 0,
            intentions_sociales: Vec::new(),
            marques_de_raid: std::collections::HashMap::new(),
            intentions_ticket: Vec::new(),
            enquete_mj: (0, Vec::new(), String::new()),
            tutoriels: [0; 8],
            intentions_tutoriel: Vec::new(),
            heure_du_serveur_unix: 0,
            prochaine_remise_quotidienne: 0,
            reponse_du_mj: None,
            remboursements: HashMap::new(),
            remboursements_demandes: std::collections::HashSet::new(),
            enchantements_temporaires: HashMap::new(),
            durees_objets: HashMap::new(),
            competences_d_objets: HashMap::new(),
            recharges_par_objet: HashMap::new(),
            recharges_par_entree: HashMap::new(),
            annuler_incantation: false,
            effacer_cible: false,
            cible_demandee: None,
            dialogue: DialogueLua::default(),
            intentions_dialogue: Vec::new(),
            journal: Vec::new(),
            journal_replies: Default::default(),
            journal_a_annoncer: false,
            journal_selection: 0,
            journal_a_abandonner: None,
            journal_suivies: Vec::new(),
            quetes_terminees: Default::default(),
            journal_terminees: Vec::new(),
            journal_onglet: 1,
            intentions_journal: Vec::new(),
            banque_ouverte: false,
            sacs_de_banque_achetes: 0,
            prix_des_sacs_de_banque: Vec::new(),
            intentions_banque: Vec::new(),
            marchand_ouvert: false,
            marchand: Vec::new(),
            rachat: Vec::new(),
            intentions_marchand: Vec::new(),
            metier: None,
            metier_selection: 0,
            metier_repetitions: 0,
            intentions_metier: Vec::new(),
            metier_filtre: FiltreMetier::default(),
            metier_filtre_change: false,
            courrier_ouvert: false,
            courriers: Vec::new(),
            courrier_pieces: vec![None; 12],
            courrier_argent: 0,
            courrier_cod: 0,
            intentions_courrier: Vec::new(),
            auras_a_annuler: Vec::new(),
            zone_courante: ZoneLua::default(),
            pistage: PistageLua::default(),
            heure_de_jeu: (12, 0),
            orientation_joueur: 0.0,
            curseur: (512.0, 384.0),
            overlays: Vec::new(),
            zones_explorees: Vec::new(),
            position_joueur_monde: None,
            map_continent: 1, // Kalimdor par défaut
            map_zone: 0,
            map_area_id: 141, // Teldrassil
            cartes: Vec::new(),
            map_id_joueur: 0,
            action_slots: HashMap::new(),
            pending_action_placements: Vec::new(),
            bags,
            money: 10000, // 1 gold initial
            cursor_item: None,
            cursor_bag_slot: None,
            cursor_split_count: None,
            cursor_equipped_bag: None,
            cursor_equipped_slot: None,
            cursor_action: None,
            cursor_livre: None,
            chat_messages: Vec::new(),
            current_time: 0.0,
            framerate: 60.0,
            locale: "frFR".into(),
            pending_casts: Vec::new(),
            familles_creature: HashMap::new(),
            famille_par_creature: HashMap::new(),
            pet_entree: 0,
            nourrissage_attendu: false,
            pending_attaques: Vec::new(),
            pending_actions: Vec::new(),
            pending_chat_messages: Vec::new(),
            pending_played_sounds: Vec::new(),
            pending_item_uses: Vec::new(),
            pending_item_moves: Vec::new(),
            pending_item_splits: Vec::new(),
            pending_item_destroys: Vec::new(),
            pending_bag_equips: Vec::new(),
            pending_autostore_bag: Vec::new(),
            pending_equip_to_slot: Vec::new(),
            pending_autostore_bank: Vec::new(),
            ouvertures_d_objet: Vec::new(),
            papier_cadeau: None,
            pending_wrap: Vec::new(),
            munitions_a_poser: Vec::new(),
            pending_leave_battlefield: None,
            pending_bag_swaps: Vec::new(),
            pending_item_unequips: Vec::new(),
            pending_item_equips: Vec::new(),
            pending_equip_swaps: Vec::new(),
            pending_quit: false,
            pending_logout: false,
            pending_repop: false,
            soigneur_a_confirmer: None,
            pending_spirit_healer: None,
            resurrection_proposee: None,
            pending_resurrect_response: None,
            action_page: 1,
            barres_laterales: [false; 4],
            barres_a_sauver: false,
            page_changee: false,
            binder_guid: 0,
            suivi_demande: None,
            pending_binder_confirm: false,
            music_volume: 0.8,
            sound_volume: 0.8,
            saved_account_name: "".into(),
            realms: Vec::new(),
            characters: Vec::new(),
            selected_character_index: 0,
            char_create_state: CharacterCreateState::default(),
            apparences_creation: HashMap::new(),
            current_glue_screen: "AccountLogin".into(),
            pending_login: None,
            pending_realm_change: None,
            pending_char_select: None,
            char_select_model_frame: None,
            fond_selection: None,
            fond_creation: None,
            char_customize_frame: None,
            server_host: "127.0.0.1".into(),
            server_port: "3724".into(),
            pipeline_mode: "mpq".into(),
            talent_tabs: Vec::new(),
            unspent_talent_points: 0,
            pet_talent_tabs: Vec::new(),
            pet_unspent_talent_points: 0,
            pending_learn_pet_talents: Vec::new(),
            talent_wipe_npc: None,
            pending_talent_wipe_confirm: false,
            num_talent_groups: 1,
            active_talent_group: 1,
            arbres_principaux: Vec::new(),
            rangs_des_groupes: Vec::new(),
            pending_learn_talents: Vec::new(),
            pending_talent_group: None,
            pending_primary_tree: None,
            glyph_sockets: glyphes_wotlk_par_defaut(),
            talent_group_glyphs: vec![glyphes_wotlk_par_defaut(), glyphes_wotlk_par_defaut()],
            pending_char_create: None,
            pending_char_create_cata: None,
            pending_char_delete: None,
            pending_char_rename: None,
            paid_change: None,
            pending_paid_change: None,
            pending_enter_world: false,
            pending_cancel_login: false,
            pending_disconnect: false,
            // Avant la premiere publication de l'hote (`publish_video_modes_system`),
            // une resolution : `UpdateMenuBarTop` la divise au montage.
            screen_resolutions: vec!["1024x768".into()],
            current_resolution: 1,
            refresh_rates: Vec::new(),
            pending_resolution: None,
            skills: Vec::new(),
            factions: Vec::new(),
            pending_faction_requests: Vec::new(),
            selected_skill: 0,
            selected_faction: 0,
            currencies: devises_wotlk_par_defaut(),
            selected_currency: 0,
            lfg: lfg_wotlk_par_defaut(),
            pending_lfg_join: None,
            pending_lfg_leave: false,
            pending_lfr: None,
            pending_lfg_proposal_response: None,
            pending_lfg_roles: None,
            pending_lfg_teleport: None,
            pending_lfg_boot_vote: None,
            pending_lfg_lock_request: Vec::new(),
            current_taxi_npc_guid: None,
            current_taxi_node_id: None,
            taxi_nodes: Vec::new(),
            pending_take_taxi: None,
            current_auctioneer_guid: None,
            hotel_a_fermer: false,
            current_auction_house_id: 1,
            auction_items: Vec::new(),
            auction_total_count: 0,
            auction_owner_items: Vec::new(),
            auction_bidder_items: Vec::new(),
            auction_sell_item: None,
            auction_sorts: HashMap::new(),
            item_prix_vente: HashMap::new(),
            item_pile: HashMap::new(),
            pending_auction_bid: None,
            pending_auction_sell: None,
            pending_auction_cancel: None,
            pending_auction_query: None,
            selected_auction_list_index: 0,
            selected_auction_bidder_index: 0,
            selected_auction_owner_index: 0,
            pending_auction_query_owner: false,
            pending_auction_query_bidder: false,
            auction_page_owner: 0,
            auction_page_bidder: 0,
            auction_surencheres: Vec::new(),
            battleground_types: battlegrounds_wotlk_par_defaut(),
            battlefield_status: [None, None, None, None],
            pvp_stats: PvpStatsLua::default(),
            arena_teams: [None, None, None],
            selected_arena_team: 0,
            duel: None,
            invitation_d_arene: None,
            maitre_d_arene: None,
            joug: JougDHiverLua::default(),
            equipes_d_arene_demandees: [0; 3],
            macros_de_compte: Vec::new(),
            macros_de_personnage: Vec::new(),
            jeux_d_equipement: Vec::new(),
            emplacements_ignores: [false; 19],
            guids_equipes: [0; 19],
            guids_de_sac: HashMap::new(),
            gemmes_par_guid: HashMap::new(),
            proprietes_de_gemme: HashMap::new(),
            enchantements_de_gemme: HashMap::new(),
            sertissage: None,
            barbier: BarbierLua::default(),
            portraits_3d: HashMap::new(),
            cabines: HashMap::new(),
            entraineur: Default::default(),
            intentions_entraineur: Vec::new(),
            styles_de_barbier: Vec::new(),
            courriers_en_attente: Vec::new(),
            posture: 0,
            drapeaux_joueur: 0,
            fourreau: 0,
            marchand_guid: 0,
            intentions_service: Vec::new(),
            dernier_jeu_utilise: (false, String::new()),
            macros_a_ecrire: false,
            transmog: [0; 19],
            transmog_modifiee: false,
            intentions_quest3d: Vec::new(),
            camera_lue: (0.0, 0.0, 0.0, 0.0, 0.0),
            tts_automatique: false,
            textes_originaux: std::collections::HashMap::new(),
            meteo_lue: (0, 0.0),
            heure_lue: 12.0,
            trame_lue: (0.0, 0.0),
            memoire_lue: 0.0,
            profil_lu: Vec::new(),
            permissions_quest3d: std::collections::HashMap::new(),
            opcodes_ecoutes: std::collections::HashSet::new(),
            compteur_de_degats: Vec::new(),
            selected_battleground: 0,
            pending_battlemaster_join: None,
            pending_battlefield_port: None,
            etats_du_monde: HashMap::new(),
            lieu_des_etats: (0, 0, 0),
            ui_etats_du_monde: Vec::new(),
            minuteur_ui: 0,
            scores_de_champ: Vec::new(),
            champ_arene: false,
            equipes_d_arene: Vec::new(),
            vainqueur_du_champ: None,
            positions_de_champ: Vec::new(),
            instances_de_champ: Vec::new(),
            soigneur_de_zone: None,
            intentions_pvp: Vec::new(),
            vehicule: None,
            vehicule_sieges: Vec::new(),
            vehicule_indicateur: (0, String::new(), Vec::new()),
            vehicule_pilote: false,
            intentions_vehicule: Vec::new(),
            canaux: Vec::new(),
            canaux_du_serveur: Vec::new(),
            intentions_canal: Vec::new(),
            intentions_requete: Vec::new(),
            cadavre_a_situer: false,
            lignes_de_chat: Vec::new(),
            retrait_restant_guilde: 0,
            auras_du_familier_a_annuler: Vec::new(),
            self_res_spell: 0,
            mascotte_guid: 0,
            pending_autobank: Vec::new(),
            intentions_emote: Vec::new(),
            canal_selectionne: 0,
            combo: (0, 0),
            runes: [0u8, 0, 1, 1, 2, 2].iter().map(|g| RuneLua { genre: *g, debut: 0.0, duree: 0.0, prete: true }).collect(),
            minuteries_miroir: Default::default(),
            coffre_guilde: Default::default(),
            menaces: HashMap::new(),
            rencontre: Vec::new(),
            compagnons: Vec::new(),
            montures: Vec::new(),
            intentions_compagnon: Vec::new(),
            descente_demandee: false,
            joueur_monte: false,
            glyphe_en_main: None,
            pending_glyph_socket: None,
            runes_a_annoncer: Vec::new(),
            titres: Vec::new(),
            titres_connus: [0; 6],
            titre_choisi: 0,
            intention_titre: None,
            pois_de_quete: HashMap::new(),
            demande_de_pois: false,
            masque_de_phase: 1,
            position_du_cadavre: None,
            lieu_de_liberation: None,
            fin_de_recuperation_du_cadavre: 0.0,
            poi_de_dialogue: None,
            gain_d_xp_actif: true,
            reactions_forcees: Vec::new(),
            niveau_offert_par: None,
            intentions_joueur: Vec::new(),
            commentaire_lfg: None,
            messages_de_champ: Vec::new(),
            sur_un_taxi: false,
            en_vol: false,
            a_la_nage: false,
            en_chute: false,
            noeuds_de_vol: Vec::new(),
            prix_des_trajets: HashMap::new(),
            noms_des_aires: HashMap::new(),
            trade: TradeStateLua::default(),
            pending_initiate_trade: None,
            pending_accept_trade: false,
            pending_begin_trade: false,
            pending_unaccept_trade: false,
            pending_cancel_trade: false,
            pending_set_trade_item: None,
            pending_clear_trade_item: None,
            pending_set_trade_gold: None,
            inspect: InspectStateLua::default(),
            pending_inspect: None,
            pending_clear_inspect: false,
            pending_request_inspect_honor: false,
            geometrie_resolue: HashMap::new(),
            item_templates: HashMap::new(),
            recharges: HashMap::new(),
            recharge_globale: None,
            sorts_a_recharge_globale: None,
        }
    }
}

#[cfg(test)]
mod tests_ecurie {
    use super::*;

    fn f(n: u32, nom: &str) -> FamilierEcurie {
        FamilierEcurie { numero: n, creature: 17, niveau: 10, nom: nom.into() }
    }
    fn ecurie(actif: bool) -> EcurieLua {
        EcurieLua { maitre: 1, emplacements: 2, actif: actif.then(|| f(1, "Actif")), en_ecurie: vec![f(2, "A")], selection: -1, curseur: None }
    }

    #[test]
    fn deposer_l_actif_dans_un_emplacement_vide_le_met_en_ecurie() {
        let mut e = ecurie(true);
        e.ramasser(0);
        assert_eq!(e.cliquer(2), (false, Some(IntentionEcurie::MettreEnEcurie)));
    }
    #[test]
    fn deposer_l_actif_sur_un_emplacement_occupe_echange() {
        let mut e = ecurie(true);
        e.ramasser(0);
        assert_eq!(e.cliquer(1), (false, Some(IntentionEcurie::Echanger(2))));
    }
    #[test]
    fn sans_actif_le_rappel_remplace_l_echange() {
        let mut e = ecurie(false);
        e.ramasser(1);
        assert_eq!(e.cliquer(0), (false, Some(IntentionEcurie::Rappeler(2))));
    }
    #[test]
    fn un_emplacement_non_achete_ne_se_clique_pas_et_le_prix_suit() {
        let mut e = ecurie(true);
        assert_eq!(e.cliquer(3), (false, None));
        assert_eq!(e.prix_du_suivant(), 500_000, "3e emplacement");
        e.emplacements = 4;
        assert_eq!(e.prix_du_suivant(), 0);
    }
    #[test]
    fn cliquer_sans_curseur_selectionne() {
        let mut e = ecurie(true);
        assert_eq!(e.cliquer(1), (true, None));
        assert_eq!(e.selection, 1);
        assert_eq!(e.cliquer(2), (false, None));
    }
}
