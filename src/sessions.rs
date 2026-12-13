//! TSK-990 -- sessions reseau indexees : la session principale (indice 0, `WorldConnection`,
//! `LocalPlayerGuid`) reste telle quelle ; une session secondaire (indice 1) ouvre sa propre
//! connexion au meme royaume avec un autre compte, choisit un personnage et verse ses blocs
//! d'entites dans la meme file `PendingObjectUpdates`, apres arbitrage : une entite vue par deux
//! sessions n'existe qu'une fois dans l'ECS, possedee par la premiere session qui l'a vue.
//!
//! La session secondaire s'ouvre a l'entree en jeu quand `QUEST3D_SESSION2_COMPTE` et
//! `QUEST3D_SESSION2_MDP` sont definis (`QUEST3D_SESSION2_PERSONNAGE` choisit le personnage par
//! son nom, sinon le premier). Son avatar est l'entite `DeLaSession(1)` + `AvatarSecondaire` ;
//! ses entrees et sa camera sont l'objet de TSK-991.
//!
//! TSK-991 etape 4 bis (AzerothCore distant) : la session 2 suit le chemin de la session 1 (meme hote,
//! meme port d'authentification, meme royaume) ; ses refus (mot de passe, `ALREADY_ONLINE`,
//! personnage absent) et sa coupure s'affichent dans la moitie du joueur 2
//! (`quest3d_multi::connexion`), sans toucher la session 1 ; Start la rouvre, B la ferme. Le mot de
//! passe n'est jamais ecrit dans un journal (`IdentifiantsJoueur2` le masque).

use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Mutex;

use bevy::prelude::*;
use quest3d_net::world::update_object::ObjectUpdate;
use quest3d_multi::connexion::{action_du_joueur_2, choisir_le_personnage, erreur_d_authentification, erreur_du_monde, meme_compte, ActionJoueur2, ErreurJoueur2};
use quest3d_net::world::{WorldCommand, WorldEvent, WorldHandle};

/// A quelle session appartient une entite propre a un joueur (avatar, camera, HUD).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeLaSession(pub u8);

/// L'avatar de la session secondaire (un joueur distant aux yeux de la session principale).
#[derive(Component)]
pub struct AvatarSecondaire;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatutDeSession {
    Connexion,
    ChoixDuPersonnage,
    EnJeu { guid: u64 },
    Echec(String),
}

/// Une session secondaire : son compte, son personnage voulu, sa connexion.
pub struct SessionSecondaire {
    pub indice: u8,
    pub compte: String,
    pub personnage: Option<String>,
    /// En echec : le texte montre au joueur 2 (`ErreurJoueur2::texte_avec_invite`).
    pub statut: StatutDeSession,
    /// TSK-991 etape 4 bis : derniere latence mesuree de cette session (`SMSG_PONG`), affichee au joueur 2.
    pub latence_ms: Option<u32>,
    /// TSK-991 etape 3/4 : carte du personnage de cette session (entree en jeu, `SMSG_NEW_WORLD`).
    pub carte: Option<u32>,
    /// TSK-991 etape 4 : creations recues pendant que cette session est sur une autre carte que la
    /// principale (hors de la scene), rejouees quand les deux cartes se rejoignent (le joueur 1
    /// arrive sur la carte du joueur 2) ; retirees a leur sortie de vue. Bornees a `quest3d_multi::routage::HORS_CARTE_MAX`.
    pub hors_carte: HashMap<u64, ObjectUpdate>,
    /// TSK-991 etape 4 ter (ecran partage) : ce que la session voit sur sa carte (creations, positions,
    /// valeurs), rejoue par `carte_2.rs` quand les cartes se separent ou se rejoignent.
    pub memoire: quest3d_multi::cartes::MemoireDeLaSession,
    /// TSK-991 etape 6 : apparence du personnage choisi (nom, race, classe : `UnitName("player")` de
    /// la VM 2), recopiee dans le contexte du joueur 2 par `pile_joueur_2::identite_du_joueur_2_system`.
    pub apparence: Option<crate::net_movement::LocalPlayerAppearance>,
    /// Les recepteurs ne sont pas `Sync` : sous verrou, comme `WorldConnection`.
    pub handle: Mutex<Option<WorldHandle>>,
    pub attente: Mutex<Option<Receiver<Result<WorldHandle, ErreurJoueur2>>>>,
}

impl SessionSecondaire {
    /// Une session qui se connecte (`attente` : le resultat de `ouvrir`) ou deja en echec.
    pub fn nouvelle(indice: u8, compte: String, personnage: Option<String>, statut: StatutDeSession, attente: Option<Receiver<Result<WorldHandle, ErreurJoueur2>>>) -> Self {
        Self { indice, compte, personnage, statut, latence_ms: None, carte: None, hors_carte: HashMap::new(), memoire: Default::default(), apparence: None, handle: Mutex::new(None), attente: Mutex::new(attente) }
    }
}

/// Les sessions du client : la principale (indice 0) n'est pas listee ici, elle vit dans
/// `WorldConnection` ; `secondaires` tient les autres.
#[derive(Resource, Default)]
pub struct Sessions {
    pub secondaires: Vec<SessionSecondaire>,
    /// TSK-991 etape 4 bis : la session 2 a deja ete demandee pour cette entree en jeu (elle n'est
    /// pas rouverte d'elle-meme apres que le joueur 2 l'a fermee).
    pub demandee: bool,
}

impl Sessions {
    /// Le guid du personnage de la session `indice`, une fois en jeu.
    #[allow(dead_code)]
    pub fn guid_de(&self, indice: u8) -> Option<u64> {
        self.secondaires.iter().find(|s| s.indice == indice).and_then(|s| match s.statut {
            StatutDeSession::EnJeu { guid } => Some(guid),
            _ => None,
        })
    }
}

/// Qui voit quelle entite : guid -> masque de sessions (bit i = session i). Le second champ tient
/// les avatars pilotes localement (TSK-991 etape 1) : guid -> session qui le pilote.
#[derive(Resource, Default)]
pub struct Possession(pub HashMap<u64, u8>, pub HashMap<u64, u8>);

impl Possession {
    /// TSK-991 etape 1 : l'avatar `guid` est pilote localement par la session `indice` (ecran
    /// partage). Ses champs ne viennent plus que de cette session, et ses mouvements recus (echo
    /// de ses propres pas relaye par le serveur, de quelque session que ce soit) sont ignores : la
    /// marche locale fait foi. Sans effet a une session (aucun appel).
    pub fn reserver(&mut self, guid: u64, indice: u8) {
        self.1.insert(guid, indice);
    }

    /// Fin de l'ecran partage (ou de la session) : l'avatar redevient une entite ordinaire.
    pub fn liberer(&mut self, guid: u64) {
        self.1.remove(&guid);
    }

    /// La session qui pilote localement l'avatar `guid`, s'il est reserve.
    pub fn reservee(&self, guid: u64) -> Option<u8> {
        self.1.get(&guid).copied()
    }

    /// TSK-1142 : changement de carte (`SMSG_NEW_WORLD`). Le serveur n'envoie aucun `OUT_OF_RANGE` pour les objets
    /// de l'ancienne carte ; tant qu'ils restaient marques, leur `Create` au retour etait ecarte par `arbitrer`
    /// (premiere vue seulement) et les PNJ ne reapparaissaient qu'en entrant dans le rayon de visibilite. Rend la
    /// sortie de tout ce que voyait la session `indice`, sauf `garder` (le joueur).
    pub fn quitter_la_carte(&mut self, indice: u8, garder: u64) -> Option<ObjectUpdate> {
        let guids: Vec<u64> = self.0.iter().filter(|(g, m)| **g != garder && **m & (1 << indice) != 0).map(|(g, _)| *g).collect();
        arbitrer(indice, ObjectUpdate::OutOfRange(guids), self)
    }

    /// La session qui possede l'entite : celle qui la pilote si elle est reservee, sinon la plus
    /// basse qui la voit.
    pub fn proprietaire(&self, guid: u64) -> Option<u8> {
        let masque = self.0.get(&guid).filter(|m| **m != 0)?;
        Some(self.reservee(guid).unwrap_or(masque.trailing_zeros() as u8))
    }
}

fn guid_de(update: &ObjectUpdate) -> Option<u64> {
    match update {
        ObjectUpdate::Create { guid, .. }
        | ObjectUpdate::Movement { guid, .. }
        | ObjectUpdate::Values { guid, .. }
        | ObjectUpdate::Spline { guid, .. }
        | ObjectUpdate::SplineSurTransport { guid, .. }
        | ObjectUpdate::TransportProgress { guid, .. } => Some(*guid),
        ObjectUpdate::OutOfRange(_) => None,
    }
}

/// Arbitre un bloc recu par la session `indice` : rend le bloc a appliquer, ou rien.
/// - `Create` : la premiere session qui voit l'entite la cree ; les autres ne font que s'inscrire.
/// - `OutOfRange` : chaque session se desinscrit ; l'entite ne sort de la scene que quand plus
///   personne ne la voit.
/// - Les mises a jour (`Values`, `Movement`, `Spline`...) ne passent que depuis la session qui
///   possede l'entite (ou pour une entite inconnue).
/// - TSK-991 : les mouvements d'un avatar reserve (pilote localement) ne passent jamais.
pub fn arbitrer(indice: u8, update: ObjectUpdate, possession: &mut Possession) -> Option<ObjectUpdate> {
    let bit = 1u8 << indice;
    match update {
        ObjectUpdate::Create { guid, .. } => {
            let masque = possession.0.entry(guid).or_insert(0);
            let premiere = *masque == 0;
            *masque |= bit;
            premiere.then_some(update)
        }
        ObjectUpdate::OutOfRange(guids) => {
            let mut sorties = Vec::new();
            for guid in guids {
                let Some(masque) = possession.0.get_mut(&guid) else {
                    sorties.push(guid);
                    continue;
                };
                *masque &= !bit;
                if *masque == 0 {
                    possession.0.remove(&guid);
                    sorties.push(guid);
                }
            }
            (!sorties.is_empty()).then_some(ObjectUpdate::OutOfRange(sorties))
        }
        autre => {
            let guid = guid_de(&autre)?;
            let mouvement = matches!(autre, ObjectUpdate::Movement { .. } | ObjectUpdate::Spline { .. } | ObjectUpdate::SplineSurTransport { .. });
            if mouvement && possession.reservee(guid).is_some() {
                return None;
            }
            match possession.proprietaire(guid) {
                Some(p) if p != indice => None,
                _ => Some(autre),
            }
        }
    }
}

/// TSK-991 etape 4 bis : les identifiants du joueur 2, gardes en memoire pour sa reconnexion.
/// Transmis par l'environnement du processus (launcher « Deux joueurs »), jamais ecrits sur disque
/// ni dans un journal : `Debug` masque le mot de passe.
#[derive(Resource, Clone, Default)]
pub struct IdentifiantsJoueur2 {
    pub compte: String,
    pub mdp: Option<String>,
    pub personnage: Option<String>,
}

impl std::fmt::Debug for IdentifiantsJoueur2 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IdentifiantsJoueur2").field("compte", &self.compte).field("mdp", &self.mdp.as_ref().map(|_| "***")).field("personnage", &self.personnage).finish()
    }
}

/// Reglages d'une session secondaire pris dans l'environnement. Un compte sans mot de passe est
/// rendu (`mdp: None`) : le joueur 2 voit alors l'erreur au lieu d'une session absente sans raison.
pub fn session_secondaire_demandee() -> Option<IdentifiantsJoueur2> {
    let compte = quest3d_plateforme::env::var("QUEST3D_SESSION2_COMPTE").ok().filter(|c| !c.trim().is_empty())?;
    let mdp = quest3d_plateforme::env::var("QUEST3D_SESSION2_MDP").ok().filter(|m| !m.is_empty());
    let personnage = quest3d_plateforme::env::var("QUEST3D_SESSION2_PERSONNAGE").ok().filter(|p| !p.trim().is_empty());
    Some(IdentifiantsJoueur2 { compte: compte.trim().to_string(), mdp, personnage })
}

/// TSK-991 : le royaume (id, hote, port monde) rejoint par la session principale.
fn royaume_principal() -> &'static Mutex<Option<(u32, String, u16)>> {
    static R: std::sync::OnceLock<Mutex<Option<(u32, String, u16)>>> = std::sync::OnceLock::new();
    R.get_or_init(|| Mutex::new(None))
}

/// Retient le royaume de la session principale (appele par `net_movement::connect_world`).
pub fn noter_le_royaume_principal(id: u32, hote: &str, port: u16) {
    if let Ok(mut r) = royaume_principal().lock() {
        *r = Some((id, hote.to_string(), port));
    }
}

// TSK-991 (2026-12-02) : choix du royaume et creations hors carte deplaces dans `quest3d-multi`.
pub use quest3d_multi::routage::{choisir_le_royaume, garder_hors_carte};

/// Authentifie le compte sur le meme serveur que la session principale et ouvre sa connexion
/// monde, hors du thread principal.
fn ouvrir(host: String, port: u16, compte: String, mdp: String) -> Receiver<Result<WorldHandle, ErreurJoueur2>> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let resultat = (|| -> Result<WorldHandle, ErreurJoueur2> {
            use quest3d_net::auth::handler::AuthError;
            let auth = quest3d_net::auth::handler::authenticate(&host, port, &compte, &mdp).map_err(|e| {
                let code = match &e {
                    AuthError::LogonChallengeFailed(c) | AuthError::LogonProofFailed(c) => Some(*c),
                    _ => None,
                };
                erreur_d_authentification(code, &e.to_string())
            })?;
            let annonces: Vec<(u32, String)> = auth.realms.iter().map(|r| (r.id as u32, r.address.clone())).collect();
            let principal = royaume_principal().lock().ok().and_then(|r| r.clone());
            let i = choisir_le_royaume(&annonces, principal.as_ref()).ok_or(ErreurJoueur2::AucunRoyaume)?;
            let royaume = &auth.realms[i];
            let (rhost, rport) = royaume
                .address
                .rsplit_once(':')
                .and_then(|(h, p)| p.parse::<u16>().ok().map(|p| (h.to_string(), p)))
                .ok_or_else(|| ErreurJoueur2::Autre(format!("adresse de royaume invalide ({})", royaume.address)))?;
            Ok(quest3d_net::world::spawn(rhost, rport, compte, auth.session_key, royaume.id as u32))
        })();
        let _ = tx.send(resultat);
    });
    rx
}

/// La session 2 (indice 1) pour ces identifiants, vers le serveur de la session 1 : en connexion,
/// ou deja en echec (meme compte que le joueur 1, mot de passe absent) sans rien ouvrir.
fn session_du_joueur_2(id: &IdentifiantsJoueur2, connexion: &crate::connection::ConnectionParams) -> SessionSecondaire {
    let refus = if meme_compte(&connexion.username, &id.compte) {
        Some(ErreurJoueur2::MemeCompteQueLeJoueur1)
    } else if id.mdp.is_none() {
        Some(ErreurJoueur2::MotDePasseManquant)
    } else {
        None
    };
    if let Some(e) = refus {
        warn!("[sessions] session 2 (compte {}) : {}", id.compte, e.texte().replace('\n', " "));
        return SessionSecondaire::nouvelle(1, id.compte.clone(), id.personnage.clone(), StatutDeSession::Echec(e.texte_avec_invite()), None);
    }
    let port = connexion.port.trim().parse::<u16>().unwrap_or(3724);
    info!("[sessions] session secondaire : compte {} sur {}:{port}", id.compte, connexion.host);
    let attente = ouvrir(connexion.host.clone(), port, id.compte.clone(), id.mdp.clone().unwrap_or_default());
    SessionSecondaire::nouvelle(1, id.compte.clone(), id.personnage.clone(), StatutDeSession::Connexion, Some(attente))
}

/// A l'entree en jeu de la session principale, ouvre la session secondaire demandee (une fois).
pub fn ouvrir_la_session_secondaire_system(mut commands: Commands, mut sessions: ResMut<Sessions>, connexion: Option<Res<crate::connection::ConnectionParams>>) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:ouvrir_la_session_secondaire");
    if sessions.demandee || !sessions.secondaires.is_empty() {
        return;
    }
    let Some(id) = session_secondaire_demandee() else { return };
    let Some(connexion) = connexion else { return };
    sessions.demandee = true;
    sessions.secondaires.push(session_du_joueur_2(&id, &connexion));
    commands.insert_resource(id);
}

/// TSK-991 etape 4 bis : la session 2 tombe (refus, coupure) : son avatar est rendu (reserve libere,
/// ce qu'elle seule voyait sort de la scene), sa connexion fermee (le serveur deconnecte son
/// personnage), et le joueur 2 voit l'erreur. La session 1 n'est pas touchee.
fn faire_tomber(session: &mut SessionSecondaire, erreur: &ErreurJoueur2, possession: &mut Possession, en_attente: &mut crate::net_entities::PendingObjectUpdates) {
    warn!("[sessions] session {} (compte {}) : {}", session.indice, session.compte, erreur.texte().replace('\n', " "));
    if let StatutDeSession::EnJeu { guid } = session.statut {
        possession.liberer(guid);
    }
    if let Some(sortie) = possession.quitter_la_carte(session.indice, 0) {
        en_attente.0.push_back(sortie);
    }
    *session.handle.get_mut().unwrap_or_else(|e| e.into_inner()) = None;
    *session.attente.get_mut().unwrap_or_else(|e| e.into_inner()) = None;
    session.hors_carte.clear();
    session.memoire.vider();
    session.carte = None;
    session.latence_ms = None;
    session.statut = StatutDeSession::Echec(erreur.texte_avec_invite());
}

/// TSK-991 etape 4 bis : apres une erreur, Start (manette du joueur 2) rouvre la session 2 avec les
/// memes identifiants ; B la ferme et rend toute la fenetre au joueur 1.
pub fn reconnecter_le_joueur_2_system(
    mut sessions: ResMut<Sessions>,
    entrees: Option<Res<crate::ecran_partage::EntreesJoueur2>>,
    identifiants: Option<Res<IdentifiantsJoueur2>>,
    connexion: Option<Res<crate::connection::ConnectionParams>>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:reconnecter_le_joueur_2");
    let Some(entrees) = entrees else { return };
    let Some(i) = sessions.secondaires.iter().position(|s| s.indice == 1) else { return };
    let en_echec = matches!(sessions.secondaires[i].statut, StatutDeSession::Echec(_));
    match action_du_joueur_2(en_echec, entrees.menu, entrees.retour) {
        ActionJoueur2::Rien => {}
        ActionJoueur2::Abandonner => {
            info!("[sessions] le joueur 2 ferme sa session : le joueur 1 reprend toute la fenetre");
            sessions.secondaires.remove(i);
        }
        ActionJoueur2::Reconnecter => {
            let (Some(id), Some(connexion)) = (identifiants, connexion) else { return };
            info!("[sessions] le joueur 2 se reconnecte (compte {})", id.compte);
            sessions.secondaires[i] = session_du_joueur_2(&id, &connexion);
        }
    }
}

/// Les ressources que le routage de la session 2 met a jour (TSK-991 etape 3).
#[derive(bevy::ecs::system::SystemParam)]
pub struct RoutageParams<'w> {
    pub possession: ResMut<'w, Possession>,
    pub en_attente: ResMut<'w, crate::net_entities::PendingObjectUpdates>,
    pub chat: Option<ResMut<'w, crate::chat_ui::ChatLog>>,
    pub file: Option<ResMut<'w, crate::routage_joueur_2::FileDuJoueur2>>,
    pub contextes: Option<ResMut<'w, crate::contexte_joueur::Contextes>>,
    pub noms: Option<ResMut<'w, crate::net_entities::NameCache>>,
    pub statut_principal: Option<Res<'w, crate::net_shared::WorldStatusRes>>,
    pub etat_2: Option<ResMut<'w, crate::ecran_partage::EtatJoueur2>>,
    /// TSK-991 etape 4 ter : ecran partage actif et file de la carte du joueur 2.
    pub ecran: Option<Res<'w, crate::ecran_partage::EcranPartage>>,
    pub file_2: Option<ResMut<'w, crate::carte_2::FileDeLaCarte2>>,
    /// TSK-991 etape 9 : competences du joueur 2 (fleches de recolte de sa vue) et gabarits d'objets
    /// qu'il a demandes (communs aux deux joueurs).
    pub donnees_2: Option<ResMut<'w, crate::ecran_partage::DonneesJoueur2>>,
    pub gabarits: Option<ResMut<'w, crate::noeuds_recolte::GabaritsObjets>>,
    /// TSK-991 decision 22 : fiches de quete et textes de PNJ demandes par la session 2 (journal et
    /// dialogues de sa VM), communs aux deux joueurs comme les fiches d'objet (`noms`).
    pub fiches: Option<ResMut<'w, crate::journal_lua::FichesDeQuete>>,
    pub textes: Option<ResMut<'w, crate::dialogue_lua::TextesDesPnj>>,
}

/// TSK-991 etape 6 : l'apparence d'un personnage de la liste (comme celle du joueur 1, `net_movement`).
pub fn apparence_du_personnage(p: &quest3d_net::world::CharacterSummary) -> crate::net_movement::LocalPlayerAppearance {
    crate::net_movement::LocalPlayerAppearance {
        race: p.race,
        class: p.class,
        gender: p.gender,
        skin: p.skin,
        face: p.face,
        hair_style: p.hair_style,
        hair_color: p.hair_color,
        facial_hair: p.facial_hair,
        name: p.name.clone(),
        initial_equipment: p.equipment,
    }
}

/// La carte de la session principale, si elle est en jeu.
pub fn carte_principale(statut: Option<&crate::net_shared::WorldStatusRes>) -> Option<u32> {
    match statut.map(|s| &s.0) {
        Some(crate::net_shared::WorldStatus::InWorld { map_id, .. }) => Some(*map_id),
        _ => None,
    }
}

/// Fait vivre la session secondaire : connexion, choix du personnage, puis ses evenements routes
/// (TSK-991 etape 3, `routage_joueur_2`) : blocs d'objets arbitres vers la file commune (apres
/// fusion des champs propres du personnage dans son contexte), evenements du joueur vers
/// `FileDuJoueur2`, le reste ignore. Changement de carte : accuse de reception, objets de
/// l'ancienne carte rendus ; tant que la session 2 est sur une autre carte que la principale,
/// ses objets n'entrent pas dans la scene (coordonnees d'une autre carte, etape 4).
pub fn session_secondaire_system(mut sessions: ResMut<Sessions>, mut r: RoutageParams) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:session_secondaire");
    use crate::routage_joueur_2::{classer, fusionner_les_champs_propres, meme_carte, Destination};
    use quest3d_net::world::update_object::ObjectUpdate;
    let carte_1 = carte_principale(r.statut_principal.as_deref());
    // TSK-991 etape 4 ter : en ecran partage, une autre carte est chargee a part (`carte_2.rs`) : ses
    // objets vont a sa file ; la memoire de la session garde de quoi les rejouer. Sans ecran partage
    // (deux sessions sans vue 2), comme avant : gardes hors de la scene.
    let deux_cartes = r.ecran.as_deref().is_some_and(|e| e.actif) && r.file_2.is_some();
    for session in sessions.secondaires.iter_mut() {
        // TSK-991 etape 4 : les deux cartes se rejoignent (le joueur 1 est arrive sur celle du joueur 2) :
        // ce que la session 2 voyait entre dans la scene.
        if !session.hors_carte.is_empty() && meme_carte(carte_1, session.carte) {
            info!("[sessions] session {} : meme carte que la principale, {} objet(s) rejoue(s)", session.indice, session.hors_carte.len());
            for (_, u) in session.hors_carte.drain() {
                if let Some(u) = arbitrer(session.indice, u, &mut r.possession) {
                    r.en_attente.0.push_back(u);
                }
            }
        }
        let recu = session.attente.get_mut().ok().and_then(|a| a.as_ref().and_then(|rx| rx.try_recv().ok()));
        match recu {
            Some(Ok(handle)) => {
                *session.handle.get_mut().unwrap_or_else(|e| e.into_inner()) = Some(handle);
                *session.attente.get_mut().unwrap_or_else(|e| e.into_inner()) = None;
                session.statut = StatutDeSession::ChoixDuPersonnage;
            }
            Some(Err(e)) => {
                faire_tomber(session, &e, &mut r.possession, &mut r.en_attente);
                continue;
            }
            None => {}
        }
        let mut evenements: VecDeque<WorldEvent> = VecDeque::new();
        let envoyeur = {
            let verrou = session.handle.get_mut().unwrap_or_else(|e| e.into_inner());
            let Some(handle) = verrou.as_ref() else { continue };
            while let Ok(ev) = handle.events_rx.try_recv() {
                evenements.push_back(ev);
            }
            handle.commands_tx.clone()
        };
        for ev in evenements {
            // Relu a chaque evenement : `Connected` et le bloc de creation du personnage arrivent souvent ensemble.
            let guid_session = match session.statut {
                StatutDeSession::EnJeu { guid } => Some(guid),
                _ => None,
            };
            match ev {
                WorldEvent::Characters(personnages) => {
                    // TSK-991 etape 4 bis : un personnage demande et absent est une erreur (plus de repli sur le premier).
                    let noms: Vec<&str> = personnages.iter().map(|p| p.name.as_str()).collect();
                    match choisir_le_personnage(&noms, session.personnage.as_deref()) {
                        Ok(i) => {
                            let p = &personnages[i];
                            info!("[sessions] session {} : personnage {} (0x{:X})", session.indice, p.name, p.guid);
                            session.apparence = Some(apparence_du_personnage(p));
                            let _ = envoyeur.send(WorldCommand::SelectCharacter(p.guid));
                        }
                        Err(e) => {
                            faire_tomber(session, &e, &mut r.possession, &mut r.en_attente);
                            break;
                        }
                    }
                }
                WorldEvent::Connected { player_guid, entry, .. } => {
                    session.statut = StatutDeSession::EnJeu { guid: player_guid };
                    session.carte = Some(entry.map_id);
                    if let Some(e) = r.etat_2.as_mut() {
                        e.position_monde = Some((entry.x, entry.y, entry.z, entry.orientation));
                    }
                    if let Some(c) = r.chat.as_mut() {
                        c.push_system(&format!("Session {} en jeu ({}).", session.indice + 1, session.compte));
                    }
                }
                WorldEvent::ConnectFailed(e) | WorldEvent::Disconnected(e) => {
                    let erreur = erreur_du_monde(&e, guid_session.is_some());
                    faire_tomber(session, &erreur, &mut r.possession, &mut r.en_attente);
                    break;
                }
                WorldEvent::Pong { latency_ms, .. } => {
                    session.latence_ms = Some(latency_ms);
                }
                WorldEvent::TeleportNewWorld { map_id, x, y, z, orientation } => {
                    // Comme la session principale (TSK-760) : le serveur n'acheve le transfert qu'apres l'accuse.
                    let _ = envoyeur.send(WorldCommand::WorldportAck);
                    info!("[sessions] session {} : changement de carte {:?} -> {map_id}", session.indice, session.carte);
                    session.carte = Some(map_id);
                    session.hors_carte.clear();
                    session.memoire.vider();
                    if let Some(e) = r.etat_2.as_mut() {
                        e.position_monde = Some((x, y, z, orientation));
                    }
                    // Ce que la session voyait sur l'ancienne carte (son avatar compris) sort de la scene,
                    // sauf ce que la session 1 voit encore. TSK-991 etape 4 ter : en tete de file, pour que
                    // la sortie passe avant que la carte 2 ne recree l'avatar (meme guid).
                    if let Some(sortie) = r.possession.quitter_la_carte(session.indice, 0) {
                        if deux_cartes {
                            r.en_attente.0.push_front(sortie);
                        } else {
                            r.en_attente.0.push_back(sortie);
                        }
                    }
                }
                WorldEvent::ForcedTeleport { guid, counter, move_time, x, y, z, .. } => {
                    if Some(guid) == guid_session {
                        let _ = envoyeur.send(WorldCommand::TeleportAck { guid, counter, move_time });
                        if let Some(e) = r.etat_2.as_mut() {
                            e.teleportation = Some((x, y, z));
                        }
                    }
                }
                WorldEvent::Object(update) => {
                    if let (Some(g), Some(contextes)) = (guid_session, r.contextes.as_mut()) {
                        if let Some(c) = contextes.du_joueur_mut(session.indice) {
                            fusionner_les_champs_propres(&update, g, &mut c.stats);
                            // TSK-991 decision 22 : son journal de quetes (champs prives de son personnage).
                            crate::routage_joueur_2::fusionner_le_journal_propre(&update, g, &mut c.journal);
                        }
                    }
                    if let (Some(g), Some(d)) = (guid_session, r.donnees_2.as_mut()) {
                        crate::routage_joueur_2::fusionner_les_competences_propres(&update, g, &mut d.competences);
                    }
                    if deux_cartes {
                        session.memoire.retenir(&update);
                    }
                    // Une autre carte : ses coordonnees n'ont pas de sens dans la scene du joueur 1 (etape 4) ;
                    // en ecran partage, elles vont a la carte du joueur 2 (etape 4 ter).
                    if !meme_carte(carte_1, session.carte) {
                        match r.file_2.as_mut().filter(|_| deux_cartes) {
                            Some(file) => {
                                if let Some(u) = arbitrer(session.indice, *update, &mut r.possession) {
                                    file.pousser(u);
                                }
                            }
                            None => garder_hors_carte(&mut session.hors_carte, *update),
                        }
                        continue;
                    }
                    if let Some(u) = arbitrer(session.indice, *update, &mut r.possession) {
                        r.en_attente.0.push_back(u);
                    }
                }
                WorldEvent::ObjectDestroyed { guid, .. } => {
                    let sortie = ObjectUpdate::OutOfRange(vec![guid]);
                    if deux_cartes {
                        session.memoire.retenir(&sortie);
                    }
                    if !meme_carte(carte_1, session.carte) {
                        match r.file_2.as_mut().filter(|_| deux_cartes) {
                            Some(file) => {
                                if let Some(u) = arbitrer(session.indice, sortie, &mut r.possession) {
                                    file.pousser(u);
                                }
                            }
                            None => garder_hors_carte(&mut session.hors_carte, sortie),
                        }
                        continue;
                    }
                    if let Some(u) = arbitrer(session.indice, ObjectUpdate::OutOfRange(vec![guid]), &mut r.possession) {
                        r.en_attente.0.push_back(u);
                    }
                }
                WorldEvent::PlayerName { guid, name } => {
                    if let Some(n) = r.noms.as_mut() {
                        n.players.entry(guid).or_insert(name);
                    }
                }
                WorldEvent::CreatureName { entry, name } => {
                    if let Some(n) = r.noms.as_mut() {
                        n.creatures.entry(entry).or_insert(name);
                    }
                }
                // TSK-991 decision 22 : fiches et textes demandes par la session 2 (sacs, butin, journal et
                // dialogues de sa VM), dans les caches communs.
                WorldEvent::ItemInfo(info) => {
                    if let Some(n) = r.noms.as_mut() {
                        crate::net_movement::ranger_la_fiche_d_objet(n, *info, None);
                    }
                }
                WorldEvent::QuestQueryResponse(fiche) => {
                    if let Some(f) = r.fiches.as_mut() {
                        f.fiches.entry(fiche.quest_id).or_insert(*fiche);
                    }
                }
                WorldEvent::NpcText { text_id, masculin, feminin } => {
                    if let Some(t) = r.textes.as_mut() {
                        t.0.entry(text_id).or_insert((masculin, feminin));
                    }
                }
                // TSK-991 etape 9 : gabarit demande par la session 2 (fleches du joueur 2), commun.
                WorldEvent::GameObjectInfo(info) => {
                    if let Some(g) = r.gabarits.as_mut() {
                        g.par_entree.entry(info.entry).or_insert(*info);
                    }
                }
                autre => match classer(&autre) {
                    Destination::Joueur => {
                        if let Some(f) = r.file.as_mut() {
                            f.pousser(autre);
                        }
                    }
                    Destination::Monde | Destination::Ignore => {}
                },
            }
        }
    }
}

/// Etiquette l'avatar de chaque session secondaire des qu'il est dans la scene. TSK-991 etape 1 :
/// en ecran partage, l'avatar est reserve a sa session (pilote localement : ses mouvements recus
/// sont ignores) et perd son interpolation reseau, qui le ramenait chaque image a la derniere
/// position recue. Hors ecran partage (deux sessions sans vue 2), rien de cela.
#[allow(clippy::too_many_arguments)] // systeme Bevy, un parametre par ressource ou requete
pub fn etiqueter_les_avatars_secondaires_system(
    mut commands: Commands,
    sessions: Res<Sessions>,
    suivis: Res<crate::net_entities::TrackedEntities>,
    ecran: Option<Res<crate::ecran_partage::EcranPartage>>,
    mut possession: ResMut<Possession>,
    deja: Query<(), With<AvatarSecondaire>>,
    deja_tous: Query<Entity, With<AvatarSecondaire>>,
    interpoles: Query<(), (With<AvatarSecondaire>, With<crate::net_entities::MovementInterpolation>)>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:etiqueter_les_avatars_secondaires");
    let partage = ecran.is_some_and(|e| e.actif);
    // TSK-991 etape 4 bis : une session tombee (ou fermee) rend son avatar : s'il reste dans la scene
    // (la session 1 le voit encore), il redevient un joueur ordinaire.
    let en_jeu: Vec<Entity> = sessions
        .secondaires
        .iter()
        .filter_map(|s| match s.statut {
            StatutDeSession::EnJeu { guid } => suivis.0.get(&guid).copied(),
            _ => None,
        })
        .collect();
    for entite in deja_tous.iter().filter(|e| !en_jeu.contains(e)) {
        commands.entity(entite).try_remove::<(DeLaSession, AvatarSecondaire)>();
    }
    for session in &sessions.secondaires {
        let StatutDeSession::EnJeu { guid } = session.statut else { continue };
        if partage && possession.reservee(guid) != Some(session.indice) {
            possession.reserver(guid, session.indice);
        }
        if let Some(&entite) = suivis.0.get(&guid) {
            if !deja.contains(entite) {
                commands.entity(entite).try_insert((DeLaSession(session.indice), AvatarSecondaire));
            }
            if partage && interpoles.contains(entite) {
                commands.entity(entite).remove::<crate::net_entities::MovementInterpolation>();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_net::world::update_object::{ObjectType, UpdateFields};

    fn creation(guid: u64) -> ObjectUpdate {
        ObjectUpdate::Create { guid, object_type: ObjectType::Unit, position: None, fields: UpdateFields::default() }
    }

    fn valeurs(guid: u64) -> ObjectUpdate {
        ObjectUpdate::Values { guid, fields: UpdateFields::default() }
    }

    #[test]
    fn une_entite_vue_par_deux_sessions_n_est_creee_qu_une_fois() {
        let mut p = Possession::default();
        assert!(matches!(arbitrer(0, creation(7), &mut p), Some(ObjectUpdate::Create { guid: 7, .. })));
        assert!(arbitrer(1, creation(7), &mut p).is_none());
        assert_eq!(p.proprietaire(7), Some(0));
        // Les mises a jour viennent de la proprietaire seulement.
        assert!(arbitrer(1, valeurs(7), &mut p).is_none());
        assert!(arbitrer(0, valeurs(7), &mut p).is_some());
        // Une entite inconnue laisse passer sa mise a jour.
        assert!(arbitrer(1, valeurs(9), &mut p).is_some());
        // La sortie de vue n'est appliquee que quand plus personne ne la voit.
        assert!(arbitrer(0, ObjectUpdate::OutOfRange(vec![7]), &mut p).is_none());
        assert_eq!(p.proprietaire(7), Some(1));
        assert!(arbitrer(1, valeurs(7), &mut p).is_some());
        assert!(matches!(arbitrer(1, ObjectUpdate::OutOfRange(vec![7, 8]), &mut p), Some(ObjectUpdate::OutOfRange(g)) if g == vec![7, 8]));
        assert!(p.0.is_empty());
        // Une seule session : tout passe tel quel.
        assert!(arbitrer(0, creation(3), &mut p).is_some());
        assert!(arbitrer(0, valeurs(3), &mut p).is_some());
        assert!(arbitrer(0, ObjectUpdate::OutOfRange(vec![3]), &mut p).is_some());
    }

    /// TSK-991 etape 1 : l'avatar reserve a la session 1 ne recoit plus ses mouvements (ni de la
    /// session 1, ni de la session 0 qui l'a cree) ; ses champs viennent de la session 1 seule.
    #[test]
    fn un_avatar_reserve_ignore_ses_mouvements_et_ses_champs_viennent_de_sa_session() {
        use quest3d_net::world::update_object::Position;
        let mouvement = |guid| ObjectUpdate::Movement { guid, position: Position { x: 0.0, y: 0.0, z: 0.0, orientation: 0.0, transport: None } };
        let mut p = Possession::default();
        // La session 0 voit l'avatar 2 la premiere (le joueur 1 etait en jeu avant).
        assert!(arbitrer(0, creation(2), &mut p).is_some());
        assert!(arbitrer(1, creation(2), &mut p).is_none());
        // Sans reserve : la session 0 possede, ses mouvements passent (comportement d'avant).
        assert!(arbitrer(0, mouvement(2), &mut p).is_some());
        p.reserver(2, 1);
        assert_eq!(p.proprietaire(2), Some(1));
        assert!(arbitrer(0, mouvement(2), &mut p).is_none(), "echo relaye par la session 0");
        assert!(arbitrer(1, mouvement(2), &mut p).is_none(), "echo de sa propre session");
        assert!(arbitrer(0, valeurs(2), &mut p).is_none());
        assert!(arbitrer(1, valeurs(2), &mut p).is_some());
        // Les autres entites ne changent pas.
        assert!(arbitrer(0, creation(5), &mut p).is_some());
        assert!(arbitrer(0, mouvement(5), &mut p).is_some());
        // La session 0 ne le voit plus : l'avatar reste (la session 1 le voit).
        assert!(arbitrer(0, ObjectUpdate::OutOfRange(vec![2]), &mut p).is_none());
        p.liberer(2);
        assert!(arbitrer(1, mouvement(2), &mut p).is_some(), "libere : redevient ordinaire");
    }

    /// TSK-991 etape 3, bout en bout contre le serveur local (deux comptes) : la session 2 entre
    /// en jeu, ses champs prives (vie, XP, inventaire) arrivent dans le contexte du joueur 2, ses
    /// evenements propres passent par sa file, et rien n'est ecrit dans les stats du joueur 1.
    #[test]
    fn la_session_2_remplit_le_contexte_du_joueur_2_bout_en_bout() {
        use quest3d_net::world::{CharCreateRequest, CharCreateResult};
        use quest3d_serveur::{Config, Serveur};
        use std::path::Path;
        use std::time::{Duration, Instant};
        // TSK-1450 : les bases AzerothCore se construisent chez le joueur (absentes du depot public).
        if !Path::new(env!("CARGO_MANIFEST_DIR")).join("tests_data/acore/elwynn.sqlite").exists() {
            eprintln!("tests_data/acore/elwynn.sqlite absent : test ignore");
            return;
        }
        let dossier = std::env::temp_dir().join(format!("quest3d-tsk991-routage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dossier);
        let config = Config {
            port_auth: 0,
            port_monde: 0,
            comptes: vec![("Un".into(), "secret".into()), ("Deux".into(), "secret".into())],
            fichier_des_personnages: dossier.join("personnages.json"),
            base: Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests_data/acore/elwynn.sqlite")),
            ..Config::default()
        };
        let serveur = Serveur::demarrer(config).expect("serveur");
        {
            let auth = quest3d_net::auth::handler::authenticate("127.0.0.1", serveur.port_auth(), "deux", "secret").expect("authentification");
            let mut en_attente = quest3d_net::world::socket::connect_and_enum("127.0.0.1", serveur.port_monde(), "deux", &auth.session_key, 1).expect("monde");
            let demande = CharCreateRequest { name: "Mage".into(), race: 1, class: 8, gender: 0, skin: 1, face: 2, hair_style: 3, hair_color: 4, facial_hair: 5 };
            assert_eq!(en_attente.create_character(&demande).expect("creation"), CharCreateResult::Success);
        }
        let mut app = App::new();
        app.init_resource::<Possession>()
            .init_resource::<crate::net_entities::PendingObjectUpdates>()
            .init_resource::<crate::net_entities::PlayerStats>()
            .init_resource::<crate::net_entities::NameCache>()
            .init_resource::<crate::routage_joueur_2::FileDuJoueur2>()
            .init_resource::<crate::ecran_partage::DonneesJoueur2>()
            .init_resource::<crate::ecran_partage::EtatJoueur2>()
            .init_resource::<crate::chat_ui::ChatLog>()
            .init_resource::<Time>()
            .insert_resource(crate::net_shared::WorldStatusRes(crate::net_shared::WorldStatus::InWorld { player_guid: 0xF00D, map_id: 0 }));
        let mut contextes = crate::contexte_joueur::Contextes::default();
        contextes.ajouter(1, crate::contexte_joueur::ContexteJoueur::neuf(crate::gui_bridge::LuaRuntime::default()));
        app.insert_resource(contextes);
        let mut sessions = Sessions::default();
        let attente = ouvrir("127.0.0.1".into(), serveur.port_auth(), "deux".into(), "secret".into());
        sessions.secondaires.push(SessionSecondaire::nouvelle(1, "deux".into(), Some("mage".into()), StatutDeSession::Connexion, Some(attente)));
        app.insert_resource(sessions);
        app.add_systems(Update, (session_secondaire_system, crate::routage_joueur_2::gestionnaire_du_joueur_2_system).chain());
        let tourner = |app: &mut App, quoi: &str, f: &dyn Fn(&mut App) -> bool| {
            let fin = Instant::now() + Duration::from_secs(15);
            loop {
                app.update();
                if f(app) {
                    return;
                }
                assert!(Instant::now() < fin, "jamais atteint : {quoi}");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        // (vie, vie max, niveau, XP, premiere case du sac) du joueur 2, lus dans son contexte.
        let stats_2 = |app: &App| {
            let c = app.world().resource::<crate::contexte_joueur::Contextes>();
            let s = &c.du_joueur(1).expect("contexte 2").stats;
            // XP a 0 n'est pas envoyee a la creation (champ nul) : le palier du niveau suivant l'est.
            (s.health, s.max_health, s.level, s.next_level_xp, s.backpack_items[0])
        };
        tourner(&mut app, "session 2 en jeu, vie et XP du joueur 2 dans son contexte", &|app| {
            let s = stats_2(app);
            let statut = app.world().resource::<Sessions>().secondaires[0].statut.clone();
            assert!(!matches!(statut, StatutDeSession::Echec(_)), "{statut:?}");
            app.world().resource::<Sessions>().guid_de(1).is_some() && s.0.is_some() && s.3.is_some()
        });
        let (vie, max, niveau, palier, _) = stats_2(&app);
        assert!(palier.is_some_and(|p| p > 0), "XP du niveau suivant : {palier:?}");
        assert!(vie.unwrap() > 0 && max.is_some() && niveau == Some(1), "{:?}", (vie, max, niveau));
        assert_eq!(app.world().resource::<Sessions>().secondaires[0].carte, Some(0));
        // Un objet donne au joueur 2 (commande MJ par sa session) : son inventaire, champ prive, arrive.
        {
            let sessions = app.world().resource::<Sessions>();
            let verrou = sessions.secondaires[0].handle.lock().unwrap();
            verrou.as_ref().unwrap().commands_tx.send(WorldCommand::SendChatMessage { chat_type: 1, language: 7, target: None, text: ".additem 2589 3".into() }).unwrap();
        }
        tourner(&mut app, "objet dans le sac du joueur 2", &|app| stats_2(app).4.is_some_and(|g| g != 0));
        // Le joueur 1 n'a rien recu de la session 2.
        let s1 = app.world().resource::<crate::net_entities::PlayerStats>();
        assert_eq!((s1.health, s1.next_level_xp, s1.backpack_items[0]), (None, None, None));
        // Son avatar est entre dans la scene commune (meme carte que la session principale).
        assert!(app.world().resource::<Possession>().0.contains_key(&app.world().resource::<Sessions>().guid_de(1).unwrap()));
        // TSK-991 decision 22 : la fiche d'un objet demandee par la session 2 (sacs de la VM 2) arrive
        // dans le cache commun des noms.
        {
            let sessions = app.world().resource::<Sessions>();
            let verrou = sessions.secondaires[0].handle.lock().unwrap();
            verrou.as_ref().unwrap().commands_tx.send(WorldCommand::QueryItem { entry: 2589, guid: 0 }).unwrap();
        }
        tourner(&mut app, "fiche de l'objet demandee par la session 2", &|app| app.world().resource::<crate::net_entities::NameCache>().items.contains_key(&2589));
    }

    /// TSK-991 etape 4 ter : en ecran partage, la session 2 qui change de carte accuse le transfert,
    /// rend ce qu'elle voyait en tete de la file commune, note sa position d'arrivee, et ce qu'elle voit
    /// sur la nouvelle carte va a la file de la carte 2 (et a sa memoire), plus a la scene du joueur 1
    /// ni hors carte. Sans ecran partage, comme avant (hors carte).
    #[test]
    fn tsk991_4ter_l_autre_carte_va_a_la_carte_2() {
        for partage in [true, false] {
            let (events_tx, events_rx) = channel();
            let (commands_tx, commands_rx) = channel();
            let mut app = App::new();
            app.init_resource::<Possession>()
                .init_resource::<crate::net_entities::PendingObjectUpdates>()
                .init_resource::<crate::ecran_partage::EtatJoueur2>()
                .init_resource::<crate::carte_2::FileDeLaCarte2>()
                .insert_resource(crate::ecran_partage::EcranPartage { actif: partage })
                .insert_resource(crate::net_shared::WorldStatusRes(crate::net_shared::WorldStatus::InWorld { player_guid: 1, map_id: 0 }));
            let mut session = SessionSecondaire::nouvelle(1, "deux".into(), None, StatutDeSession::EnJeu { guid: 2 }, None);
            session.carte = Some(0);
            *session.handle.get_mut().unwrap() = Some(WorldHandle { events_rx, commands_tx });
            let mut sessions = Sessions::default();
            sessions.secondaires.push(session);
            app.insert_resource(sessions);
            app.add_systems(Update, session_secondaire_system);
            // Sur la carte commune : l'avatar 2 entre dans la scene du joueur 1.
            events_tx.send(WorldEvent::Object(Box::new(creation(2)))).unwrap();
            app.update();
            assert_eq!(app.world().resource::<crate::net_entities::PendingObjectUpdates>().0.len(), 1);
            app.world_mut().resource_mut::<crate::net_entities::PendingObjectUpdates>().0.clear();
            // Transfert vers Kalimdor, puis ce qu'elle y voit.
            events_tx.send(WorldEvent::TeleportNewWorld { map_id: 1, x: 9_900.0, y: 2_500.0, z: 1_300.0, orientation: 0.5 }).unwrap();
            events_tx.send(WorldEvent::Object(Box::new(creation(2)))).unwrap();
            events_tx.send(WorldEvent::Object(Box::new(creation(7)))).unwrap();
            events_tx.send(WorldEvent::ObjectDestroyed { guid: 7, on_death: false }).unwrap();
            app.update();
            assert!(commands_rx.try_iter().any(|c| matches!(c, WorldCommand::WorldportAck)));
            let w = app.world();
            let s = &w.resource::<Sessions>().secondaires[0];
            assert_eq!(s.carte, Some(1));
            let commune = &w.resource::<crate::net_entities::PendingObjectUpdates>().0;
            assert!(matches!(commune.front(), Some(ObjectUpdate::OutOfRange(g)) if g == &vec![2]), "l'avatar quitte la scene du joueur 1 : {commune:?}");
            assert_eq!(commune.len(), 1, "rien de Kalimdor dans la scene du joueur 1");
            let file_2 = &w.resource::<crate::carte_2::FileDeLaCarte2>().0;
            if partage {
                assert_eq!(file_2.len(), 3, "deux creations et une sortie : {file_2:?}");
                assert!(s.hors_carte.is_empty());
                assert!(s.memoire.contient(2) && !s.memoire.contient(7));
                assert_eq!(w.resource::<crate::ecran_partage::EtatJoueur2>().position_monde, Some((9_900.0, 2_500.0, 1_300.0, 0.5)));
            } else {
                assert!(file_2.is_empty(), "sans ecran partage : rien pour la carte 2");
                assert!(s.hors_carte.contains_key(&2) && !s.hors_carte.contains_key(&7));
                assert!(s.memoire.is_empty());
            }
        }
    }

    /// TSK-1142 : apres un changement de carte, un PNJ deja vu avant le depart est recree a son retour.
    #[test]
    fn le_retour_sur_une_carte_recree_les_pnj_deja_vus() {
        let creer = |guid| ObjectUpdate::Create { guid, object_type: quest3d_net::world::update_object::ObjectType::Unit, position: None, fields: Default::default() };
        let mut p = Possession::default();
        assert!(arbitrer(0, creer(7), &mut p).is_some());
        assert!(arbitrer(0, creer(1), &mut p).is_some());
        assert!(arbitrer(0, creer(7), &mut p).is_none(), "deja vu : ecarte sans changement de carte");
        assert!(matches!(p.quitter_la_carte(0, 1), Some(ObjectUpdate::OutOfRange(g)) if g == vec![7]));
        assert!(arbitrer(0, creer(7), &mut p).is_some(), "recree apres le changement de carte");
        assert!(arbitrer(0, creer(1), &mut p).is_none(), "le joueur reste");
    }

    /// TSK-991 etape 4 bis, sans fenetre, contre le serveur local qui simule les refus d'un royaume
    /// distant : mot de passe faux, personnage absent, compte deja en jeu (`ALREADY_ONLINE`), perte
    /// de la seule session 2 (le joueur 1 reste connecte) puis reconnexion a la manette (Start).
    #[test]
    fn tsk991_4bis_les_refus_et_la_coupure_de_la_session_2_s_affichent_au_joueur_2() {
        use quest3d_net::world::{CharCreateRequest, CharCreateResult};
        use quest3d_serveur::{Config, Serveur};
        use std::path::Path;
        use std::time::{Duration, Instant};
        // TSK-1450 : les bases AzerothCore se construisent chez le joueur (absentes du depot public).
        if !Path::new(env!("CARGO_MANIFEST_DIR")).join("tests_data/acore/elwynn.sqlite").exists() {
            eprintln!("tests_data/acore/elwynn.sqlite absent : test ignore");
            return;
        }
        let dossier = std::env::temp_dir().join(format!("quest3d-tsk991-4bis-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dossier);
        let config = Config {
            port_auth: 0,
            port_monde: 0,
            comptes: vec![("Un".into(), "secret".into()), ("Deux".into(), "secret".into())],
            fichier_des_personnages: dossier.join("personnages.json"),
            base: Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests_data/acore/elwynn.sqlite")),
            ..Config::default()
        };
        let serveur = Serveur::demarrer(config).expect("serveur");
        let port_auth = serveur.port_auth();
        for (compte, nom, classe) in [("un", "Guerrier", 1), ("deux", "Mage", 8)] {
            let auth = quest3d_net::auth::handler::authenticate("127.0.0.1", port_auth, compte, "secret").expect("authentification");
            let mut en_attente = quest3d_net::world::socket::connect_and_enum("127.0.0.1", serveur.port_monde(), compte, &auth.session_key, 1).expect("monde");
            let demande = CharCreateRequest { name: nom.into(), race: 1, class: classe, gender: 0, skin: 1, face: 2, hair_style: 3, hair_color: 4, facial_hair: 5 };
            assert_eq!(en_attente.create_character(&demande).expect("creation"), CharCreateResult::Success);
        }
        let app_de_routage = || {
            let mut app = App::new();
            app.init_resource::<Possession>()
                .init_resource::<crate::net_entities::PendingObjectUpdates>()
                .init_resource::<crate::net_entities::NameCache>()
                .init_resource::<crate::routage_joueur_2::FileDuJoueur2>()
                .init_resource::<crate::ecran_partage::EtatJoueur2>()
                .init_resource::<crate::ecran_partage::EntreesJoueur2>()
                .init_resource::<Sessions>();
            app.add_systems(Update, (reconnecter_le_joueur_2_system, session_secondaire_system).chain());
            app
        };
        let statut = |app: &App| app.world().resource::<Sessions>().secondaires[0].statut.clone();
        let attendre = |app: &mut App, quoi: &str, f: &dyn Fn(&StatutDeSession) -> bool| {
            let fin = Instant::now() + Duration::from_secs(15);
            loop {
                app.update();
                if f(&statut(app)) {
                    return statut(app);
                }
                assert!(Instant::now() < fin, "jamais atteint : {quoi} ({:?})", statut(app));
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let echec = |s: &StatutDeSession| matches!(s, StatutDeSession::Echec(_));
        let texte = |s: StatutDeSession| match s {
            StatutDeSession::Echec(t) => t,
            autre => panic!("pas en echec : {autre:?}"),
        };
        let ouvrir_dans = |app: &mut App, compte: &str, mdp: &str, personnage: Option<&str>| {
            let attente = ouvrir("127.0.0.1".into(), port_auth, compte.into(), mdp.into());
            let mut sessions = app.world_mut().resource_mut::<Sessions>();
            sessions.secondaires.clear();
            sessions.secondaires.push(SessionSecondaire::nouvelle(1, compte.into(), personnage.map(str::to_string), StatutDeSession::Connexion, Some(attente)));
        };
        let mut app = app_de_routage();
        // Mot de passe faux : refus du serveur d'authentification, explique au joueur 2.
        ouvrir_dans(&mut app, "deux", "faux", None);
        let t = texte(attendre(&mut app, "refus du mot de passe", &echec));
        assert!(t.contains("mot de passe incorrect") && t.contains("Start : se reconnecter"), "{t}");
        assert!(!t.contains("faux"), "jamais le mot de passe dans le texte");
        // Personnage demande et absent : erreur (plus de repli sur le premier), liste du compte.
        ouvrir_dans(&mut app, "deux", "secret", Some("Pretre"));
        let t = texte(attendre(&mut app, "personnage absent", &echec));
        assert!(t.contains("\"Pretre\" absent") && t.contains("Mage"), "{t}");
        // Le joueur 1 (session principale, hors de cette App) entre en jeu sur son compte.
        let joueur_1 = quest3d_net::world::spawn("127.0.0.1".into(), serveur.port_monde(), "un".into(), quest3d_net::auth::handler::authenticate("127.0.0.1", port_auth, "un", "secret").expect("auth 1").session_key, 1);
        let fin = Instant::now() + Duration::from_secs(15);
        let mut en_jeu_1 = false;
        while !en_jeu_1 {
            while let Ok(ev) = joueur_1.events_rx.try_recv() {
                match ev {
                    WorldEvent::Characters(p) => joueur_1.commands_tx.send(WorldCommand::SelectCharacter(p[0].guid)).unwrap(),
                    WorldEvent::Connected { .. } => en_jeu_1 = true,
                    WorldEvent::ConnectFailed(e) | WorldEvent::Disconnected(e) => panic!("joueur 1 : {e}"),
                    _ => {}
                }
            }
            assert!(Instant::now() < fin, "joueur 1 jamais en jeu");
            std::thread::sleep(Duration::from_millis(5));
        }
        // Le joueur 2 entre en jeu.
        ouvrir_dans(&mut app, "deux", "secret", Some("mage"));
        attendre(&mut app, "session 2 en jeu", &|s| {
            assert!(!matches!(s, StatutDeSession::Echec(_)), "{s:?}");
            matches!(s, StatutDeSession::EnJeu { .. })
        });
        let guid_2 = app.world().resource::<Sessions>().guid_de(1).unwrap();
        // Un second client sur le meme compte : ALREADY_ONLINE, explique.
        let mut autre = app_de_routage();
        ouvrir_dans(&mut autre, "deux", "secret", Some("Mage"));
        let t = texte(attendre(&mut autre, "ALREADY_ONLINE", &echec));
        assert!(t.contains("ALREADY_ONLINE"), "{t}");
        drop(autre);
        // Perte de la seule session 2 : son avatar est rendu, l'erreur affichee, sa connexion fermee.
        let fin = Instant::now() + Duration::from_secs(15);
        while !app.world().resource::<Possession>().0.contains_key(&guid_2) {
            app.update();
            assert!(Instant::now() < fin, "avatar 2 jamais vu");
            std::thread::sleep(Duration::from_millis(5));
        }
        app.world_mut().resource_mut::<Possession>().reserver(guid_2, 1);
        app.world_mut().resource_mut::<crate::net_entities::PendingObjectUpdates>().0.clear();
        {
            let (tx, rx) = channel();
            let (commandes, _ignorees) = channel();
            tx.send(WorldEvent::Disconnected("erreur réseau : fin de flux".into())).unwrap();
            let mut sessions = app.world_mut().resource_mut::<Sessions>();
            *sessions.secondaires[0].handle.get_mut().unwrap() = Some(WorldHandle { events_rx: rx, commands_tx: commandes });
        }
        let t = texte(attendre(&mut app, "coupure", &echec));
        assert!(t.contains("Connexion du joueur 2 perdue"), "{t}");
        let p = app.world().resource::<Possession>();
        assert!(p.reservee(guid_2).is_none() && !p.0.contains_key(&guid_2), "avatar 2 rendu");
        assert!(app.world().resource::<crate::net_entities::PendingObjectUpdates>().0.iter().any(|u| matches!(u, ObjectUpdate::OutOfRange(g) if g.contains(&guid_2))));
        // Reconnexion : Start, avec les identifiants gardes en memoire (le serveur peut garder le
        // personnage quelques instants : on rappuie tant qu'il refuse).
        let id = IdentifiantsJoueur2 { compte: "deux".into(), mdp: Some("secret".into()), personnage: Some("Mage".into()) };
        assert!(!format!("{id:?}").contains("secret"), "Debug masque le mot de passe");
        app.insert_resource(id);
        app.insert_resource(crate::connection::ConnectionParams {
            host: "127.0.0.1".into(),
            port: port_auth.to_string(),
            username: "un".into(),
            password: String::new(),
            custom_data_dir: String::new(),
            pipeline_mode: "mpq".into(),
            mpq_dir: String::new(),
            cdn_product: String::new(),
            cdn_region: String::new(),
            protocole: "3.3.5".into(),
        });
        let fin = Instant::now() + Duration::from_secs(20);
        loop {
            let en_echec = echec(&statut(&app));
            app.world_mut().resource_mut::<crate::ecran_partage::EntreesJoueur2>().menu = en_echec;
            app.update();
            if matches!(statut(&app), StatutDeSession::EnJeu { .. }) {
                break;
            }
            assert!(Instant::now() < fin, "jamais reconnecte ({:?})", statut(&app));
            std::thread::sleep(Duration::from_millis(if en_echec { 300 } else { 5 }));
        }
        // Le joueur 1 n'a jamais ete coupe.
        while let Ok(ev) = joueur_1.events_rx.try_recv() {
            assert!(!matches!(ev, WorldEvent::Disconnected(_) | WorldEvent::ConnectFailed(_)), "joueur 1 coupe : {ev:?}");
        }
        // Meme compte que le joueur 1 : refuse avant toute connexion.
        let connexion = app.world().resource::<crate::connection::ConnectionParams>();
        let meme = session_du_joueur_2(&IdentifiantsJoueur2 { compte: "UN".into(), mdp: Some("secret".into()), personnage: None }, connexion);
        assert!(matches!(&meme.statut, StatutDeSession::Echec(t) if t.contains("meme compte que le joueur 1")));
        let sans_mdp = session_du_joueur_2(&IdentifiantsJoueur2 { compte: "deux".into(), mdp: None, personnage: None }, connexion);
        assert!(matches!(&sans_mdp.statut, StatutDeSession::Echec(t) if t.contains("Mot de passe du joueur 2 absent")));
        let _ = std::fs::remove_dir_all(&dossier);
    }
}
