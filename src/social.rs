//! TSK-658 -- fenetre sociale du FrameXML (`FriendsFrame`) : amis, ignores,
//! recherche « Qui ».
//!
//! Le serveur envoie des GUID et des identifiants ; le FrameXML attend des noms
//! (joueur, classe, zone). Les noms de joueurs viennent de `NameCache`, et ceux
//! qui manquent sont demandes (`CMSG_NAME_QUERY`) puis completes a l'arrivee.
//! Classes, races et zones viennent des tables du client.
//!
//! Dispositions mesurees sur le client monte : `AreaTable.dbc` (36 colonnes)
//! nom en 11,
//! `ChrClasses.dbc` (60 colonnes) nom en 4, `ChrRaces.dbc` (69 colonnes, 3.3.5a,
//! TSK-678) nom en 14 -- le 11 est le nom de fichier, le 13 la faction.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::collections::HashMap;

use bevy::prelude::*;
use quest3d_lua::state::{AmiLua, IntentionSociale, IntentionTicket, JoueurQuiLua, LuaGameState};
use quest3d_net::world::instances::OrdreInstance;
use quest3d_net::world::ticket::EvenementTicket;
use quest3d_formats::dbc::DbcTable;
use quest3d_mpq::MpqSet;
use quest3d_net::world::social::{resultat_ami, Contact, ListeDeContacts, ResultatQui, StatutAmi, CONTACT_AMI, CONTACT_IGNORE};
use quest3d_net::world::WorldCommand;

/// Evenements sociaux du serveur, remplis par `net_movement`.
#[derive(Resource, Default)]
pub struct EvenementsSociaux(pub Vec<EvenementSocial>);

#[derive(Debug, Clone)]
pub enum EvenementSocial {
    Contacts(ListeDeContacts),
    Statut(StatutAmi),
    Qui(ResultatQui),
    /// TSK-660 : ticket MJ.
    Ticket(EvenementTicket),
    /// TSK-779 : reponse a un ordre de groupe, temps de jeu, jet de des.
    Groupe(quest3d_net::world::groupe::EvenementGroupe),
    /// TSK-788 : sauvegardes d'instance, reinitialisation, difficulte.
    Instance(quest3d_net::world::instances::EvenementInstance),
    /// TSK-786 : refus de transfert et messages de declencheur de zone.
    Declencheur(quest3d_net::world::area_trigger::EvenementDeclencheur),
    /// TSK-661 : avis de l'hotel des ventes et refus de commande.
    Hotel(quest3d_net::world::auction::AvisHotel),
    /// TSK-984 lot S : destinataire d'un chuchotement inconnu, reponse d'un `/whois`, ping de minimap d'un coequipier.
    JoueurIntrouvable(String),
    Whois(String),
    PingMinimap { guid: u64, x: f32, y: f32 },
    /// TSK-807 : barre d'actions du familier.
    BarreFamilier(quest3d_net::world::familier::BarreFamilier),
    /// TSK-807 : recharges `(sort, ms)` des sorts du familier.
    RechargesFamilier(Vec<(u32, u32)>),
    ModeFamilier(quest3d_net::world::familier::ModeFamilier),
    /// TSK-992 : nom, retours d'action, apprentissage et echecs du familier.
    Familier(quest3d_net::world::familier::EvenementFamilier),
    /// TSK-993 : messages systeme, chat refuse, MOTD, MJ, heure, tutoriels, canaux.
    Systeme(quest3d_net::world::systeme::EvenementSysteme),
    /// TSK-994 : objets (recharges, durees, enchantements, remboursement, durabilite, butin, marchand).
    Inventaire(quest3d_net::world::inventaire::EvenementInventaire),
    /// TSK-994 suite : `SMSG_OPEN_CONTAINER` resolu en numero de sac (0 sac a dos, 1-4 sacs equipes).
    OuvrirSac(u32),
    /// TSK-989 suite 2 : `SMSG_GAMEOBJECT_PAGETEXT` : le cadre de lecture s'ouvre (titre, support).
    OuvrirPage { titre: String, matiere: u32 },
    /// TSK-807 : liste de l'ecurie et resultat d'un ordre.
    Ecurie(quest3d_net::world::stable::ListeEcurie),
    ResultatEcurie(u8),
}

/// TSK-992 : evenements FrameXML poses pour un retour du familier (`PET_UI_UPDATE`,
/// `PET_SPELL_POWER_UPDATE`...), avec leurs arguments.
pub fn evenements_lua_du_familier(e: &quest3d_net::world::familier::EvenementFamilier) -> Vec<(&'static str, Vec<String>)> {
    use quest3d_net::world::familier::EvenementFamilier as E;
    match e {
        E::NomDuFamilier { .. } => vec![("UNIT_NAME_UPDATE", vec!["pet".into()]), ("PET_UI_UPDATE", vec![])],
        E::SortAppris(s) => vec![("PET_SPELL_POWER_UPDATE", vec![]), ("SPELLS_CHANGED", vec![]), ("LEARNED_SPELL_IN_TAB", vec![s.to_string()])],
        E::SortOublie(_) => vec![("PET_SPELL_POWER_UPDATE", vec![]), ("SPELLS_CHANGED", vec![])],
        E::ConfirmationDOubli { cout, .. } => vec![("CONFIRM_PET_UNLEARN", vec![cout.to_string()])],
        E::Renommable => vec![("PET_RENAMEABLE", vec![])],
        E::Rompu | E::EchecDApprivoisement(_) => vec![("PET_UI_UPDATE", vec![])],
        E::SortRefuse { .. } | E::RetourDAction { .. } | E::NomInvalide(_) => vec![("UI_ERROR_MESSAGE", vec![message_du_familier(e).unwrap_or_default()])],
        E::PointsDeCombo { .. } => vec![("UNIT_COMBO_POINTS", vec!["pet".into()])],
        E::SonDAction { .. } | E::SonDeRenvoi { .. } | E::Guids(_) => Vec::new(),
    }
}

/// TSK-992 : texte francais d'un retour du familier pour le chat (`GlobalStrings` 3.3.5 : `PET_ACTION_*`,
/// `PET_NAME_*`, `PET_TAME_*`), `None` pour les evenements muets.
pub fn message_du_familier(e: &quest3d_net::world::familier::EvenementFamilier) -> Option<String> {
    use quest3d_net::world::familier::EvenementFamilier as E;
    Some(match e {
        E::RetourDAction { message, .. } => match message {
            1 => "Votre familier ne peut pas attaquer une cible morte.".into(),
            2 => "Votre familier ne trouve pas de chemin vers la cible.".into(),
            3 => "Votre familier n'a pas assez de ressource.".into(),
            4 => "Votre familier ne peut pas faire cela.".into(),
            _ => return None,
        },
        E::SortRefuse { resultat, .. } => format!("Le familier ne peut pas lancer ce sort (code {resultat})."),
        E::Rompu => "Votre familier s'est rebelle et vous a quitte.".into(),
        E::NomInvalide(raison) => match raison {
            1 => "Ce nom est invalide.".into(),
            2 => "Le nom ne contient pas de caractere valide.".into(),
            3 => "Le nom est trop court.".into(),
            4 => "Le nom est trop long.".into(),
            5 => "Le nom contient des caracteres mixtes.".into(),
            6 => "Ce nom contient un mot interdit.".into(),
            7 => "Ce nom est reserve.".into(),
            8 => "Le nom contient des lettres consecutives identiques.".into(),
            9 => "Le nom contient trop de voyelles ou de consonnes.".into(),
            _ => "Ce nom est refuse.".into(),
        },
        E::EchecDApprivoisement(raison) => match raison {
            1 => "Cette creature est invalide.".into(),
            2 => "Le niveau de la cible est trop eleve.".into(),
            3 => "La creature est deja apprivoisee.".into(),
            4 => "Vous avez trop de familiers.".into(),
            5 => "Vous avez deja un familier.".into(),
            6 => "La cible est hors de portee.".into(),
            7 => "Cette creature ne peut pas etre apprivoisee.".into(),
            8 => "Vous ne pouvez pas apprivoiser d'animal pour le moment.".into(),
            9 => "La creature est trop eloignee.".into(),
            10 => "La creature est morte.".into(),
            11 => "Vous ne pouvez pas apprivoiser une creature invalide.".into(),
            12 => "Cette creature est trop haut niveau.".into(),
            13 => "Cette famille de creatures ne peut pas etre apprivoisee.".into(),
            _ => "Apprivoisement impossible.".into(),
        },
        E::ConfirmationDOubli { cout, .. } => format!("Desapprendre les talents du familier coute {} po.", cout / 10_000),
        _ => return None,
    })
}

/// TSK-993 suite : `SMSG_USERLIST_ADD/REMOVE/UPDATE` nourrit le roster du canal (`GetChannelRosterInfo`).
/// Le canal du serveur porte le suffixe de zone (« General - Northshire ») : on retrouve le canal
/// rejoint par son nom exact ou par prefixe. Le nom du membre inconnu reste vide jusqu'a sa requete.
pub fn appliquer_le_roster(st: &mut LuaGameState, genre: &quest3d_net::world::systeme::ListeDUtilisateurs, guid: u64, nom: Option<String>, drapeaux: u8, membres: u32, canal: &str) {
    use quest3d_net::world::systeme::ListeDUtilisateurs as L;
    let canal_bas = canal.to_ascii_lowercase();
    let Some(c) = st.canaux.iter_mut().find(|c| {
        let n = c.nom.to_ascii_lowercase();
        n == canal_bas || canal_bas.starts_with(&n)
    }) else { return };
    match genre {
        L::Retire => c.membres.retain(|m| m.0 != guid),
        _ => match c.membres.iter_mut().find(|m| m.0 == guid) {
            Some(m) => {
                m.2 = drapeaux;
                if let Some(nom) = nom {
                    m.1 = nom;
                }
            }
            None => c.membres.push((guid, nom.unwrap_or_default(), drapeaux)),
        },
    }
    c.nombre = membres;
}

/// TSK-994 : evenements FrameXML d'un evenement d'objet.
pub fn evenements_lua_inventaire(e: &quest3d_net::world::inventaire::EvenementInventaire) -> Vec<(&'static str, Vec<String>)> {
    use quest3d_net::world::inventaire::EvenementInventaire as I;
    match e {
        I::RechargeDObjet { .. } => vec![("BAG_UPDATE_COOLDOWN", vec![]), ("ACTIONBAR_UPDATE_COOLDOWN", vec![])],
        I::DureeDObjet { .. } | I::DureeDEnchantement { .. } | I::JournalDEnchantement { .. } => vec![("UNIT_INVENTORY_CHANGED", vec!["player".into()])],
        I::InfosDeRemboursement(_) | I::ResultatDeRemboursement { .. } => vec![("BAG_UPDATE", vec!["0".into()])],
        I::PerteDeDurabilite(_) => vec![("UPDATE_INVENTORY_DURABILITY", vec![]), ("UPDATE_INVENTORY_ALERTS", vec![])],
        I::Competence { .. } => vec![("SKILL_LINES_CHANGED", vec![])],
        I::OuvrirConteneur(_) => vec![("BAG_OPEN", vec!["0".into()])],
        I::CaseDeButinChangee { case, .. } => vec![("LOOT_SLOT_CHANGED", vec![case.to_string()])],
        I::ListeDeButin { .. } | I::ButinNotifie { .. } | I::JetDynamique => Vec::new(),
        I::VentesEnAttente(v) => vec![("AUCTION_OWNED_LIST_UPDATE", vec![v.len().to_string()])],
        I::FormateurAchat { .. } => vec![("TRAINER_UPDATE", vec![])],
        I::FormateurEchec { .. } => vec![("UI_ERROR_MESSAGE", vec![message_inventaire(e, &|_| String::new(), &|_| None).unwrap_or_default()])],
        I::Achat { .. } => vec![("MERCHANT_UPDATE", vec![]), ("BAG_UPDATE", vec!["0".into()])],
        I::Vente { resultat: 0, .. } => vec![("MERCHANT_UPDATE", vec![]), ("BAG_UPDATE", vec!["0".into()])],
        I::Vente { .. } => vec![("UI_ERROR_MESSAGE", vec![message_inventaire(e, &|_| String::new(), &|_| None).unwrap_or_default()])],
        I::NomDObjet { .. } => Vec::new(),
    }
}

/// TSK-994 : ligne de chat (systeme) d'un evenement d'objet ; `None` pour les muets.
pub fn message_inventaire(e: &quest3d_net::world::inventaire::EvenementInventaire, nom_d_objet: &dyn Fn(u32) -> String, nom_joueur: &dyn Fn(u64) -> Option<String>) -> Option<String> {
    use quest3d_net::world::inventaire::{self as inv, EvenementInventaire as I};
    Some(match e {
        I::JournalDEnchantement { lanceur, objet, .. } => match nom_joueur(*lanceur) {
            Some(nom) => format!("{nom} a enchante {}.", nom_d_objet(*objet)),
            None => format!("{} a ete enchante.", nom_d_objet(*objet)),
        },
        I::ResultatDeRemboursement { erreur: 0, detail, .. } => match detail {
            Some(r) if r.argent > 0 => format!("Achat rembourse : {} po {} pa {} pc.", r.argent / 10_000, r.argent % 10_000 / 100, r.argent % 100),
            _ => "Achat rembourse.".into(),
        },
        I::ResultatDeRemboursement { .. } => "Cet achat ne peut pas etre rembourse.".into(),
        I::PerteDeDurabilite(pour_cent) => format!("Votre equipement a perdu {pour_cent} % de durabilite."),
        I::FormateurEchec { raison, .. } => match *raison {
            inv::FORMATEUR_PAS_ASSEZ_D_ARGENT => "Vous n'avez pas assez d'argent.".into(),
            inv::FORMATEUR_PAS_ASSEZ_DE_COMPETENCE => "Votre competence est insuffisante.".into(),
            _ => "Impossible d'apprendre ce sort.".into(),
        },
        I::Vente { resultat, .. } => match *resultat {
            inv::VENTE_OK => return None,
            inv::VENTE_OBJET_INTROUVABLE => "Objet introuvable.".into(),
            inv::VENTE_IMPOSSIBLE => "Le marchand ne veut pas de cet objet.".into(),
            inv::VENTE_MARCHAND_INTROUVABLE => "Marchand introuvable.".into(),
            inv::VENTE_PAS_ASSEZ_D_ARGENT => "Vous n'avez pas assez d'argent.".into(),
            inv::VENTE_PAS_VOTRE_OBJET => "Cet objet n'est pas a vous.".into(),
            inv::VENTE_LIE => "Cet objet est lie et ne peut pas etre vendu.".into(),
            _ => "Vente impossible.".into(),
        },
        I::VentesEnAttente(v) if !v.is_empty() => format!("{} vente(s) aux encheres en attente de paiement.", v.len()),
        _ => return None,
    })
}

/// TSK-993 : evenements FrameXML d'un message systeme (`ZONE_UNDER_ATTACK`, `UI_ERROR_MESSAGE`,
/// `GMRESPONSE_RECEIVED`, `UPDATE_TICKET`, `GROUP_CANCEL`, `CHANNEL_ROSTER_UPDATE`...).
pub fn evenements_lua_systeme(e: &quest3d_net::world::systeme::EvenementSysteme, noms: Option<&NomsDuClient>) -> Vec<(&'static str, Vec<String>)> {
    use quest3d_net::world::systeme::EvenementSysteme as S;
    let zone = |id: u32| noms.and_then(|n| n.zone(id)).map(str::to_string).unwrap_or_else(|| format!("zone {id}"));
    match e {
        S::Notification(t) => vec![("UI_ERROR_MESSAGE", vec![t.clone()])],
        S::ZoneAttaquee(id) => vec![("ZONE_UNDER_ATTACK", vec![zone(*id)])],
        // ChatFrame lit arg4 par `strlen` : texte, auteur, langue, canal, cible, drapeaux comme le chat.
        S::MessageDeDefense { texte, .. } => vec![("CHAT_MSG_SYSTEM", vec![texte.clone(), String::new(), String::new(), String::new(), String::new(), String::new()])],
        S::MauvaiseFaction | S::ChatRestreint(_) | S::PasDansLeGroupe | S::JoueurAmbigu(_) => {
            vec![("UI_ERROR_MESSAGE", vec![messages_systeme(e, noms).pop().unwrap_or_default()])]
        }
        S::StatutDuTicket(_) => vec![("UPDATE_TICKET", vec![])],
        S::ReponseDuMJ { texte_du_ticket, reponses, .. } => vec![("GMRESPONSE_RECEIVED", vec![texte_du_ticket.clone(), reponses.join("\n")])],
        S::BoutonDeReponseDuMJ(b) => vec![("GMRESPONSE_STATUS_UPDATE", vec![(*b as u8).to_string()])],
        S::GroupeAnnule => vec![("PARTY_INVITE_CANCEL", vec![])],
        S::ErreurDeReadyCheck => vec![("READY_CHECK_FINISHED", vec![])],
        S::ChampsDeBatailleTemporises => vec![("UI_ERROR_MESSAGE", vec!["Vous ne pouvez pas encore faire cela.".into()])],
        S::VueDistanteEffacee => Vec::new(),
        S::AvertissementDeTempsDeJeu { genre, secondes } => vec![("PLAY_TIME_WARNING", vec![genre.to_string(), secondes.to_string()])],
        S::Utilisateur { canal, .. } => vec![("CHANNEL_ROSTER_UPDATE", vec![canal.clone()])],
        S::Tutoriels(_) => vec![("TUTORIAL_FLAGS_UPDATE", vec![])],
        _ => Vec::new(),
    }
}

/// TSK-993 : lignes de chat (jaunes, systeme) d'un message systeme ; vide pour les muets.
pub fn messages_systeme(e: &quest3d_net::world::systeme::EvenementSysteme, noms: Option<&NomsDuClient>) -> Vec<String> {
    use quest3d_net::world::systeme::{self as sys, EvenementSysteme as S};
    let zone = |id: u32| noms.and_then(|n| n.zone(id)).map(str::to_string).unwrap_or_else(|| format!("zone {id}"));
    match e {
        S::Motd(lignes) => lignes.iter().filter(|l| !l.is_empty()).map(|l| format!("[Serveur] {l}")).collect(),
        S::Notification(t) => vec![t.clone()],
        S::MessageDuServeur { genre, texte } => vec![match *genre {
            sys::SERVEUR_ARRET_DANS => format!("[SERVEUR] Arret dans {texte}"),
            sys::SERVEUR_REDEMARRAGE_DANS => format!("[SERVEUR] Redemarrage dans {texte}"),
            sys::SERVEUR_ARRET_ANNULE => "[SERVEUR] Arret annule".into(),
            sys::SERVEUR_REDEMARRAGE_ANNULE => "[SERVEUR] Redemarrage annule".into(),
            _ => format!("[SERVEUR] {texte}"),
        }],
        S::ZoneAttaquee(id) => vec![format!("{} est attaquee !", zone(*id))],
        S::MessageDeDefense { texte, .. } => vec![texte.clone()],
        S::MauvaiseFaction => vec!["Cette faction ne vous comprend pas.".into()],
        S::ChatRestreint(raison) => vec![match raison {
            0 => "Les comptes d'essai ne peuvent pas utiliser ce canal.".into(),
            1 => "Vous parlez trop vite. Attendez un instant.".into(),
            2 => "Vous avez ete reduit au silence.".into(),
            _ => "Vous ne pouvez pas parler ici.".into(),
        }],
        S::PasDansLeGroupe => vec!["Vous n'etes pas dans un groupe.".into()],
        S::JoueurAmbigu(nom) => vec![format!("Plusieurs joueurs s'appellent {nom} : precisez le royaume.")],
        S::StatutDuTicket(statut) => vec![match *statut {
            sys::TICKET_MIS_A_JOUR => "Votre ticket a ete mis a jour par un MJ.".into(),
            sys::TICKET_FERME => "Votre ticket a ete clos.".into(),
            sys::TICKET_ENQUETE => "Un MJ aimerait votre avis sur son aide.".into(),
            _ => return Vec::new(),
        }],
        S::ReponseDuMJ { reponses, .. } => reponses.iter().map(|r| format!("[MJ] {r}")).collect(),
        S::ErreurDeReponseDuMJ => vec!["La reponse du MJ n'a pas pu etre lue.".into()],
        S::Expulsion { raison, texte } => vec![match raison {
            1 => "Deconnecte : ce compte est deja connecte.".into(),
            2 => "Deconnecte : triche detectee.".into(),
            3 => "Deconnecte : temps de jeu epuise.".into(),
            _ if !texte.is_empty() => format!("Deconnecte : {texte}"),
            _ => "Deconnecte par le serveur.".into(),
        }],
        S::AvertissementDeTempsDeJeu { secondes, .. } => vec![format!("Temps de jeu : il vous reste {} minute(s).", (*secondes).max(0) / 60)],
        S::GroupeAnnule => vec!["L'invitation de groupe a ete annulee.".into()],
        S::GuildeRefusee(nom) => vec![format!("{nom} a refuse votre invitation de guilde.")],
        S::ErreurDeReadyCheck => vec!["Impossible de lancer la verification : un membre n'a pas repondu.".into()],
        S::ChampsDeBatailleTemporises => vec!["Vous ne pouvez pas encore faire cela.".into()],
        S::VueDistanteEffacee => Vec::new(),
        S::HeureDuServeur { .. } | S::HorlogeDuServeur(_) | S::Fonctions { .. } | S::SeparationDeRoyaume { .. } | S::VersionDuCache(_) | S::Tutoriels(_) | S::BoutonDeReponseDuMJ(_) | S::Utilisateur { .. } | S::Addons { .. } => Vec::new(),
    }
}

/// Noms de zones, classes et races, lus dans le client.
#[derive(Resource, Default)]
pub struct NomsDuClient {
    zones: HashMap<u32, String>,
    classes: HashMap<u32, String>,
    races: HashMap<u32, String>,
    /// TSK-544 : categories de quete (`QuestSort.dbc`), en-tetes du journal
    /// des quetes dont le `zoneOrSort` est negatif.
    categories_de_quete: HashMap<u32, String>,
    /// TSK-544 : aire parente (`AreaTable`, colonne 2), pour remonter d'une
    /// aire a sa zone comme la minicarte (`minimap_lua::zone_lua`).
    parents_de_zone: HashMap<u32, u32>,
    /// TSK-788 : nom et genre (0 monde, 1 donjon, 2 raid, 3 champ de bataille, 4 arene) de `Map.dbc`.
    cartes: HashMap<u32, (String, u32)>,
    /// TSK-688 : les supports de page (`PageTextMaterial.dbc`), nommes comme le
    /// FrameXML les attend (`Parchment`, `Marble`...).
    matieres_de_page: HashMap<u32, String>,
    /// TSK-840 : texte du refus d'une difficulte (`MapDifficulty.dbc`, col. 3 : « You must be at least level 70 to enter. »),
    /// par (carte, difficulte).
    messages_de_difficulte: HashMap<(u32, u32), String>,
}

impl NomsDuClient {
    pub fn carte(&self, id: u32) -> Option<(&str, u32)> {
        self.cartes.get(&id).map(|(n, g)| (n.as_str(), *g))
    }

    pub fn zone(&self, id: u32) -> Option<&str> {
        self.zones.get(&id).map(String::as_str)
    }

    /// Nom de la zone racine d'une aire (Northshire Valley -> Elwynn Forest).
    pub fn zone_racine(&self, mut id: u32) -> Option<&str> {
        for _ in 0..8 {
            match self.parents_de_zone.get(&id) {
                Some(&p) if p != 0 && self.zones.contains_key(&p) => id = p,
                _ => break,
            }
        }
        self.zone(id)
    }

    pub fn categorie_de_quete(&self, id: u32) -> Option<&str> {
        self.categories_de_quete.get(&id).map(String::as_str)
    }

    pub fn message_de_difficulte(&self, carte: u32, difficulte: u32) -> Option<&str> {
        self.messages_de_difficulte.get(&(carte, difficulte)).map(String::as_str)
    }

    pub fn matiere_de_page(&self, id: u32) -> Option<&str> {
        self.matieres_de_page.get(&id).map(String::as_str)
    }

    pub fn classe(&self, id: u32) -> Option<&str> {
        self.classes.get(&id).map(String::as_str)
    }

    pub fn race(&self, id: u32) -> Option<&str> {
        self.races.get(&id).map(String::as_str)
    }

    pub fn load(mpq: &MpqSet) -> Self {
        let lire = |fichier: &str, champs: u32, champ_nom: usize| -> HashMap<u32, String> {
            let Some(t) = mpq.read(&format!("DBFilesClient\\{fichier}")).and_then(|o| DbcTable::parse(&o).ok()) else {
                warn!("[social] {fichier} illisible");
                return HashMap::new();
            };
            if t.field_count as u32 != champs {
                warn!("[social] {fichier} : {} colonnes, {champs} attendues -- noms non lus", t.field_count);
                return HashMap::new();
            }
            (0..t.record_count)
                .filter_map(|i| t.get_row_by_index(i))
                .filter_map(|r| {
                    let n = r.get_string(champ_nom);
                    (!n.is_empty()).then(|| (r.get_u32(0), n.to_string()))
                })
                .collect()
        };
        let noms = Self {
            zones: lire("AreaTable.dbc", CHAMPS_AREA, 11),
            classes: lire("ChrClasses.dbc", CHAMPS_CLASSES, 4),
            races: lire("ChrRaces.dbc", CHAMPS_RACES, 14),
            categories_de_quete: lire("QuestSort.dbc", CHAMPS_QUESTSORT, 1),
            matieres_de_page: lire("PageTextMaterial.dbc", CHAMPS_PAGETEXTMATERIAL, 1),
            cartes: carte_dbc(mpq),
            messages_de_difficulte: mpq
                .read("DBFilesClient\\MapDifficulty.dbc")
                .and_then(|o| DbcTable::parse(&o).ok())
                .map(|t| {
                    (0..t.record_count)
                        .filter_map(|i| t.get_row_by_index(i))
                        // 0 id, 1 carte, 2 difficulte, 3.. message (une colonne par langue, la premiere non vide).
                        .filter_map(|r| (3..19).map(|c| r.get_string(c)).find(|m| !m.is_empty()).map(|m| ((r.get_u32(1), r.get_u32(2)), m.to_string())))
                        .collect()
                })
                .unwrap_or_default(),
            parents_de_zone: mpq
                .read("DBFilesClient\\AreaTable.dbc")
                .and_then(|o| DbcTable::parse(&o).ok())
                .filter(|t| t.field_count as u32 == CHAMPS_AREA)
                .map(|t| {
                    (0..t.record_count)
                        .filter_map(|i| t.get_row_by_index(i))
                        .map(|r| (r.get_u32(0), r.get_u32(2)))
                        .collect()
                })
                .unwrap_or_default(),
        };
        info!(
            "[social] {} zones, {} classes, {} races, {} categories de quete",
            noms.zones.len(), noms.classes.len(), noms.races.len(), noms.categories_de_quete.len()
        );
        noms
    }
}

/// `Map.dbc` : 0 id, 2 genre d'instance, 5 nom localise.
fn carte_dbc(mpq: &MpqSet) -> HashMap<u32, (String, u32)> {
    let Some(t) = mpq.read("DBFilesClient\\Map.dbc").and_then(|o| DbcTable::parse(&o).ok()) else {
        warn!("[social] Map.dbc illisible");
        return HashMap::new();
    };
    (0..t.record_count)
        .filter_map(|i| t.get_row_by_index(i))
        .filter_map(|r| {
            let n = r.get_string(5);
            (!n.is_empty()).then(|| (r.get_u32(0), (n.to_string(), r.get_u32(2))))
        })
        .collect()
}

const CHAMPS_AREA: u32 = 36;
const CHAMPS_CLASSES: u32 = 60;
const CHAMPS_RACES: u32 = 69;
/// QuestSort.dbc : identifiant, nom localise (16 langues + masque).
const CHAMPS_QUESTSORT: u32 = 18;
/// PageTextMaterial.dbc : identifiant, nom du support.
const CHAMPS_PAGETEXTMATERIAL: u32 = 2;

/// Contacts tels que le serveur les connait, avant resolution des noms.
#[derive(Resource, Default)]
pub struct ContactsBruts(pub Vec<Contact>);

fn jeton_de_classe(id: u32) -> &'static str {
    crate::gui_host::get_class_name(id as u8).0
}

/// Recalcule les listes Lua a partir des contacts et des noms connus.
pub fn poser_contacts(
    st: &mut LuaGameState,
    contacts: &[Contact],
    nom_joueur: &dyn Fn(u64) -> Option<String>,
    noms: &NomsDuClient,
) {
    st.amis = contacts
        .iter()
        .filter(|c| c.drapeaux & CONTACT_AMI != 0)
        .map(|c| {
            let en_ligne = c.statut != 0;
            AmiLua {
                guid: c.guid,
                nom: nom_joueur(c.guid).unwrap_or_default(),
                niveau: if en_ligne { c.niveau } else { 0 },
                classe: if en_ligne { noms.classes.get(&c.classe).cloned().unwrap_or_default() } else { String::new() },
                zone: if en_ligne { noms.zones.get(&c.zone).cloned().unwrap_or_default() } else { String::new() },
                en_ligne,
                statut: match c.statut {
                    2 => "<AFK>".into(),
                    4 => "<DND>".into(),
                    _ => String::new(),
                },
                note: c.note.clone(),
            }
        })
        .collect();
    // Le client trie en ligne d'abord, puis par nom.
    st.amis.sort_by(|a, b| b.en_ligne.cmp(&a.en_ligne).then_with(|| a.nom.cmp(&b.nom)));
    st.ignores = contacts
        .iter()
        .filter(|c| c.drapeaux & CONTACT_IGNORE != 0)
        .map(|c| (c.guid, nom_joueur(c.guid).unwrap_or_default()))
        .collect();
}

/// Applique un changement de statut aux contacts bruts. Rend le message
/// systeme a afficher, s'il y en a un (ceux du client : `ERR_FRIEND_*`).
pub fn appliquer_statut(contacts: &mut Vec<Contact>, s: &StatutAmi, nom: &str) -> Option<String> {
    use resultat_ami::*;
    let trouve = contacts.iter().position(|c| c.guid == s.guid && c.drapeaux & CONTACT_AMI != 0);
    match s.resultat {
        ADDED_ONLINE | ADDED_OFFLINE => {
            let c = Contact {
                guid: s.guid,
                drapeaux: CONTACT_AMI,
                note: s.note.clone().unwrap_or_default(),
                statut: if s.resultat == ADDED_ONLINE { s.statut.max(1) } else { 0 },
                zone: s.zone,
                niveau: s.niveau,
                classe: s.classe,
            };
            match trouve {
                Some(i) => contacts[i] = c,
                None => contacts.push(c),
            }
            Some(format!("{nom} a été ajouté à votre liste d'amis."))
        }
        ONLINE => {
            if let Some(i) = trouve {
                let c = &mut contacts[i];
                c.statut = s.statut.max(1);
                c.zone = s.zone;
                c.niveau = s.niveau;
                c.classe = s.classe;
            }
            Some(format!("{nom} vient de se connecter."))
        }
        OFFLINE => {
            if let Some(i) = trouve {
                contacts[i].statut = 0;
            }
            Some(format!("{nom} vient de se déconnecter."))
        }
        REMOVED => {
            contacts.retain(|c| !(c.guid == s.guid && c.drapeaux & CONTACT_AMI != 0));
            Some(format!("{nom} a été retiré de votre liste d'amis."))
        }
        IGNORE_ADDED => {
            contacts.push(Contact { guid: s.guid, drapeaux: CONTACT_IGNORE, ..Default::default() });
            Some(format!("{nom} est maintenant ignoré."))
        }
        IGNORE_REMOVED => {
            contacts.retain(|c| !(c.guid == s.guid && c.drapeaux & CONTACT_IGNORE != 0));
            Some(format!("{nom} n'est plus ignoré."))
        }
        NOT_FOUND | IGNORE_NOT_FOUND => Some("Joueur introuvable.".into()),
        ALREADY => Some(format!("{nom} est déjà dans votre liste d'amis.")),
        IGNORE_ALREADY => Some(format!("{nom} est déjà ignoré.")),
        SELF | IGNORE_SELF => Some("Vous ne pouvez pas vous ajouter vous-même.".into()),
        LIST_FULL => Some("Votre liste d'amis est pleine.".into()),
        IGNORE_FULL => Some("Votre liste d'ignorés est pleine.".into()),
        ENEMY => Some("Vous ne pouvez pas ajouter un joueur de la faction adverse.".into()),
        _ => None,
    }
}

/// Resultats « Qui » en lignes Lua.
pub fn poser_qui(st: &mut LuaGameState, r: &ResultatQui, noms: &NomsDuClient) {
    st.qui_total = r.total;
    st.qui = r
        .joueurs
        .iter()
        .map(|j| JoueurQuiLua {
            nom: j.nom.clone(),
            guilde: j.guilde.clone(),
            niveau: j.niveau,
            race: noms.races.get(&j.race).cloned().unwrap_or_default(),
            classe: noms.classes.get(&j.classe).cloned().unwrap_or_default(),
            zone: noms.zones.get(&j.zone).cloned().unwrap_or_default(),
            jeton_classe: jeton_de_classe(j.classe).into(),
        })
        .collect();
}

/// TSK-1204 : au-dela de ce nombre de resultats, le client 3.3.5a ouvre l'onglet Qui au lieu d'ecrire dans le chat.
const QUI_DANS_LE_CHAT_AU_PLUS: usize = 3;

/// TSK-1204 : ce que le client fait d'un resultat « Qui » quand l'onglet n'est pas ouvert (`SetWhoToUI(0)`) :
/// au plus trois joueurs, une ligne chacun dans le chat (`WHO_LIST_FORMAT`, `WHO_LIST_GUILD_FORMAT`) puis le
/// total (`WHO_NUM_RESULTS`) ; au-dela, rien dans le chat (`None`) : l'onglet s'ouvre.
pub fn lignes_du_qui_pour_le_chat(lua: &quest3d_lua::mlua::Lua, st: &LuaGameState) -> Option<Vec<String>> {
    if st.qui_vers_l_interface || st.qui.len() > QUI_DANS_LE_CHAT_AU_PLUS {
        return None;
    }
    let g = lua.globals();
    let chaine = |cle: &str, repli: &str| g.get::<String>(cle).unwrap_or_else(|_| repli.to_string());
    let format: quest3d_lua::mlua::Function = lua.globals().get::<quest3d_lua::mlua::Table>("string").ok()?.get("format").ok()?;
    let sans_guilde = chaine("WHO_LIST_FORMAT", "|Hplayer:%s|h[%s]|h: Level %d %s %s - %s");
    let avec_guilde = chaine("WHO_LIST_GUILD_FORMAT", "|Hplayer:%s|h[%s]|h: Level %d %s %s <%s> - %s");
    let mut lignes = Vec::new();
    for j in &st.qui {
        let ligne: Option<String> = if j.guilde.is_empty() {
            format.call((sans_guilde.as_str(), j.nom.as_str(), j.nom.as_str(), j.niveau, j.race.as_str(), j.classe.as_str(), j.zone.as_str())).ok()
        } else {
            format.call((avec_guilde.as_str(), j.nom.as_str(), j.nom.as_str(), j.niveau, j.race.as_str(), j.classe.as_str(), j.guilde.as_str(), j.zone.as_str())).ok()
        };
        lignes.extend(ligne);
    }
    // `WHO_NUM_RESULTS` porte une forme plurielle du client (`|4player:players;`), resolue ici.
    let total = chaine("WHO_NUM_RESULTS", "%d |4player:players; total");
    let total = total.replacen("%d", &st.qui_total.to_string(), 1);
    let total = match (total.find("|4"), total.find(';')) {
        (Some(a), Some(b)) if a < b => {
            let (un, plusieurs) = total[a + 2..b].split_once(':').unwrap_or(("", ""));
            format!("{}{}{}", &total[..a], if st.qui_total == 1 { un } else { plusieurs }, &total[b + 1..])
        }
        _ => total,
    };
    lignes.push(total);
    Some(lignes)
}

/// Texte d'une recherche « Qui » : `SendWho` recoit ce que le joueur a tape
/// (« 10-20 », « n-Locki », un nom...). Les bornes de niveau sont lues,
/// le reste part en texte libre, que le serveur compare aux noms.
/// Decoupe un filtre « /qui » en mots, un texte entre guillemets restant d'un bloc (`g-"Les Gardiens"`).
fn mots_du_qui(texte: &str) -> Vec<String> {
    let mut mots = Vec::new();
    let mut courant = String::new();
    let mut entre_guillemets = false;
    for c in texte.chars() {
        match c {
            '"' => entre_guillemets = !entre_guillemets,
            c if c.is_whitespace() && !entre_guillemets => {
                if !courant.is_empty() {
                    mots.push(std::mem::take(&mut courant));
                }
            }
            c => courant.push(c),
        }
    }
    if !courant.is_empty() {
        mots.push(courant);
    }
    mots
}

pub fn commande_qui(texte: &str) -> WorldCommand {
    let mut niveaux = (0u32, 100u32);
    let mut nom = String::new();
    let mut guilde = String::new();
    let mut libre = Vec::new();
    for mot in mots_du_qui(texte) {
        if let Some((a, b)) = mot.split_once('-').filter(|(a, b)| a.parse::<u32>().is_ok() && b.parse::<u32>().is_ok()) {
            niveaux = (a.parse().unwrap(), b.parse().unwrap());
        } else if let Some(n) = mot.strip_prefix("n-") {
            nom = n.to_string();
        } else if let Some(g) = mot.strip_prefix("g-") {
            guilde = g.to_string();
        } else if let Ok(n) = mot.parse::<u32>() {
            niveaux = (n, n);
        } else {
            libre.push(mot);
        }
    }
    WorldCommand::Qui { niveau_min: niveaux.0, niveau_max: niveaux.1, nom, guilde, texte: libre.join(" ") }
}

/// `UPDATE_TICKET` porte (categorie, texte, age, plus vieux ticket, mise a
/// jour, affecte, ouvert par un MJ) -- en jours pour les durees ; sans
/// argument, il n'y a pas de ticket. `UPDATE_GM_STATUS` porte l'etat de la file.
fn tirer_ticket(engine: &quest3d_lua::LuaEngine, t: &EvenementTicket, chat: Option<&mut crate::chat_ui::ChatLog>) {
    use quest3d_lua::mlua::prelude::*;
    let (evt, valeurs) = match t {
        EvenementTicket::Ticket(Some(o)) => {
            let jours = o.age_s as f64 / 86_400.0;
            let texte = engine.lua.create_string(&o.texte).map(LuaValue::String).unwrap_or(LuaValue::Nil);
            let attente = jours + o.attente_h as f64 / 24.0;
            ("UPDATE_TICKET", vec![
                LuaValue::Integer(1), texte, LuaValue::Number(jours),
                LuaValue::Number(attente), LuaValue::Number(0.0), LuaValue::Integer(0), LuaValue::Integer(0),
            ])
        }
        EvenementTicket::Ticket(None) => ("UPDATE_TICKET", vec![]),
        EvenementTicket::Systeme(file) => ("UPDATE_GM_STATUS", vec![LuaValue::Integer(*file as quest3d_lua::mlua::Integer)]),
        EvenementTicket::Resultat { operation, code } => {
            if let Some(chat) = chat {
                chat.push_system(&format!("Ticket MJ ({operation}) : code {code}."));
            }
            // Le client redemande l'etat du ticket apres toute operation.
            engine.state.write().intentions_ticket.push(IntentionTicket::Demander);
            return;
        }
    };
    if let Err(e) = engine.fire_event_with_values(evt, LuaMultiValue::from_vec(valeurs)) {
        warn!("[social] {evt} en echec : {e}");
    }
}

/// TSK-779 -- `PartyResult` du serveur, en texte de `GlobalStrings` (ERR_*).
fn texte_du_resultat_de_groupe(nom: &str, resultat: u32) -> Option<String> {
    Some(match resultat {
        0 => return None,
        1 => format!("Cannot find player '{nom}'."),
        2 => format!("{nom} is not in your party."),
        3 => format!("{nom} is not in your instance."),
        4 => "Your party is full.".to_string(),
        5 => format!("{nom} is already in a group."),
        6 => "You aren't in a party.".to_string(),
        7 => "You are not the party leader.".to_string(),
        8 => "Target is unfriendly.".to_string(),
        9 => format!("{nom} is ignoring you."),
        _ => format!("Group command failed ({resultat})."),
    })
}

/// TSK-779 -- code de `LootMethod` du serveur, depuis le nom de `SetLootMethod`.
fn methode_de_butin(nom: &str) -> Option<u32> {
    match nom.to_ascii_lowercase().as_str() {
        "freeforall" => Some(0),
        "roundrobin" => Some(1),
        "master" => Some(2),
        "group" => Some(3),
        "needbeforegreed" => Some(4),
        _ => None,
    }
}

/// Retire la mise aux des (`source`, `emplacement`) et annonce `CANCEL_LOOT_ROLL`, qui ferme son cadre.
fn clore_un_jet(engine: &quest3d_lua::LuaEngine, source: u64, emplacement: u32) {
    let retire = {
        let mut st = engine.state.write();
        let i = st.jets_de_butin.iter().position(|j| j.source == source && j.emplacement == emplacement);
        i.map(|i| st.jets_de_butin.remove(i))
    };
    if let Some(jet) = retire.filter(|j| j.annonce) {
        if let Err(e) = engine.fire_event("CANCEL_LOOT_ROLL", &[jet.id.to_string().as_str()]) {
            warn!("[social] CANCEL_LOOT_ROLL en echec : {e}");
        }
    }
}

/// TSK-788 : applique une reponse du serveur sur les instances. Rien n'est devine : les
/// echeances et les identifiants de copie sont ceux du paquet.
fn poser_evenement_d_instance(
    engine: &quest3d_lua::LuaEngine,
    ev: quest3d_net::world::instances::EvenementInstance,
    noms: &NomsDuClient,
    chat: Option<&mut crate::chat_ui::ChatLog>,
) {
    use quest3d_net::world::instances::EvenementInstance as E;
    let nom_de = |carte: u32| noms.carte(carte).map_or_else(|| format!("carte {carte}"), |(n, _)| n.to_string());
    let mut evenements: Vec<(&str, Vec<String>)> = Vec::new();
    let mut message = None;
    match ev {
        E::Sauvegardes(v) => {
            let mut st = engine.state.write();
            let maintenant = f64::from(st.current_time);
            st.verrous_de_raid = v
                .into_iter()
                .map(|l| quest3d_lua::state::VerrouDeRaid {
                    carte: l.carte,
                    nom: noms.carte(l.carte).map(|(n, _)| n.to_string()).unwrap_or_default(),
                    instance: l.instance,
                    difficulte: l.difficulte,
                    verrouille: l.verrouille,
                    etendu: l.etendu,
                    fin: maintenant + f64::from(l.reste),
                    raid: noms.carte(l.carte).is_some_and(|(_, genre)| genre == 2),
                })
                .collect();
            evenements.push(("UPDATE_INSTANCE_INFO", vec![]));
        }
        E::Message { genre, carte, reste, verrouille, etendu, .. } => {
            let nom = nom_de(carte);
            if genre == 4 {
                message = Some(if verrouille {
                    format!("Vous etes lie a l'instance {nom}.")
                } else {
                    format!("Bienvenue dans {nom}.")
                });
                evenements.push((
                    "RAID_INSTANCE_WELCOME",
                    vec![nom, reste.to_string(), verrouille.to_string(), etendu.to_string()],
                ));
            } else {
                message = Some(format!("{nom} : reinitialisation dans {} min.", reste.div_ceil(60)));
            }
        }
        E::Reinitialisee { carte } => message = Some(format!("{} a ete reinitialisee.", nom_de(carte))),
        E::ReinitEchec { raison, carte } => {
            let motif = match raison {
                0 => "des joueurs sont encore a l'interieur",
                1 => "des joueurs sont en combat",
                2 => "une zone est occupee",
                _ => "refuse par le serveur",
            };
            message = Some(format!("Impossible de reinitialiser {} : {motif}.", nom_de(carte)));
        }
        E::Difficulte { raid, valeur, .. } => {
            let mut st = engine.state.write();
            if raid {
                st.difficulte_raid = valeur;
            } else {
                st.difficulte_donjon = valeur;
            }
            evenements.push(("PLAYER_DIFFICULTY_CHANGED", vec![]));
            evenements.push(("UPDATE_INSTANCE_INFO", vec![]));
        }
        E::SauvegardeCreee => evenements.push(("UPDATE_INSTANCE_INFO", vec![])),
        // TSK-939.
        E::DifficulteDInstance { difficulte, .. } => {
            let change = {
                let mut st = engine.state.write();
                let change = st.difficulte_instance != Some(difficulte);
                st.difficulte_instance = Some(difficulte);
                change
            };
            if change {
                evenements.push(("PLAYER_DIFFICULTY_CHANGED", vec![]));
                evenements.push(("UPDATE_INSTANCE_INFO", vec![]));
            }
        }
        E::VerrouPropose { delai_ms, rencontres } => {
            {
                let mut st = engine.state.write();
                let maintenant = quest3d_plateforme::time::SystemTime::now().duration_since(quest3d_plateforme::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
                st.verrou_propose = Some((maintenant, delai_ms, rencontres));
            }
            evenements.push(("INSTANCE_LOCK_START", vec![]));
        }
    }
    if let (Some(chat), Some(texte)) = (chat, message) {
        chat.push_system(&texte);
    }
    for (nom, args) in evenements {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        if let Err(e) = engine.fire_event(nom, &args) {
            warn!("[social] {nom} en echec : {e}");
        }
    }
}

/// TSK-938 : le jeton d'unite d'un membre (`player`, `partyN`, `raidN`) pour les evenements.
fn jeton_du_membre(st: &LuaGameState, guid: u64) -> Option<String> {
    if guid == st.player.guid {
        return Some("player".into());
    }
    let i = st.groupe.iter().position(|u| u.guid == guid)?;
    Some(if st.type_de_groupe & 2 != 0 { format!("raid{}", i + 1) } else { format!("party{}", i + 1) })
}

/// TSK-938 : le nom d'un membre, du joueur ou d'un joueur connu du cache.
fn nom_du_membre(st: &LuaGameState, name_cache: &crate::net_entities::NameCache, guid: u64) -> String {
    if guid == st.player.guid {
        return st.player.name.clone();
    }
    st.groupe
        .iter()
        .find(|u| u.guid == guid)
        .map(|u| u.name.clone())
        .or_else(|| name_cache.players.get(&guid).cloned())
        .unwrap_or_else(|| format!("0x{guid:X}"))
}

/// TSK-938 : « 1 Gold, 2 Silver, 3 Copper » comme le client.
fn texte_d_argent(cuivre: u32) -> String {
    let (or, argent, cuivre) = (cuivre / 10_000, (cuivre / 100) % 100, cuivre % 100);
    let mut parts = Vec::new();
    if or > 0 {
        parts.push(format!("{or} Gold"));
    }
    if argent > 0 {
        parts.push(format!("{argent} Silver"));
    }
    if cuivre > 0 || parts.is_empty() {
        parts.push(format!("{cuivre} Copper"));
    }
    parts.join(", ")
}

fn poser_evenement_de_groupe(
    engine: &quest3d_lua::LuaEngine,
    g: quest3d_net::world::groupe::EvenementGroupe,
    name_cache: &crate::net_entities::NameCache,
    chat: Option<&mut crate::chat_ui::ChatLog>,
    auras_unites: Option<&mut crate::auras::AurasDesUnites>,
) {
    use quest3d_lua::mlua::prelude::*;
    use quest3d_net::world::groupe::EvenementGroupe as E;
    match g {
        E::Resultat { nom, resultat, .. } => {
            if let (Some(chat), Some(texte)) = (chat, texte_du_resultat_de_groupe(&nom, resultat)) {
                chat.push_system(&texte);
            }
        }
        E::Invitation { nom } => {
            let valeurs = LuaMultiValue::from_vec(vec![LuaValue::String(engine.lua.create_string(&nom).unwrap())]);
            if let Err(e) = engine.fire_event_with_values("PARTY_INVITE_REQUEST", valeurs) {
                warn!("[social] PARTY_INVITE_REQUEST en echec : {e}");
            }
        }
        E::Refus { nom } => {
            if let Some(chat) = chat {
                chat.push_system(&format!("{nom} declines your group invitation."));
            }
        }
        E::TempsJoue { total, niveau } => {
            let valeurs = LuaMultiValue::from_vec(vec![LuaValue::Integer(total as quest3d_lua::mlua::Integer), LuaValue::Integer(niveau as quest3d_lua::mlua::Integer)]);
            if let Err(e) = engine.fire_event_with_values("TIME_PLAYED_MSG", valeurs) {
                warn!("[social] TIME_PLAYED_MSG en echec : {e}");
            }
        }
        E::Liste { chef, membres, methode_butin, maitre, seuil, role_local, type_de_groupe, sous_groupe_local, drapeaux_locaux } => {
            // Annonces de chat comme le client : arrivee, depart, connexion et
            // deconnexion d'un membre.
            if let Some(chat) = chat {
                let st = engine.state.read();
                let deja: Vec<(u64, bool)> = st.groupe.iter().zip(st.groupe_en_ligne.iter()).map(|(u, o)| (u.guid, *o)).collect();
                let nom_de = |guid: u64| st.groupe.iter().find(|u| u.guid == guid).map(|u| u.name.clone());
                for m in &membres {
                    match deja.iter().find(|(g, _)| *g == m.guid) {
                        None => chat.push_system(&format!("{} joins the party.", m.nom)),
                        Some((_, avant)) if *avant != m.en_ligne => chat.push_system(&format!(
                            "{} has {}.",
                            m.nom,
                            if m.en_ligne { "come online" } else { "gone offline" }
                        )),
                        _ => {}
                    }
                }
                for (guid, _) in &deja {
                    if !membres.iter().any(|m| m.guid == *guid) {
                        if let Some(nom) = nom_de(*guid) {
                            chat.push_system(&format!("{nom} leaves the party."));
                        }
                    }
                }
            }
            let (a_change, chef_change, butin_change, en_ligne_change, raid_change) = {
                let mut st = engine.state.write();
                let en_ligne_avant = st.groupe_en_ligne.clone();
                let raid_avant = (st.type_de_groupe, st.groupe_sous.clone(), st.sous_groupe_local);
                let avant: Vec<u64> = st.groupe.iter().map(|u| u.guid).collect();
                let apres: Vec<u64> = membres.iter().map(|m| m.guid).collect();
                let anciens = std::mem::take(&mut st.groupe);
                st.groupe = membres
                    .iter()
                    .map(|m| {
                        // Un membre deja connu garde ses points de vie.
                        anciens.iter().find(|u| u.guid == m.guid).cloned().map(|mut u| {
                            u.name = m.nom.clone();
                            u
                        }).unwrap_or_else(|| quest3d_lua::UnitData {
                            guid: m.guid,
                            name: m.nom.clone(),
                            exists: true,
                            ..Default::default()
                        })
                    })
                    .collect();
                st.groupe_en_ligne = membres.iter().map(|m| m.en_ligne).collect();
                st.groupe_roles = membres.iter().map(|m| m.role).collect();
                st.role_local = role_local;
                st.groupe_sous = membres.iter().map(|m| m.sous_groupe).collect();
                st.groupe_drapeaux = membres.iter().map(|m| m.drapeaux).collect();
                st.type_de_groupe = type_de_groupe;
                st.sous_groupe_local = sous_groupe_local;
                st.drapeaux_locaux = drapeaux_locaux;
                let chef_change = st.chef_du_groupe != chef;
                let butin_change = (st.methode_de_butin, st.maitre_du_butin, st.seuil_de_butin)
                    != (methode_butin, maitre, seuil);
                st.chef_du_groupe = chef;
                st.methode_de_butin = methode_butin;
                st.maitre_du_butin = maitre;
                st.seuil_de_butin = seuil;
                let en_ligne_change = en_ligne_avant != st.groupe_en_ligne;
                let raid_change = raid_avant != (st.type_de_groupe, st.groupe_sous.clone(), st.sous_groupe_local);
                (avant != apres, chef_change, butin_change, en_ligne_change, raid_change)
            };
            for (evenement, tirer) in [
                ("PARTY_MEMBERS_CHANGED", a_change || chef_change || butin_change || en_ligne_change || raid_change),
                ("RAID_ROSTER_UPDATE", a_change || chef_change || en_ligne_change || raid_change),
                ("PARTY_LEADER_CHANGED", chef_change),
                ("PARTY_LOOT_METHOD_CHANGED", butin_change),
            ] {
                if tirer {
                    if let Err(e) = engine.fire_event_with_values(evenement, LuaMultiValue::new()) {
                        warn!("[social] {evenement} en echec : {e}");
                    }
                }
            }
        }
        E::DebutJet { source, emplacement, objet, nombre, delai_ms, masque } => {
            let info = name_cache.items.get(&objet);
            let mut st = engine.state.write();
            let id = st.prochain_jet;
            st.prochain_jet += 1;
            let fin = f64::from(st.current_time) + f64::from(delai_ms) / 1000.0;
            // Une relance du meme objet remplace la mise aux des precedente.
            st.jets_de_butin.retain(|j| !(j.source == source && j.emplacement == emplacement));
            st.jets_de_butin.push(quest3d_lua::state::JetDeButin {
                id,
                source,
                emplacement,
                objet,
                nom: info.map(|i| i.name.clone()).unwrap_or_default(),
                quantite: nombre,
                qualite: info.map_or(1, |i| i.quality as u32),
                fin,
                delai_ms,
                masque,
                ..Default::default()
            });
        }
        E::VoteDeJet { joueur, tirage, choix, .. } => {
            let nom = name_cache.players.get(&joueur).cloned().unwrap_or_else(|| "Player".to_string());
            if let Some(chat) = chat {
                chat.push_system(&match choix {
                    1 => format!("{nom} rolled Need - {tirage}"),
                    2 => format!("{nom} rolled Greed - {tirage}"),
                    3 => format!("{nom} rolled Disenchant - {tirage}"),
                    _ => format!("{nom} passed."),
                });
            }
        }
        E::JetGagne { source, emplacement, objet, gagnant, tirage, choix } => {
            let nom = name_cache.players.get(&gagnant).cloned().unwrap_or_else(|| "Player".to_string());
            let objet_nom = name_cache.items.get(&objet).map_or_else(|| format!("Item #{objet}"), |i| i.name.clone());
            clore_un_jet(engine, source, emplacement);
            if let Some(chat) = chat {
                let genre = match choix {
                    2 => "Greed",
                    3 => "Disenchant",
                    _ => "Need",
                };
                chat.push_system(&format!("{nom} won [{objet_nom}] ({genre} - {tirage})"));
            }
        }
        E::TousOntPasse { source, emplacement, objet } => {
            let objet_nom = name_cache.items.get(&objet).map_or_else(|| format!("Item #{objet}"), |i| i.name.clone());
            clore_un_jet(engine, source, emplacement);
            if let Some(chat) = chat {
                chat.push_system(&format!("Everyone passed on [{objet_nom}]."));
            }
        }
        E::InvocationProposee { invocateur, zone, delai_ms } => {
            let nom = name_cache.players.get(&invocateur).cloned().unwrap_or_else(|| format!("{invocateur:#x}"));
            let zone = format!("Zone #{zone}");
            let maintenant = f64::from(engine.state.read().current_time);
            engine.state.write().invocation_proposee = Some((invocateur, nom.clone(), zone.clone(), maintenant, f64::from(delai_ms) / 1000.0));
            if let Some(chat) = chat {
                chat.push_system(&format!("{nom} is trying to summon you."));
            }
            if let Err(e) = engine.fire_event_with_values("CONFIRM_SUMMON", LuaMultiValue::new()) {
                warn!("[social] CONFIRM_SUMMON en echec : {e}");
            }
        }
        E::QueteProposee { quete, titre, guid } => {
            let nom = name_cache.players.get(&guid).cloned().unwrap_or_else(|| format!("{guid:#x}"));
            engine.state.write().quete_proposee = quete;
            if let Some(chat) = chat {
                chat.push_system(&format!("{nom} has shared the quest \"{titre}\" with you."));
            }
            // Qui puis quoi, comme le client : `StaticPopup_Show` en tire « %s is starting %s ».
            let valeurs = LuaMultiValue::from_vec(vec![
                LuaValue::String(engine.lua.create_string(&nom).unwrap()),
                LuaValue::String(engine.lua.create_string(&titre).unwrap()),
            ]);
            if let Err(e) = engine.fire_event_with_values("QUEST_ACCEPT_CONFIRM", valeurs) {
                warn!("[social] QUEST_ACCEPT_CONFIRM en echec : {e}");
            }
        }
        E::ResultatPartage { guid, message } => {
            let nom = name_cache.players.get(&guid).cloned().unwrap_or_default();
            if let (Some(chat), Some(texte)) = (chat, quest3d_net::world::groupe::texte_du_partage(&nom, message)) {
                chat.push_system(&texte);
            }
        }
        E::Stats(stats) => {
            // Les auras vont dans la table des auras par unite ; `sync_lua_auras_system` les traduit.
            if let (Some(auras), Some(table)) = (stats.auras.as_ref(), auras_unites) {
                table.0.insert(
                    stats.guid,
                    auras
                        .iter()
                        .map(|a| quest3d_net::world::AuraInfo {
                            slot: a.case,
                            spell_id: a.sort,
                            flags: a.drapeaux,
                            level: 0,
                            stacks: 1,
                            duration_ms: 0,
                            remaining_ms: 0,
                            is_debuff: a.drapeaux & 0x80 != 0,
                            caster_guid: 0,
                        })
                        .collect(),
                );
            }
            let mut a_tirer: Vec<(&str, String)> = Vec::new();
            let en_ligne_change = {
                let mut st = engine.state.write();
                let Some(i) = st.groupe.iter().position(|u| u.guid == stats.guid) else { return };
                let jeton = format!("party{}", i + 1);
                let m = &mut st.groupe[i];
                if let Some(v) = stats.vie.filter(|v| *v != m.health) {
                    m.health = v;
                    a_tirer.push(("UNIT_HEALTH", jeton.clone()));
                }
                if let Some(v) = stats.vie_max.filter(|v| *v != m.max_health) {
                    m.max_health = v;
                    a_tirer.push(("UNIT_MAXHEALTH", jeton.clone()));
                }
                if let Some(t) = stats.type_pouvoir.filter(|t| *t != m.power_type) {
                    m.power_type = t;
                    a_tirer.push(("UNIT_DISPLAYPOWER", jeton.clone()));
                }
                if let Some(v) = stats.pouvoir.map(u32::from).filter(|v| *v != m.power) {
                    m.power = v;
                    a_tirer.push(("UNIT_ENERGY", jeton.clone()));
                }
                if let Some(v) = stats.pouvoir_max.map(u32::from).filter(|v| *v != m.max_power) {
                    m.max_power = v;
                    a_tirer.push(("UNIT_MAXENERGY", jeton.clone()));
                }
                if let Some(v) = stats.niveau.map(u32::from).filter(|v| *v != m.level) {
                    m.level = v;
                    a_tirer.push(("UNIT_LEVEL", jeton.clone()));
                }
                m.is_dead = m.health == 0 && m.max_health > 0;
                match stats.en_ligne {
                    Some(o) if st.groupe_en_ligne.get(i) != Some(&o) => {
                        if let Some(case) = st.groupe_en_ligne.get_mut(i) {
                            *case = o;
                        }
                        Some(o)
                    }
                    _ => None,
                }
            };
            for (evenement, jeton) in &a_tirer {
                if let Err(e) = engine.fire_event_with_values(evenement, LuaMultiValue::from_vec(vec![LuaValue::String(engine.lua.create_string(jeton).unwrap())])) {
                    warn!("[social] {evenement} en echec : {e}");
                }
            }
            if let Some(o) = en_ligne_change {
                let evenement = if o { "PARTY_MEMBER_ENABLE" } else { "PARTY_MEMBER_DISABLE" };
                if let Err(e) = engine.fire_event_with_values(evenement, LuaMultiValue::new()) {
                    warn!("[social] {evenement} en echec : {e}");
                }
            }
        }
        E::Marque { symbole, guid } => {
            {
                let mut st = engine.state.write();
                st.marques_de_raid.retain(|g, i| *g != guid && *i != symbole + 1);
                if guid != 0 {
                    st.marques_de_raid.insert(guid, symbole + 1);
                }
            }
            if let Err(e) = engine.fire_event_with_values("RAID_TARGET_UPDATE", LuaMultiValue::new()) {
                warn!("[social] RAID_TARGET_UPDATE en echec : {e}");
            }
        }
        E::Marques(liste) => {
            {
                let mut st = engine.state.write();
                st.marques_de_raid = liste.into_iter().filter(|(_, g)| *g != 0).map(|(i, g)| (g, i + 1)).collect();
            }
            if let Err(e) = engine.fire_event_with_values("RAID_TARGET_UPDATE", LuaMultiValue::new()) {
                warn!("[social] RAID_TARGET_UPDATE en echec : {e}");
            }
        }
        // TSK-938 : verification de disponibilite (ReadyCheck.lua : READY_CHECK(initiateur,
        // duree), READY_CHECK_CONFIRM(unite, prete), READY_CHECK_FINISHED(interrompue)).
        E::Disponibilite { initiateur } => {
            let nom = {
                let mut st = engine.state.write();
                let maintenant = quest3d_plateforme::time::SystemTime::now().duration_since(quest3d_plateforme::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
                // L'initiateur est pret d'office (coche sur son cadre dans le client).
                st.disponibilite = Some((initiateur, maintenant, std::collections::HashMap::from([(initiateur, true)])));
                nom_du_membre(&st, name_cache, initiateur)
            };
            let valeurs = LuaMultiValue::from_vec(vec![LuaValue::String(engine.lua.create_string(&nom).unwrap()), LuaValue::Integer(30)]);
            if let Err(e) = engine.fire_event_with_values("READY_CHECK", valeurs) {
                warn!("[social] READY_CHECK en echec : {e}");
            }
        }
        E::ReponseDisponibilite { guid, prete } => {
            let jeton = {
                let mut st = engine.state.write();
                if let Some((_, _, reponses)) = st.disponibilite.as_mut() {
                    reponses.insert(guid, prete);
                }
                jeton_du_membre(&st, guid)
            };
            if let Some(jeton) = jeton {
                let valeurs = LuaMultiValue::from_vec(vec![LuaValue::String(engine.lua.create_string(&jeton).unwrap()), LuaValue::Boolean(prete)]);
                if let Err(e) = engine.fire_event_with_values("READY_CHECK_CONFIRM", valeurs) {
                    warn!("[social] READY_CHECK_CONFIRM en echec : {e}");
                }
            }
            if !prete {
                if let Some(chat) = chat {
                    let nom = nom_du_membre(&engine.state.read(), name_cache, guid);
                    chat.push_system(&format!("{nom} is not ready"));
                }
            }
        }
        E::FinDisponibilite => {
            engine.state.write().disponibilite = None;
            let valeurs = LuaMultiValue::from_vec(vec![LuaValue::Boolean(false)]);
            if let Err(e) = engine.fire_event_with_values("READY_CHECK_FINISHED", valeurs) {
                warn!("[social] READY_CHECK_FINISHED en echec : {e}");
            }
        }
        E::Chef { nom } => {
            {
                let mut st = engine.state.write();
                let guid = if st.player.name.eq_ignore_ascii_case(&nom) {
                    Some(st.player.guid)
                } else {
                    st.groupe.iter().find(|u| u.name.eq_ignore_ascii_case(&nom)).map(|u| u.guid)
                };
                if let Some(guid) = guid {
                    st.chef_du_groupe = guid;
                }
            }
            if let Some(chat) = chat {
                chat.push_system(&format!("{nom} is now the group leader."));
            }
            if let Err(e) = engine.fire_event_with_values("PARTY_LEADER_CHANGED", LuaMultiValue::new()) {
                warn!("[social] PARTY_LEADER_CHANGED en echec : {e}");
            }
        }
        E::MiseAJourReelle { chef, .. } => {
            let change = {
                let mut st = engine.state.write();
                let change = chef != 0 && st.chef_du_groupe != chef;
                if change {
                    st.chef_du_groupe = chef;
                }
                change
            };
            if change {
                if let Err(e) = engine.fire_event_with_values("PARTY_LEADER_CHANGED", LuaMultiValue::new()) {
                    warn!("[social] PARTY_LEADER_CHANGED en echec : {e}");
                }
            }
        }
        E::RaidSeulement { reste_ms, raison } => {
            // Raison 1 : zone reservee aux raids ; le joueur sera teleporte au bout du delai.
            if let Some(chat) = chat {
                let secondes = reste_ms / 1000;
                let texte = match raison {
                    1 => format!("You must be in a raid group to enter this instance. You will be teleported out in {secondes} seconds."),
                    2 => format!("This instance requires a raid group of the right size. You will be teleported out in {secondes} seconds."),
                    _ => format!("You will be teleported out of this instance in {secondes} seconds."),
                };
                chat.push_system(&texte);
            }
        }
        E::CandidatsDuButin(liste) => {
            engine.state.write().candidats_du_butin = liste;
            if let Err(e) = engine.fire_event_with_values("OPEN_MASTER_LOOT_LIST", LuaMultiValue::new()) {
                warn!("[social] OPEN_MASTER_LOOT_LIST en echec : {e}");
            }
        }
        E::ArgentDuButin { montant, seul } => {
            let texte = if seul {
                format!("You loot {}", texte_d_argent(montant))
            } else {
                format!("Your share of the loot is {}", texte_d_argent(montant))
            };
            if let Some(chat) = chat {
                chat.push_system(&texte);
            }
            let valeurs = LuaMultiValue::from_vec(vec![LuaValue::String(engine.lua.create_string(&texte).unwrap())]);
            if let Err(e) = engine.fire_event_with_values("CHAT_MSG_MONEY", valeurs) {
                warn!("[social] CHAT_MSG_MONEY en echec : {e}");
            }
        }
        E::ArgentRetire => {
            engine.state.write().butin_argent = 0;
            let valeurs = LuaMultiValue::from_vec(vec![LuaValue::Integer(1)]);
            if let Err(e) = engine.fire_event_with_values("LOOT_SLOT_CLEARED", valeurs) {
                warn!("[social] LOOT_SLOT_CLEARED en echec : {e}");
            }
        }
        E::ButinRelache { .. } => {
            // Le serveur confirme la fermeture : l'interface l'a deja fermee de son cote.
        }
        E::Dissous => {
            {
                let mut st = engine.state.write();
                st.marques_de_raid.clear();
                st.groupe.clear();
                st.groupe_en_ligne.clear();
                st.groupe_roles.clear();
                st.role_local = 0;
                st.groupe_sous.clear();
                st.groupe_drapeaux.clear();
                st.type_de_groupe = 0;
                st.sous_groupe_local = 0;
                st.drapeaux_locaux = 0;
                st.chef_du_groupe = 0;
                st.maitre_du_butin = 0;
            }
            for evenement in ["PARTY_MEMBERS_CHANGED", "PARTY_LEADER_CHANGED", "RAID_ROSTER_UPDATE"] {
                if let Err(e) = engine.fire_event_with_values(evenement, LuaMultiValue::new()) {
                    warn!("[social] {evenement} en echec : {e}");
                }
            }
            if let Some(chat) = chat {
                chat.push_system("You leave the group.");
            }
        }
        E::Jet { min, max, jet, guid } => {
            if let Some(chat) = chat {
                let nom = name_cache.players.get(&guid).cloned().unwrap_or_else(|| "Quelqu'un".to_string());
                chat.push_system(&format!("{nom} rolls {jet} ({min}-{max})."));
            }
        }
    }
}

/// Le systeme : evenements serveur vers le Lua, intentions Lua vers le serveur.
/// TSK-1001 : ce qu'Echap defait (incantation, canalisation, cible), regroupe (limite de 16 parametres).
#[derive(bevy::ecs::system::SystemParam)]
pub struct AnnulationParams<'w> {
    pub incantation: Option<ResMut<'w, crate::spell_mechanics::PlayerCastingState>>,
    pub cible: Option<ResMut<'w, crate::combat_target::CurrentTarget>>,
    pub canaux: Option<Res<'w, crate::spell_mechanics::ActiveChannels>>,
}

#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn sync_social_system(
    mut evenements: ResMut<EvenementsSociaux>,
    mut contacts: ResMut<ContactsBruts>,
    noms: Option<Res<NomsDuClient>>,
    name_cache: Res<crate::net_entities::NameCache>,
    world_conn: Option<Res<crate::net_movement::WorldConnection>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut chat_log: Option<ResMut<crate::chat_ui::ChatLog>>,
    mut noms_attendus: Local<std::collections::HashSet<u64>>,
    mut premiere: Local<bool>,
    position: Option<Res<crate::net_movement::PlayerWorldPos>>,
    statut: Option<Res<crate::net_movement::WorldStatusRes>>,
    mut annulation: AnnulationParams,
    guid_local: Option<Res<crate::net_movement::LocalPlayerGuid>>,
    mut butin: Local<(u32, u64)>,
    mut auras_unites: Option<ResMut<crate::auras::AurasDesUnites>>,
) {
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };
    let vide = NomsDuClient::default();
    let noms = noms.as_deref().unwrap_or(&vide);
    let envoyer = |c: WorldCommand| {
        if let Some(conn) = world_conn.as_ref() {
            conn.send(c);
        }
    };

    // Le client demande la liste a l'entree en jeu.
    if !*premiere {
        *premiere = true;
        envoyer(WorldCommand::DemanderContacts);
    }

    let guid_de = |nom: &str| name_cache.players.iter().find(|(_, n)| n.eq_ignore_ascii_case(nom)).map(|(g, _)| *g);
    let intentions = std::mem::take(&mut engine.state.write().intentions_sociales);
    for i in intentions {
        info!("[social] demande : {i:?}");
        use quest3d_net::world::groupe::OrdreGroupe as G;
        let ordre = match &i {
            IntentionSociale::InviterGroupe(n) => Some(G::Inviter(n.clone())),
            IntentionSociale::ExclureGroupe(n) => Some(G::Exclure(n.clone())),
            // TSK-999 : avec un motif et un GUID connu, l'exclusion passe par `CMSG_GROUP_UNINVITE_GUID`.
            IntentionSociale::ExclureAvecMotif { nom, motif } => match guid_de(nom) {
                Some(guid) => {
                    envoyer(WorldCommand::GroupUninviteGuid { guid, motif: motif.clone() });
                    continue;
                }
                None => Some(G::Exclure(nom.clone())),
            },
            IntentionSociale::AnnulerInvitation => {
                envoyer(WorldCommand::GroupCancel);
                continue;
            }
            IntentionSociale::EchangerSousGroupes(a, b) => {
                envoyer(WorldCommand::GroupSwapSubGroup { premier: a.clone(), second: b.clone() });
                continue;
            }
            IntentionSociale::QuitterGroupe => Some(G::Quitter),
            IntentionSociale::AccepterGroupe => Some(G::Accepter),
            IntentionSociale::RefuserGroupe => Some(G::Refuser),
            IntentionSociale::TempsJoue => Some(G::TempsJoue),
            IntentionSociale::Jet { min, max } => Some(G::Jet { min: *min, max: *max }),
            IntentionSociale::LancerDisponibilite => Some(G::LancerDisponibilite),
            IntentionSociale::RepondreDisponibilite(prete) => Some(G::RepondreDisponibilite(*prete)),
            IntentionSociale::Affectation { role, guid, actif } => Some(G::Affectation { role: *role, actif: *actif, guid: *guid }),
            IntentionSociale::DonnerLeButin { emplacement, candidat } => {
                let source = engine.state.read().butin_source;
                Some(G::DonnerLeButin { source, emplacement: *emplacement, joueur: *candidat })
            }
            IntentionSociale::PartagerQuete(q) => Some(G::PartagerQuete(*q)),
            IntentionSociale::ConvertirEnRaid => Some(G::ConvertirEnRaid),
            IntentionSociale::MarqueDeRaid { symbole, guid } => Some(G::Marque { symbole: *symbole, guid: *guid }),
            IntentionSociale::SousGroupe { nom, groupe } => Some(G::DeplacerSousGroupe { nom: nom.clone(), groupe: *groupe }),
            IntentionSociale::Assistant { nom, actif } => match guid_de(nom) {
                Some(guid) => Some(G::Assistant { guid, actif: *actif }),
                None => {
                    if let Some(chat) = chat_log.as_deref_mut() {
                        chat.push_system(&format!("Cannot find player '{nom}'."));
                    }
                    None
                }
            },
            IntentionSociale::ConfirmerQuete(q) => Some(G::ConfirmerQuete(*q)),
            IntentionSociale::RepondreInvocation { invocateur, accepte } => Some(G::RepondreInvocation { invocateur: *invocateur, accepte: *accepte }),
            IntentionSociale::ChefDeGroupe(n) => match guid_de(n) {
                Some(guid) => Some(G::Promouvoir(guid)),
                None => {
                    if let Some(chat) = chat_log.as_deref_mut() {
                        chat.push_system(&format!("Cannot find player '{n}'."));
                    }
                    None
                }
            },
            IntentionSociale::ModeButin { methode, maitre } => match methode_de_butin(methode) {
                Some(m) => {
                    let moi = guid_local.as_ref().map_or(0, |g| g.0);
                    let maitre_guid = maitre.as_deref().and_then(guid_de).unwrap_or(moi);
                    *butin = (m, maitre_guid);
                    Some(G::ModeButin { methode: m, maitre: maitre_guid, seuil: 2 })
                }
                None => None,
            },
            IntentionSociale::SeuilButin(seuil) => {
                Some(G::ModeButin { methode: if butin.0 == 0 && butin.1 == 0 { 3 } else { butin.0 }, maitre: butin.1, seuil: *seuil })
            }
            _ => None,
        };
        if let Some(ordre) = ordre {
            envoyer(WorldCommand::OrdreGroupe(ordre));
            continue;
        }
        envoyer(match i {
            IntentionSociale::DemanderContacts => WorldCommand::DemanderContacts,
            IntentionSociale::AjouterAmi(nom) => WorldCommand::AjouterAmi { nom, note: String::new() },
            IntentionSociale::RetirerAmi(g) => WorldCommand::RetirerAmi(g),
            IntentionSociale::NoteAmi(guid, note) => WorldCommand::NoteDeContact { guid, note },
            IntentionSociale::AjouterIgnore(nom) => WorldCommand::AjouterIgnore(nom),
            IntentionSociale::RetirerIgnore(g) => WorldCommand::RetirerIgnore(g),
            IntentionSociale::Qui(texte) => commande_qui(&texte),
            IntentionSociale::Whois(nom) => WorldCommand::Whois(nom),
            IntentionSociale::DemanderSauvegardes => WorldCommand::OrdreInstance(OrdreInstance::DemanderSauvegardes),
            IntentionSociale::ReinitialiserInstances => WorldCommand::OrdreInstance(OrdreInstance::Reinitialiser),
            IntentionSociale::DifficulteDonjon(v) => WorldCommand::OrdreInstance(OrdreInstance::DifficulteDonjon(v)),
            IntentionSociale::DifficulteRaid(v) => WorldCommand::OrdreInstance(OrdreInstance::DifficulteRaid(v)),
            IntentionSociale::RepondreVerrou(accepte) => {
                if let Err(e) = engine.fire_event("INSTANCE_LOCK_STOP", &[]) {
                    warn!("[social] INSTANCE_LOCK_STOP en echec : {e}");
                }
                WorldCommand::OrdreInstance(OrdreInstance::RepondreVerrou(accepte))
            }
            // Deja traitees plus haut (ou sans objet) : rien a envoyer.
            _ => continue,
        });
    }

    // TSK-616 : ce qu'Echap a defait cote Lua (`SpellStopCasting`,
    // `ClearTarget`) devient un paquet et un etat local.
    let (annuler, effacer, demandee) = {
        let mut st = engine.state.write();
        (std::mem::take(&mut st.annuler_incantation), std::mem::take(&mut st.effacer_cible), st.cible_demandee.take())
    };
    if annuler {
        if let Some(c) = annulation.incantation.as_mut().filter(|c| c.is_casting) {
            info!("[social] Echap : incantation {} annulee", c.spell_id);
            envoyer(WorldCommand::AnnulerIncantation(c.spell_id));
            // TSK-613 : la barre affiche « Interrompu » (`UNIT_SPELLCAST_INTERRUPTED`).
            c.interrompre_localement();
        } else if let Some(canal) = guid_local.as_ref().and_then(|g| annulation.canaux.as_ref()?.0.get(&g.0).copied()) {
            // TSK-1001 : une canalisation en cours s'interrompt par `CMSG_CANCEL_CHANNELLING`.
            info!("[social] Echap : canalisation {} interrompue", canal.spell_id);
            envoyer(WorldCommand::CancelChannelling(canal.spell_id));
        }
    }
    if effacer {
        if let Some(c) = annulation.cible.as_mut() {
            c.0 = None;
        }
        envoyer(WorldCommand::SetSelection(0));
    }
    // TSK-1112 : `TargetUnit(unit)`.
    if let Some(guid) = demandee {
        if let Some(c) = annulation.cible.as_mut() {
            c.0 = Some(guid);
        }
        envoyer(WorldCommand::SetSelection(guid));
    }

    // TSK-660 : tickets MJ. La carte et la position partent avec le ticket
    // pour le MJ.
    let tickets = std::mem::take(&mut engine.state.write().intentions_ticket);
    for t in tickets {
        let p = position.as_ref().and_then(|p| p.0).unwrap_or_default();
        let carte = match statut.as_deref().map(|s| &s.0) {
            Some(crate::net_movement::WorldStatus::InWorld { map_id, .. }) => *map_id,
            _ => 0,
        };
        info!("[social] ticket : {t:?} (carte {carte})");
        envoyer(match t {
            IntentionTicket::Creer(texte) => WorldCommand::CreerTicket { carte, x: p.x, y: p.y, z: p.z, texte },
            IntentionTicket::MettreAJour(texte) => WorldCommand::MettreAJourTicket(texte),
            IntentionTicket::Supprimer => WorldCommand::SupprimerTicket,
            IntentionTicket::Demander => WorldCommand::DemanderTicket,
            IntentionTicket::DemanderStatut => WorldCommand::DemanderStatutMJ,
            IntentionTicket::Resoudre => WorldCommand::GmResponseResolve,
            IntentionTicket::Enquete { enquete, reponses, commentaire } => WorldCommand::EnqueteMj { enquete, reponses, commentaire },
        });
    }
    // TSK-993 : tutoriels vus, effaces ou remis.
    // TSK-996 : commentaire de recherche de groupe.
    if let Some(texte) = engine.state.write().commentaire_lfg.take() {
        envoyer(WorldCommand::SetLfgComment(texte));
    }
    // TSK-995 : niveau offert, don de niveau a la cible, cabrage de monture.
    let gestes = std::mem::take(&mut engine.state.write().intentions_joueur);
    for g in gestes {
        match g {
            quest3d_lua::IntentionJoueur::AccepterNiveau(ami) => envoyer(WorldCommand::AcceptLevelGrant(ami)),
            quest3d_lua::IntentionJoueur::OffrirNiveau => {
                if let Some(c) = annulation.cible.as_ref().and_then(|c| c.0) {
                    envoyer(WorldCommand::GrantLevel(c));
                }
            }
            quest3d_lua::IntentionJoueur::CabrerLaMonture => envoyer(WorldCommand::MountSpecialAnim),
        }
    }
    let tutoriels = std::mem::take(&mut engine.state.write().intentions_tutoriel);
    for t in tutoriels {
        envoyer(match t {
            quest3d_lua::IntentionTutoriel::Voir(i) => WorldCommand::TutorialFlag(i),
            quest3d_lua::IntentionTutoriel::Effacer => WorldCommand::TutorialClear,
            quest3d_lua::IntentionTutoriel::Remettre => WorldCommand::TutorialReset,
        });
    }

    let nom_joueur = |g: u64| name_cache.players.get(&g).cloned();
    let mut a_tirer: Vec<&'static str> = Vec::new();
    for e in evenements.0.drain(..) {
        match e {
            EvenementSocial::Contacts(l) => {
                contacts.0 = l.contacts;
                a_tirer.extend(["FRIENDLIST_UPDATE", "IGNORELIST_UPDATE"]);
            }
            EvenementSocial::Statut(s) => {
                let nom = nom_joueur(s.guid).unwrap_or_else(|| "Ce joueur".into());
                if let Some(message) = appliquer_statut(&mut contacts.0, &s, &nom) {
                    if let Some(log) = chat_log.as_mut() {
                        log.push_system(&message);
                    }
                }
                a_tirer.extend(["FRIENDLIST_UPDATE", "IGNORELIST_UPDATE"]);
            }
            EvenementSocial::Qui(r) => {
                poser_qui(&mut engine.state.write(), &r, noms);
                // TSK-1204 : onglet ferme, peu de resultats -> chat ; sinon l'onglet Qui s'ouvre (client 3.3.5a).
                let lignes = lignes_du_qui_pour_le_chat(&engine.lua, &engine.state.read());
                match lignes {
                    Some(lignes) => {
                        if let Some(chat) = chat_log.as_deref_mut() {
                            for l in &lignes {
                                chat.push_system(l);
                            }
                        }
                    }
                    None => {
                        if let Err(e) = engine.lua.load("if not (WhoFrame and WhoFrame:IsVisible()) and ShowWhoPanel then ShowWhoPanel() end").exec() {
                            warn!("[social] ouverture de l'onglet Qui : {e}");
                        }
                    }
                }
                a_tirer.push("WHO_LIST_UPDATE");
            }
            EvenementSocial::Ticket(t) => tirer_ticket(&engine, &t, chat_log.as_deref_mut()),
            EvenementSocial::JoueurIntrouvable(nom) => {
                // `ERR_CHAT_PLAYER_NOT_FOUND_S` du client, sinon un texte de repli.
                let modele: String = engine.lua.globals().get("ERR_CHAT_PLAYER_NOT_FOUND_S").unwrap_or_else(|_| "Impossible de trouver le joueur '%s'.".to_string());
                if let Some(chat) = chat_log.as_deref_mut() {
                    chat.push_system(&modele.replacen("%s", &nom, 1));
                }
            }
            EvenementSocial::Whois(texte) => {
                if let Some(chat) = chat_log.as_deref_mut() {
                    chat.push_system(&texte);
                }
            }
            EvenementSocial::PingMinimap { guid, x, y } => {
                use quest3d_lua::mlua::prelude::{LuaMultiValue, LuaValue};
                // `MINIMAP_PING` : l'unite (son nom ici), puis x et y relatifs au centre de la minimap.
                let nom = nom_joueur(guid).unwrap_or_else(|| format!("0x{guid:X}"));
                let valeurs = vec![LuaValue::String(match engine.lua.create_string(&nom) { Ok(s) => s, Err(_) => continue }), LuaValue::Number(f64::from(x)), LuaValue::Number(f64::from(y))];
                if let Err(e) = engine.fire_event_with_values("MINIMAP_PING", LuaMultiValue::from_vec(valeurs)) {
                    warn!("[social] MINIMAP_PING en echec : {e}");
                }
            }
            EvenementSocial::Hotel(avis) => {
                use quest3d_net::world::auction::{texte_du_refus_hotel, AvisHotel as A};
                // Les messages d'acquittement et de notification sont ceux du client (GlobalStrings), avec le nom
                // de l'objet : `ERR_AUCTION_WON_S`, `ERR_AUCTION_SOLD_S`, `ERR_AUCTION_OUTBID_S`...
                let objet = |entree: u32| name_cache.items.get(&entree).map_or_else(|| format!("Item #{entree}"), |i| i.name.clone());
                let chaine = |cle: &str, arg: Option<String>| -> Option<String> {
                    let modele: String = engine.lua.globals().get(cle).ok()?;
                    Some(match arg {
                        Some(a) => modele.replacen("%s", &a, 1),
                        None => modele,
                    })
                };
                let mut relire = true;
                let texte = match avis {
                    A::Refus { action, erreur: 0 } => {
                        // Vente, annulation ou enchere acceptee : les listes de l'ecran sont relues par l'hote.
                        relire = true;
                        chaine(["ERR_AUCTION_STARTED", "ERR_AUCTION_REMOVED", "ERR_AUCTION_BID_PLACED"].get(action as usize).copied().unwrap_or(""), None)
                    }
                    A::Refus { action, erreur } => {
                        relire = false;
                        texte_du_refus_hotel(action, erreur).map(str::to_string)
                    }
                    A::Encherisseur { difference, objet: o, .. } if difference > 0 => chaine("ERR_AUCTION_OUTBID_S", Some(objet(o))),
                    A::Encherisseur { objet: o, .. } => chaine("ERR_AUCTION_WON_S", Some(objet(o))),
                    A::Proprietaire { objet: o, .. } => chaine("ERR_AUCTION_SOLD_S", Some(objet(o))),
                    A::Expiree { objet: o, .. } => chaine("ERR_AUCTION_EXPIRED_S", Some(objet(o))),
                };
                if let (Some(chat), Some(t)) = (chat_log.as_deref_mut(), texte) {
                    chat.push_system(&t);
                }
                // TSK-838 : une enchere perdue par surenchere reste dans l'onglet Encheres (liste renvoyee au serveur) ;
                // gagnee, elle en sort.
                if let A::Encherisseur { enchere, difference, .. } = avis {
                    quest3d_lua::api::auction::noter_surenchere(&mut engine.state.write(), enchere, difference > 0);
                }
                if relire {
                    // Une vente conclue, une surenchere ou une victoire changent « mes ventes » et « mes encheres » :
                    // le client d'origine les relit alors (`pending_*` est consomme si un hotel est ouvert).
                    let mut st = engine.state.write();
                    if st.current_auctioneer_guid.is_some() {
                        st.pending_auction_query_owner = true;
                        st.pending_auction_query_bidder = true;
                    }
                }
                a_tirer.push("AUCTION_OWNED_LIST_UPDATE");
            }
            EvenementSocial::Declencheur(d) => {
                use quest3d_net::world::area_trigger::{texte_du_refus, EvenementDeclencheur as D};
                let texte = match d {
                    // Refus de difficulte : le client d'origine affiche le message de `MapDifficulty.dbc` (niveau requis...),
                    // pas la phrase generique.
                    D::TransfertRefuse { carte, raison: 8, argument } => Some(
                        noms.message_de_difficulte(carte, u32::from(argument)).map_or_else(|| texte_du_refus(8).to_string(), str::to_string),
                    ),
                    D::TransfertRefuse { raison, .. } => Some(texte_du_refus(raison).to_string()),
                    D::Message(t) => Some(t),
                    D::TransfertEnCours { .. } => None,
                };
                if let (Some(chat), Some(t)) = (chat_log.as_deref_mut(), texte) {
                    chat.push_system(&t);
                }
            }
            EvenementSocial::Instance(i) => poser_evenement_d_instance(&engine, i, noms, chat_log.as_deref_mut()),
            EvenementSocial::Ecurie(l) => poser_ecurie(&engine, &l),
            EvenementSocial::ResultatEcurie(r) => {
                use quest3d_net::world::stable::*;
                let texte = match r {
                    RESULTAT_ARGENT => Some("Vous n'avez pas assez d'argent."),
                    RESULTAT_ECHEC => Some("Impossible de gerer ce familier."),
                    _ => None,
                };
                {
                    let mut st = engine.state.write();
                    // Le serveur ne renvoie pas la liste apres un ordre : on la redemande.
                    if let Some(maitre) = st.ecurie.as_ref().map(|e| e.maitre) {
                        st.pending_ecurie_maitre_a_relister = Some(maitre);
                    }
                }
                if let Some(t) = texte {
                    if let Err(e) = engine.fire_event("UI_ERROR_MESSAGE", &[t]) {
                        warn!("[social] UI_ERROR_MESSAGE en echec : {e}");
                    }
                }
            }
            EvenementSocial::ModeFamilier(m) => {
                {
                    let mut st = engine.state.write();
                    st.pet_posture = m.posture;
                    st.pet_commande = m.commande;
                }
            }
            EvenementSocial::RechargesFamilier(paires) => {
                let mut st = engine.state.write();
                let maintenant = st.current_time as f64;
                for (sort, ms) in paires {
                    st.pet_recharges.insert(sort, (maintenant, ms as f64 / 1000.0));
                }
            }
            EvenementSocial::BarreFamilier(b) => {
                {
                    let mut st = engine.state.write();
                    let maintenant = st.current_time as f64;
                    st.pet_recharges = b.recharges.iter().map(|&(s, ms)| (s, (maintenant, ms as f64 / 1000.0))).collect();
                    st.pet_boutons = b.boutons;
                    st.pet_sorts = b.sorts.clone();
                    st.pet_barre = b.active;
                    st.pet_posture = b.posture;
                    st.pet_commande = b.commande;
                }
            }
            EvenementSocial::Groupe(g) => {
                // TSK-999 : a chaque liste, le client demande la fiche complete des membres
                // dont il ne voit pas l'entite (`CMSG_REQUEST_PARTY_MEMBER_STATS`).
                if let quest3d_net::world::groupe::EvenementGroupe::Liste { membres, .. } = &g {
                    let moi = guid_local.as_ref().map_or(0, |g| g.0);
                    for m in membres.iter().filter(|m| m.guid != moi && !name_cache.identites_joueurs.contains_key(&m.guid)) {
                        envoyer(WorldCommand::RequestPartyMemberStats(m.guid));
                    }
                }
                poser_evenement_de_groupe(&engine, g, &name_cache, chat_log.as_deref_mut(), auras_unites.as_deref_mut())
            }
            EvenementSocial::OuvrirSac(sac) => {
                crate::gui_host::declencher_evenement_lua(&engine, "sync_social_system", "BAG_OPEN", &[&sac.to_string()]);
            }
            EvenementSocial::OuvrirPage { titre, matiere } => {
                engine.state.write().ouvertures_livre.push(quest3d_lua::state::OuvertureLivre { titre, matiere });
            }
            EvenementSocial::Inventaire(e) => {
                use quest3d_net::world::inventaire::EvenementInventaire as I;
                let entree_de = |guid: u64| name_cache.item_guid_to_entry.get(&guid).or_else(|| name_cache.item_guid_to_entry.get(&(guid & 0xFFFF_FFFF))).copied();
                {
                    let mut st = engine.state.write();
                    let maintenant = st.current_time as f64;
                    match &e {
                        I::RechargeDObjet { guid, sort } => {
                            st.recharges_par_objet.insert(*guid, *sort);
                            // TSK-994 suite : le Lua ne connait pas le GUID de la case, mais son entree.
                            if let Some(entree) = entree_de(*guid) {
                                st.recharges_par_entree.insert(entree, *sort);
                            }
                        }
                        I::DureeDObjet { guid, secondes } => {
                            if let Some(entree) = entree_de(*guid) {
                                st.durees_objets.insert(entree, maintenant + *secondes as f64);
                            }
                        }
                        I::DureeDEnchantement { objet, emplacement, secondes, .. } => {
                            if let Some(entree) = entree_de(*objet) {
                                if *secondes == 0 {
                                    st.enchantements_temporaires.remove(&entree);
                                } else {
                                    st.enchantements_temporaires.insert(entree, (*emplacement, maintenant + *secondes as f64));
                                }
                            }
                        }
                        I::InfosDeRemboursement(r) => {
                            if let Some(entree) = entree_de(r.guid) {
                                st.remboursements.insert(entree, quest3d_lua::RemboursementLua { argent: r.argent, honneur: r.honneur, arene: r.arene, objets: r.objets.clone(), secondes: r.secondes });
                            }
                        }
                        I::ResultatDeRemboursement { guid, erreur: 0, .. } => {
                            if let Some(entree) = entree_de(*guid) {
                                st.remboursements.remove(&entree);
                                st.remboursements_demandes.remove(&entree);
                            }
                        }
                        I::Competence { classe, masque } => {
                            st.competences_d_objets.insert(*classe, *masque);
                        }
                        _ => {}
                    }
                }
                if let I::NomDObjet { entree, nom, type_d_inventaire } = &e {
                    // Le nom seul suffit au journal ; le gabarit complet viendra de `SMSG_ITEM_QUERY_SINGLE_RESPONSE`.
                    let _ = (entree, nom, type_d_inventaire);
                }
                let nom_d_objet = |entree: u32| name_cache.items.get(&entree).map(|i| i.name.clone()).unwrap_or_else(|| format!("objet #{entree}"));
                for (evenement, args) in evenements_lua_inventaire(&e) {
                    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
                    crate::gui_host::declencher_evenement_lua(&engine, "sync_social_system", evenement, &refs);
                }
                if let Some(texte) = message_inventaire(&e, &nom_d_objet, &nom_joueur) {
                    if let Some(log) = chat_log.as_deref_mut() {
                        log.push_system(&texte);
                    }
                }
            }
            EvenementSocial::Systeme(e) => {
                use quest3d_net::world::systeme::EvenementSysteme as S;
                match &e {
                    S::Tutoriels(mots) => engine.state.write().tutoriels = *mots,
                    S::HeureDuServeur { unix, prochaine_remise } => {
                        let mut st = engine.state.write();
                        st.heure_du_serveur_unix = *unix;
                        st.prochaine_remise_quotidienne = *prochaine_remise;
                    }
                    S::ReponseDuMJ { texte_du_ticket, reponses, .. } => engine.state.write().reponse_du_mj = Some((texte_du_ticket.clone(), reponses.join("\n"))),
                    S::StatutDuTicket(_) => engine.state.write().intentions_ticket.push(IntentionTicket::Demander),
                    S::Utilisateur { genre, guid, drapeaux, membres, canal, .. } => {
                        let nom = name_cache.players.get(guid).cloned();
                        appliquer_le_roster(&mut engine.state.write(), genre, *guid, nom, *drapeaux, *membres, canal);
                    }
                    _ => {}
                }
                for (evenement, args) in evenements_lua_systeme(&e, Some(noms)) {
                    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
                    crate::gui_host::declencher_evenement_lua(&engine, "sync_social_system", evenement, &refs);
                }
                for texte in messages_systeme(&e, Some(noms)) {
                    if let Some(log) = chat_log.as_deref_mut() {
                        log.push_system(&texte);
                    }
                }
            }
            EvenementSocial::Familier(e) => {
                for (evenement, args) in evenements_lua_du_familier(&e) {
                    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
                    crate::gui_host::declencher_evenement_lua(&engine, "sync_social_system", evenement, &refs);
                }
                if let Some(texte) = message_du_familier(&e) {
                    if let Some(log) = chat_log.as_deref_mut() {
                        log.push_system(&texte);
                    }
                }
            }
        }
    }

    // Noms manquants : demandes une fois, puis la liste est reposee a leur
    // arrivee (le cache se remplit sur `SMSG_NAME_QUERY_RESPONSE`).
    let manquants: Vec<u64> = contacts.0.iter().map(|c| c.guid).filter(|g| !name_cache.players.contains_key(g)).collect();
    for g in &manquants {
        if noms_attendus.insert(*g) {
            envoyer(WorldCommand::QueryPlayerName(*g));
        }
    }
    let arrives = noms_attendus.iter().any(|g| name_cache.players.contains_key(g));
    if arrives {
        noms_attendus.retain(|g| !name_cache.players.contains_key(g));
        a_tirer.extend(["FRIENDLIST_UPDATE", "IGNORELIST_UPDATE"]);
    }

    if a_tirer.is_empty() {
        return;
    }
    poser_contacts(&mut engine.state.write(), &contacts.0, &nom_joueur, noms);
    a_tirer.sort();
    a_tirer.dedup();
    for evt in a_tirer {
        if let Err(err) = engine.fire_event(evt, &[]) {
            warn!("[social] {evt} en echec : {err}");
        }
    }
}

/// TSK-783 : un message de joueur (pas systeme, pas de creature) dont l'emetteur est ignore : a masquer.
pub fn message_d_un_ignore(genre: u8, emetteur: u64, ignores: &std::collections::HashSet<u64>) -> bool {
    use quest3d_net::world::chat::*;
    let d_un_joueur = !matches!(
        genre,
        CHAT_MSG_SYSTEM | CHAT_MSG_MONSTER_SAY | CHAT_MSG_MONSTER_PARTY | CHAT_MSG_MONSTER_YELL | CHAT_MSG_MONSTER_WHISPER | CHAT_MSG_MONSTER_EMOTE | CHAT_MSG_RAID_BOSS_EMOTE | CHAT_MSG_RAID_BOSS_WHISPER
    );
    d_un_joueur && emetteur != 0 && ignores.contains(&emetteur)
}

/// TSK-783 : tient la liste des ignores a jour sur `SMSG_FRIEND_STATUS` (ajout, retrait).
pub fn suivre_les_ignores(ignores: &mut std::collections::HashSet<u64>, s: &StatutAmi) {
    match s.resultat {
        resultat_ami::IGNORE_ADDED => {
            ignores.insert(s.guid);
        }
        resultat_ami::IGNORE_REMOVED => {
            ignores.remove(&s.guid);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests_ignores {
    use super::*;
    use quest3d_net::world::chat::*;

    #[test]
    fn tsk783_les_messages_d_un_ignore_sont_masques() {
        let mut ignores = std::collections::HashSet::new();
        assert!(!message_d_un_ignore(CHAT_MSG_SAY, 7, &ignores));
        suivre_les_ignores(&mut ignores, &StatutAmi { resultat: resultat_ami::IGNORE_ADDED, guid: 7, ..Default::default() });
        for genre in [CHAT_MSG_SAY, CHAT_MSG_YELL, CHAT_MSG_WHISPER, CHAT_MSG_PARTY, CHAT_MSG_RAID, CHAT_MSG_GUILD, CHAT_MSG_CHANNEL, CHAT_MSG_EMOTE, CHAT_MSG_TEXT_EMOTE] {
            assert!(message_d_un_ignore(genre, 7, &ignores), "genre {genre}");
        }
        assert!(!message_d_un_ignore(CHAT_MSG_SAY, 8, &ignores), "un autre joueur");
        assert!(!message_d_un_ignore(CHAT_MSG_SYSTEM, 7, &ignores), "message systeme");
        assert!(!message_d_un_ignore(CHAT_MSG_MONSTER_SAY, 7, &ignores), "creature");
        suivre_les_ignores(&mut ignores, &StatutAmi { resultat: resultat_ami::IGNORE_REMOVED, guid: 7, ..Default::default() });
        assert!(!message_d_un_ignore(CHAT_MSG_SAY, 7, &ignores), "ignore retire");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn joueur(nom: &str, guilde: &str) -> JoueurQuiLua {
        JoueurQuiLua { nom: nom.into(), guilde: guilde.into(), niveau: 80, race: "Human".into(), classe: "Warrior".into(), zone: "Dalaran".into(), jeton_classe: "WARRIOR".into() }
    }

    /// TSK-1204 : « /who » sans l'onglet Qui ouvert n'affichait rien (le resultat n'allait qu'a l'onglet).
    /// Comme le client : peu de resultats -> une ligne par joueur et le total dans le chat ; `SetWhoToUI(1)`
    /// (onglet ouvert) ou plus de trois -> l'onglet.
    #[test]
    fn le_qui_s_ecrit_dans_le_chat_onglet_ferme() {
        let engine = quest3d_lua::LuaEngine::new().expect("moteur Lua");
        {
            let mut st = engine.state.write();
            st.qui = vec![joueur("Botanix", ""), joueur("Toile", "Les Gardiens")];
            st.qui_total = 2;
        }
        let lignes = lignes_du_qui_pour_le_chat(&engine.lua, &engine.state.read()).expect("dans le chat");
        assert_eq!(
            lignes,
            vec![
                "|Hplayer:Botanix|h[Botanix]|h: Level 80 Human Warrior - Dalaran".to_string(),
                "|Hplayer:Toile|h[Toile]|h: Level 80 Human Warrior <Les Gardiens> - Dalaran".to_string(),
                "2 players total".to_string(),
            ]
        );
        engine.state.write().qui_total = 1;
        assert_eq!(lignes_du_qui_pour_le_chat(&engine.lua, &engine.state.read()).unwrap().last().unwrap(), "1 player total");

        engine.lua.load("SetWhoToUI(1)").exec().unwrap();
        assert!(lignes_du_qui_pour_le_chat(&engine.lua, &engine.state.read()).is_none(), "onglet ouvert : pas de chat");
        engine.lua.load("SetWhoToUI(0)").exec().unwrap();
        engine.state.write().qui = (0..4).map(|i| joueur(&format!("J{i}"), "")).collect();
        assert!(lignes_du_qui_pour_le_chat(&engine.lua, &engine.state.read()).is_none(), "plus de trois : l'onglet");
    }

    fn ami(guid: u64, en_ligne: bool) -> Contact {
        Contact { guid, drapeaux: CONTACT_AMI, statut: en_ligne as u8, zone: 12, niveau: 20, classe: 1, ..Default::default() }
    }

    #[test]
    fn un_ami_se_connecte_puis_est_retire() {
        let mut c = vec![ami(7, false)];
        let s = StatutAmi { resultat: resultat_ami::ONLINE, guid: 7, statut: 1, zone: 12, niveau: 21, classe: 1, ..Default::default() };
        assert_eq!(appliquer_statut(&mut c, &s, "Locki").as_deref(), Some("Locki vient de se connecter."));
        assert_eq!((c[0].statut, c[0].niveau), (1, 21));
        let s = StatutAmi { resultat: resultat_ami::REMOVED, guid: 7, ..Default::default() };
        appliquer_statut(&mut c, &s, "Locki");
        assert!(c.is_empty());
    }

    /// TSK-544 : une aire remonte a sa zone racine (Northshire Valley, aire 9,
    /// est dans Elwynn Forest, zone 12) ; une zone sans parent est sa propre racine.
    #[test]
    fn une_aire_remonte_a_sa_zone() {
        let noms = NomsDuClient {
            zones: [(9, "Northshire Valley".to_string()), (12, "Elwynn Forest".to_string())].into(),
            parents_de_zone: [(9, 12), (12, 0)].into(),
            ..Default::default()
        };
        assert_eq!(noms.zone_racine(9), Some("Elwynn Forest"));
        assert_eq!(noms.zone_racine(12), Some("Elwynn Forest"));
        assert_eq!(noms.zone_racine(99), None);
    }

    #[test]
    fn la_liste_lua_met_les_amis_en_ligne_d_abord() {
        let mut st = LuaGameState::default();
        let noms = NomsDuClient {
            zones: [(12, "Elwynn Forest".to_string())].into(),
            classes: [(1, "Warrior".to_string())].into(),
            ..Default::default()
        };
        let contacts = [ami(1, false), ami(2, true), Contact { guid: 3, drapeaux: CONTACT_IGNORE, ..Default::default() }];
        let nom = |g: u64| Some(["", "Zed", "Abel", "Troll"][g as usize].to_string());
        poser_contacts(&mut st, &contacts, &nom, &noms);
        assert_eq!(st.amis[0].nom, "Abel", "en ligne d'abord");
        assert_eq!((st.amis[0].zone.as_str(), st.amis[0].classe.as_str()), ("Elwynn Forest", "Warrior"));
        assert_eq!(st.amis[1].zone, "", "hors ligne : pas de zone");
        assert_eq!(st.ignores, vec![(3, "Troll".to_string())]);
    }

    #[test]
    fn une_recherche_qui_lit_les_niveaux_et_le_nom() {
        match commande_qui("10-20 n-Locki") {
            WorldCommand::Qui { niveau_min, niveau_max, nom, .. } => assert_eq!((niveau_min, niveau_max, nom.as_str()), (10, 20, "Locki")),
            _ => panic!("attendu Qui"),
        }
    }

    /// La famille se charge et l'onglet Amis montre la liste posee par l'hote.
    #[test]
    fn la_fenetre_sociale_du_framexml_montre_les_amis() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = quest3d_lua::LuaEngine::new().expect("moteur Lua");
        // En jeu, la fenetre de chat porte le compteur du bouton d'amis
        // (`FriendsMicroButtonCount`) que `FriendsList_Update` met a jour.
        crate::gui_host::init_ui_family(&engine, crate::gui_host::UiFamily::Chat, "wotlk-stock").expect("chat");
        crate::gui_host::init_ui_family(&engine, crate::gui_host::UiFamily::Social, "wotlk-stock")
            .expect("famille sociale");
        let noms = NomsDuClient {
            zones: [(12, "Elwynn Forest".to_string())].into(),
            classes: [(1, "Warrior".to_string())].into(),
            ..Default::default()
        };
        poser_contacts(&mut engine.state.write(), &[ami(2, true)], &|_| Some("Abel".into()), &noms);
        engine.fire_event("FRIENDLIST_UPDATE", &[]).expect("FRIENDLIST_UPDATE");
        let (ouvert, ligne): (bool, String) = engine
            .lua
            .load(
                r#"
                ToggleFriendsFrame(1)
                FriendsList_Update()
                local b = FriendsFrameFriendsScrollFrameButton1
                local n = b and b.name and b.name:GetText()
                return FriendsFrame:IsShown(), tostring(n)
            "#,
            )
            .eval()
            .expect("ouverture de la fenetre sociale");

        assert!(ouvert, "ToggleFriendsFrame ouvre la fenetre");
        let sous_cadres: bool = engine
            .lua
            .load("for _, n in ipairs(FRIENDSFRAME_SUBFRAMES) do if not _G[n] then return false end end return true")
            .eval()
            .unwrap();
        assert!(sous_cadres, "les sept sous-cadres de FriendsFrame doivent exister");
        for f in ["FriendsFrame_Update", "FriendsFrame_OnShow"] {
            let erreur: String = engine.lua.load(format!("local ok, e = pcall({f}, FriendsFrame) return tostring(e)")).eval().unwrap();
            assert_eq!(erreur, "nil", "{f} doit aller au bout");
        }
        assert!(ligne.contains("Abel"), "la premiere ligne porte l'ami : {ligne}");
    }
}


#[cfg(test)]
mod tsk616_menu_de_jeu {
    /// Echap en mode Lua : `ToggleGameMenu` ouvre le menu du client, et le
    /// bouton Son ouvre son panneau. La fenetre sociale, ouverte ensuite,
    /// va jusqu'au bout de son `OnShow` (elle lisait un bouton du menu).
    #[test]
    fn le_menu_de_jeu_s_ouvre_et_ouvre_ses_panneaux() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = quest3d_lua::LuaEngine::new().expect("moteur Lua");
        // L'ordre du jeu (`hud_native`) : les familles montees avant fournissent
        // ce que `ToggleGameMenu` lit (`MultiCastFlyoutFrame`, `CloseAllBags`).
        use crate::gui_host::UiFamily::*;
        for f in [Bags, PlayerFrame, TargetFrame, CastingBar, ActionBars, VideoOptions, Character, Talents, Social, GameMenu, Chat] {
            crate::gui_host::init_ui_family(&engine, f, "wotlk-stock").expect("famille");
        }
        let r: String = engine
            .lua
            .load(
                r#"
                local etapes = {}
                local ok, e = pcall(ToggleGameMenu)
                etapes[#etapes+1] = "menu=" .. tostring(ok and GameMenuFrame:IsShown()) .. (ok and "" or (" " .. tostring(e)))
                ok, e = pcall(GameMenuButtonSoundOptions:GetScript("OnClick"), GameMenuButtonSoundOptions)
                etapes[#etapes+1] = "son=" .. tostring(ok and AudioOptionsFrame:IsShown()) .. (ok and "" or (" " .. tostring(e)))
                ok, e = pcall(FriendsFrame_OnShow)
                etapes[#etapes+1] = "social=" .. tostring(ok) .. (ok and "" or (" " .. tostring(e)))
                return table.concat(etapes, " | ")
            "#,
            )
            .eval()
            .expect("menu de jeu");
        assert_eq!(r, "menu=true | son=true | social=true", "{r}");
        // Annuler dans le panneau Son ramene au menu (`lastFrame`), comme
        // dans le client. Il faut la geometrie d'UIParent, publiee en jeu.
        let gui = quest3d_gui::GuiState {
            screen: quest3d_gui::Rect { x: 0.0, y: 0.0, w: 1920.0, h: 1080.0 },
            ..Default::default()
        };
        crate::gui_host::publier_la_geometrie_resolue(&gui, &engine);
        let retour: String = engine
            .lua
            .load(
                r#"
                local okh, eh = pcall(AudioOptionsFrame:GetScript("OnHide"), AudioOptionsFrame)
                if not okh then return "onhide " .. tostring(eh) end
                AudioOptionsFrame.lastFrame = GameMenuFrame
                AudioOptionsFrame:Show()
                AudioOptionsFrameCancel:Click()
                local c = GetUIPanel("center")
                return tostring(GameMenuFrame:IsShown()) .. " " .. tostring(AudioOptionsFrame:IsShown()) .. " " .. tostring(c and c:GetName())
            "#,
            )
            .eval()
            .unwrap();
        assert_eq!(retour, "true false GameMenuFrame", "Annuler doit ramener au menu de jeu");

        // L'aide : son bouton Annuler porte le script du gabarit, et Echap
        // (`HelpFrame.back:Click()`) la ferme.
        let aide: String = engine
            .lua
            .load(
                r#"
                HideUIPanel(GameMenuFrame)
                ToggleHelpFrame()
                local ouverte = HelpFrame:IsShown()
                local script = KnowledgeBaseFrameCancel:GetScript("OnClick") ~= nil
                ToggleGameMenu()
                return tostring(ouverte) .. " " .. tostring(script) .. " " .. tostring(HelpFrame:IsShown())
            "#,
            )
            .eval()
            .unwrap();
        assert_eq!(aide, "true true false", "l'aide s'ouvre, son Annuler a un script, Echap la ferme");

        // En jeu, l'aide s'ouvre sur sa recherche, qui prend le focus : le
        // premier Echap doit le rendre (`EditBox_ClearFocus`), le second fermer.
        engine.lua.load("ToggleHelpFrame()").exec().unwrap();
        assert!(engine.lua.load("return KnowledgeBaseFrameEditBox:HasFocus()").eval::<bool>().unwrap(), "la recherche prend le focus");
        quest3d_lua::appliquer_touche(&engine.lua, "KnowledgeBaseFrameEditBox", &quest3d_lua::Touche::Echap).expect("Echap");
        assert!(!engine.lua.load("return KnowledgeBaseFrameEditBox:HasFocus()").eval::<bool>().unwrap(), "Echap rend le focus");
    }
}

#[cfg(test)]
mod tsk788_cartes {
    /// `Map.dbc` du client : le nom et le genre d'instance des raids, mesures sur les archives reelles.
    #[test]
    fn map_dbc_donne_le_nom_et_le_genre_des_raids() {
        let data = quest3d_mpq::chemin_du_client_de_test();
        if !std::path::Path::new(data).exists() {
            eprintln!("client WotLK absent, test ignore");
            return;
        }
        let enus = format!("{data}/enUS");
        let mpq = quest3d_mpq::MpqSet::open(data, &[enus.as_str()]).expect("mpq");
        let cartes = super::carte_dbc(&mpq);
        assert_eq!(cartes.get(&533).map(|(n, g)| (n.as_str(), *g)), Some(("Naxxramas", 2)));
        assert_eq!(cartes.get(&631).map(|(n, g)| (n.as_str(), *g)), Some(("Icecrown Citadel", 2)));
        assert_eq!(cartes.get(&36).map(|(_, g)| *g), Some(1), "les Mortemines sont un donjon");
    }
}

#[cfg(test)]
mod tsk994_inventaire {
    use quest3d_net::world::inventaire::{EvenementInventaire as I, Remboursement};

    #[test]
    fn les_evenements_d_objets_ont_un_texte_et_des_evenements_lua() {
        let nom_d_objet = |e: u32| format!("Dague {e}");
        let nom_joueur = |g: u64| (g == 7).then(|| "Alpha".to_string());
        assert_eq!(crate::social::message_inventaire(&I::JournalDEnchantement { cible: 7, lanceur: 7, objet: 2092, enchantement: 1 }, &nom_d_objet, &nom_joueur).as_deref(), Some("Alpha a enchante Dague 2092."));
        assert_eq!(crate::social::message_inventaire(&I::PerteDeDurabilite(10), &nom_d_objet, &nom_joueur).as_deref(), Some("Votre equipement a perdu 10 % de durabilite."));
        assert_eq!(crate::social::message_inventaire(&I::Vente { marchand: 1, objet: 2, resultat: 6 }, &nom_d_objet, &nom_joueur).as_deref(), Some("Cet objet est lie et ne peut pas etre vendu."));
        assert!(crate::social::message_inventaire(&I::Vente { marchand: 1, objet: 2, resultat: 0 }, &nom_d_objet, &nom_joueur).is_none());
        let r = Remboursement { guid: 1, argent: 12_345, honneur: 0, arene: 0, objets: vec![], secondes: 0 };
        assert_eq!(crate::social::message_inventaire(&I::ResultatDeRemboursement { guid: 1, erreur: 0, detail: Some(r) }, &nom_d_objet, &nom_joueur).as_deref(), Some("Achat rembourse : 1 po 23 pa 45 pc."));
        assert_eq!(crate::social::evenements_lua_inventaire(&I::RechargeDObjet { guid: 1, sort: 2 })[0].0, "BAG_UPDATE_COOLDOWN");
        assert_eq!(crate::social::evenements_lua_inventaire(&I::Achat { marchand: 1, case: 1, stock: -1, nombre: 1 })[0].0, "MERCHANT_UPDATE");
        assert_eq!(crate::social::evenements_lua_inventaire(&I::CaseDeButinChangee { case: 3, entree: 1, nombre: 1, modele: 1, genre: 0 }), vec![("LOOT_SLOT_CHANGED", vec!["3".to_string()])]);
        assert!(crate::social::evenements_lua_inventaire(&I::JetDynamique).is_empty());
    }

    /// TSK-993 suite : le roster d'un canal suit `USERLIST_*` (ajout, mise a jour, retrait, compte).
    #[test]
    fn le_roster_du_canal_suit_la_liste_des_utilisateurs() {
        use quest3d_net::world::systeme::ListeDUtilisateurs as L;
        let mut st = quest3d_lua::state::LuaGameState::default();
        st.canaux.push(quest3d_lua::state::CanalLua { id: 1, nom: "General".into(), ..Default::default() });
        crate::social::appliquer_le_roster(&mut st, &L::Ajoute, 7, Some("Alpha".into()), 0, 3, "General - Northshire");
        crate::social::appliquer_le_roster(&mut st, &L::Ajoute, 8, None, 0, 4, "general - northshire");
        crate::social::appliquer_le_roster(&mut st, &L::MisAJour, 8, Some("Beta".into()), 2, 4, "General - Northshire");
        crate::social::appliquer_le_roster(&mut st, &L::Ajoute, 9, Some("Ailleurs".into()), 0, 1, "Trade - City");
        assert_eq!(st.canaux[0].membres, vec![(7, "Alpha".to_string(), 0), (8, "Beta".to_string(), 2)]);
        assert_eq!(st.canaux[0].nombre, 4);
        crate::social::appliquer_le_roster(&mut st, &L::Retire, 7, None, 0, 3, "General - Northshire");
        assert_eq!(st.canaux[0].membres.len(), 1);
        assert_eq!(st.canaux[0].nombre, 3);
    }
}

#[cfg(test)]
mod tsk993_systeme {
    use quest3d_net::world::systeme::EvenementSysteme as S;

    #[test]
    fn les_messages_systeme_ont_un_texte_et_des_evenements_lua() {
        assert_eq!(crate::social::messages_systeme(&S::Motd(vec!["Bienvenue".into(), String::new()]), None), vec!["[Serveur] Bienvenue".to_string()]);
        assert_eq!(crate::social::messages_systeme(&S::MessageDuServeur { genre: 1, texte: "05:00".into() }, None), vec!["[SERVEUR] Arret dans 05:00".to_string()]);
        assert_eq!(crate::social::messages_systeme(&S::ZoneAttaquee(12), None), vec!["zone 12 est attaquee !".to_string()]);
        assert_eq!(crate::social::messages_systeme(&S::ChatRestreint(1), None), vec!["Vous parlez trop vite. Attendez un instant.".to_string()]);
        assert!(crate::social::messages_systeme(&S::Tutoriels([0; 8]), None).is_empty());
        assert!(crate::social::messages_systeme(&S::StatutDuTicket(99), None).is_empty());
        let lua = crate::social::evenements_lua_systeme(&S::ZoneAttaquee(12), None);
        assert_eq!(lua, vec![("ZONE_UNDER_ATTACK", vec!["zone 12".to_string()])]);
        let lua = crate::social::evenements_lua_systeme(&S::ReponseDuMJ { reponse: 1, ticket: 1, texte_du_ticket: "coince".into(), reponses: vec!["a".into(), "b".into()] }, None);
        assert_eq!(lua, vec![("GMRESPONSE_RECEIVED", vec!["coince".to_string(), "a\nb".to_string()])]);
        assert_eq!(crate::social::evenements_lua_systeme(&S::MauvaiseFaction, None)[0], ("UI_ERROR_MESSAGE", vec!["Cette faction ne vous comprend pas.".to_string()]));
        assert!(crate::social::evenements_lua_systeme(&S::VersionDuCache(1), None).is_empty());
        // ChatFrame_MessageEventHandler fait `strlen(arg4)` : un message systeme a quatre arguments au moins.
        let lua = crate::social::evenements_lua_systeme(&S::MessageDeDefense { zone: 12, texte: "attaque".into() }, None);
        assert!(lua[0].1.len() >= 4, "{lua:?}");
    }
}

#[cfg(test)]
mod tsk992_familier {
    use quest3d_net::world::familier::EvenementFamilier as E;

    #[test]
    fn les_retours_du_familier_ont_un_texte_et_des_evenements_lua() {
        assert_eq!(crate::social::message_du_familier(&E::RetourDAction { message: 2, sort: 0 }).as_deref(), Some("Votre familier ne trouve pas de chemin vers la cible."));
        assert_eq!(crate::social::message_du_familier(&E::NomInvalide(4)).as_deref(), Some("Le nom est trop long."));
        assert_eq!(crate::social::message_du_familier(&E::EchecDApprivoisement(5)).as_deref(), Some("Vous avez deja un familier."));
        assert_eq!(crate::social::message_du_familier(&E::ConfirmationDOubli { guid: 1, cout: 150_000 }).as_deref(), Some("Desapprendre les talents du familier coute 15 po."));
        assert!(crate::social::message_du_familier(&E::SonDAction { guid: 1, action: 1 }).is_none());
        assert!(crate::social::message_du_familier(&E::Guids(vec![])).is_none());
        let lua = crate::social::evenements_lua_du_familier(&E::SortAppris(17253));
        assert_eq!(lua[0].0, "PET_SPELL_POWER_UPDATE");
        assert_eq!(lua[2], ("LEARNED_SPELL_IN_TAB", vec!["17253".to_string()]));
        assert_eq!(crate::social::evenements_lua_du_familier(&E::NomDuFamilier { numero: 1, nom: "Rex".into() })[0], ("UNIT_NAME_UPDATE", vec!["pet".to_string()]));
        assert_eq!(crate::social::evenements_lua_du_familier(&E::Renommable)[0].0, "PET_RENAMEABLE");
        assert!(crate::social::evenements_lua_du_familier(&E::SonDeRenvoi { son: 1, position: (0.0, 0.0, 0.0) }).is_empty());
    }
}

#[cfg(test)]
mod tsk658_qui {
    use quest3d_net::world::WorldCommand;

    #[test]
    fn le_filtre_qui_garde_les_noms_entre_guillemets_et_lit_la_guilde() {
        let WorldCommand::Qui { niveau_min, niveau_max, nom, guilde, texte } = crate::social::commande_qui("60-70 g-\"Les Gardiens\" n-Toile elfe") else { panic!() };
        assert_eq!((niveau_min, niveau_max, nom.as_str(), guilde.as_str(), texte.as_str()), (60, 70, "Toile", "Les Gardiens", "elfe"));
        let WorldCommand::Qui { nom, guilde, .. } = crate::social::commande_qui("n-\"Jean Pierre\"") else { panic!() };
        assert_eq!((nom.as_str(), guilde.as_str()), ("Jean Pierre", ""));
        let WorldCommand::Qui { niveau_min, niveau_max, .. } = crate::social::commande_qui("42") else { panic!() };
        assert_eq!((niveau_min, niveau_max), (42, 42));
    }
}

/// TSK-807 : pose l'ecurie recue dans l'etat Lua et annonce `PET_STABLE_SHOW` (premiere liste) ou
/// `PET_STABLE_UPDATE` (liste redemandee apres un ordre).
fn poser_ecurie(engine: &quest3d_lua::LuaEngine, l: &quest3d_net::world::stable::ListeEcurie) {
    use quest3d_lua::state::{EcurieLua, FamilierEcurie};
    let en = |f: &quest3d_net::world::stable::FamilierEnEcurie| FamilierEcurie {
        numero: f.numero,
        creature: f.creature,
        niveau: f.niveau,
        nom: f.nom.clone(),
    };
    let deja_ouverte = {
        let mut st = engine.state.write();
        let ouverte = st.ecurie.as_ref().is_some_and(|e| e.maitre == l.maitre);
        let (selection, curseur) = st.ecurie.as_ref().filter(|_| ouverte).map_or((-1, None), |e| (e.selection, None));
        st.ecurie = Some(EcurieLua {
            maitre: l.maitre,
            emplacements: l.emplacements,
            actif: l.familiers.iter().find(|f| f.actif).map(en),
            en_ecurie: l.familiers.iter().filter(|f| !f.actif).map(en).collect(),
            selection,
            curseur,
        });
        ouverte
    };
    let evenement = if deja_ouverte { "PET_STABLE_UPDATE" } else { "PET_STABLE_SHOW" };
    if let Err(e) = engine.fire_event(evenement, &[]) {
        warn!("[social] {evenement} en echec : {e}");
    }
}
