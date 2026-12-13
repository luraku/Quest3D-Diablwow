//! TSK-659 -- guilde : le roster, les rangs, le MOTD et les gestes de l'onglet de guilde.
//!
//! Tout vient du serveur (`SMSG_GUILD_ROSTER`, `_QUERY_RESPONSE`, `_EVENT`, `_COMMAND_RESULT`,
//! `PLAYER_GUILDID`). Les gestes de Lua (`GuildInvite`, `GuildPromote`...) partent tels quels ;
//! l'etat local ne change qu'a la reponse. Le coffre releve de TSK-545, la charte de TSK-686.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use bevy::prelude::*;
use quest3d_lua::state::{CharteLua, GuildeLua, IntentionGuilde, MembreGuildeLua, RangGuildeLua};
use quest3d_net::world::guilde::{texte_de_la_remise, texte_de_la_signature, texte_de_l_evenement, texte_du_resultat, EvenementGuilde, OrdreGuilde};
use quest3d_net::world::WorldCommand;

use crate::net_entities::PlayerStats;
use crate::net_shared::{WorldStatus, WorldStatusRes};
use crate::social::NomsDuClient;

/// Reponses des hauts faits, posees par `net_movement` (TSK-657).
#[derive(Resource, Default)]
pub struct EvenementsHautsFaits(pub Vec<quest3d_net::world::hauts_faits::EvenementHautFait>);

/// Catalogue des hauts faits lu dans le client : `Achievement.dbc` (62 colonnes, nom 4, description 21, categorie 38,
/// points 39, ordre 40, drapeaux 41, icone 42, recompense 43, precedent 3, faction 1), `Achievement_Category.dbc`
/// (20 colonnes : parent 1, nom 2, drapeaux 18, ordre 19) et `Achievement_Criteria.dbc` (31 colonnes : haut fait 1,
/// genre 2, asset 3, compteur 4, nom 9, drapeaux 26, ordre 30). Dispositions mesurees sur le client reel.
#[derive(Resource, Default)]
pub struct CatalogueHautsFaits {
    pub hauts_faits: Vec<quest3d_lua::state::HautFaitCatalogue>,
    pub categories: Vec<quest3d_lua::state::CategorieHautFait>,
    pub criteres: Vec<quest3d_lua::state::CritereHautFait>,
}

impl CatalogueHautsFaits {
    pub fn load(mpq: &quest3d_mpq::MpqSet) -> Self {
        let table = |fichier: &str, champs: usize| -> Option<quest3d_formats::dbc::DbcTable> {
            let t = mpq.read(&format!("DBFilesClient\\{fichier}")).and_then(|o| quest3d_formats::dbc::DbcTable::parse(&o).ok());
            match t {
                Some(t) if t.field_count == champs => Some(t),
                Some(t) => {
                    warn!("[hauts_faits] {fichier} : {} colonnes, {champs} attendues", t.field_count);
                    None
                }
                None => {
                    warn!("[hauts_faits] {fichier} illisible");
                    None
                }
            }
        };
        let icones: std::collections::HashMap<u32, String> = mpq
            .read("DBFilesClient\\SpellIcon.dbc")
            .and_then(|o| quest3d_formats::dbc::DbcTable::parse(&o).ok())
            .map(|t| {
                (0..t.record_count)
                    .filter_map(|i| t.get_row_by_index(i))
                    .map(|r| (r.get_u32(0), r.get_string(1).to_string()))
                    .filter(|(_, p)| !p.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let hauts_faits = table("Achievement.dbc", 62)
            .map(|t| {
                (0..t.record_count)
                    .filter_map(|i| t.get_row_by_index(i))
                    .map(|r| quest3d_lua::state::HautFaitCatalogue {
                        id: r.get_u32(0),
                        faction: r.get_u32(1) as i32,
                        precedent: r.get_u32(3),
                        nom: r.get_string(4).to_string(),
                        description: r.get_string(21).to_string(),
                        categorie: r.get_u32(38),
                        points: r.get_u32(39),
                        ordre: r.get_u32(40),
                        drapeaux: r.get_u32(41),
                        // TSK-1344 : client 4.4 (pas de `SpellIcon.dbc`) : la colonne est un FileDataID.
                        icone: icones.get(&r.get_u32(42)).cloned().or_else(|| (icones.is_empty() && r.get_u32(42) != 0).then(|| format!("fdid:{}", r.get_u32(42)))).unwrap_or_default(),
                        recompense: r.get_string(43).to_string(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let categories = table("Achievement_Category.dbc", 20)
            .map(|t| {
                (0..t.record_count)
                    .filter_map(|i| t.get_row_by_index(i))
                    .map(|r| quest3d_lua::state::CategorieHautFait {
                        id: r.get_u32(0),
                        parent: r.get_u32(1) as i32,
                        nom: r.get_string(2).to_string(),
                        drapeaux: r.get_u32(18),
                        ordre: r.get_u32(19),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let criteres = table("Achievement_Criteria.dbc", 31)
            .map(|t| {
                (0..t.record_count)
                    .filter_map(|i| t.get_row_by_index(i))
                    .map(|r| quest3d_lua::state::CritereHautFait {
                        id: r.get_u32(0),
                        haut_fait: r.get_u32(1),
                        genre: r.get_u32(2),
                        asset: r.get_u32(3),
                        requis: r.get_u32(4),
                        nom: r.get_string(9).to_string(),
                        drapeaux: r.get_u32(26),
                        ordre: r.get_u32(30),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let c = Self { hauts_faits, categories, criteres };
        info!("[hauts_faits] {} hauts faits, {} categories, {} criteres", c.hauts_faits.len(), c.categories.len(), c.criteres.len());
        c
    }

    pub fn est_vide(&self) -> bool {
        self.hauts_faits.is_empty()
    }
}

/// TSK-1071 : ACHIEVEMENT_EARNED porte l'id du haut fait (AlertFrame_OnEvent le passe a
/// AchievementAlertFrame_ShowAlert ; sans lui, erreur Lua a chaque haut fait).
fn arguments_d_evenement(nom: &str, guid_inspecte: Option<u64>, id_gagne: Option<u32>) -> Vec<String> {
    match (nom, guid_inspecte, id_gagne) {
        ("INSPECT_ACHIEVEMENT_READY", Some(g), _) => vec![format!("0x{g:X}")],
        ("ACHIEVEMENT_EARNED", _, Some(id)) => vec![id.to_string()],
        _ => vec![],
    }
}

/// Applique une reponse de hauts faits. `moi` : GUID du joueur local ; retourne evenements a tirer et message.
pub fn appliquer_hauts_faits(
    h: &mut quest3d_lua::state::HautsFaitsLua,
    ev: quest3d_net::world::hauts_faits::EvenementHautFait,
    moi: u64,
) -> (Vec<&'static str>, Option<String>) {
    use quest3d_net::world::hauts_faits::EvenementHautFait as E;
    match ev {
        E::Tout { acquis, progression } => {
            h.recu = true;
            h.acquis = acquis.into_iter().map(|a| (a.id, a.date.annee, a.date.mois, a.date.jour)).collect();
            h.criteres = progression.into_iter().map(|p| (p.critere, p.compteur)).collect();
            (vec!["RECEIVED_ACHIEVEMENT_LIST", "ACHIEVEMENT_EARNED_REFRESH"], None)
        }
        // Un voisin qui gagne un haut fait n'entre pas dans les miens.
        E::Gagne { guid, id, date } if guid == moi => {
            if !h.acquis.iter().any(|(i, ..)| *i == id) {
                h.acquis.push((id, date.annee, date.mois, date.jour));
            }
            let nom = h.catalogue.iter().find(|c| c.id == id).map(|c| c.nom.clone()).unwrap_or_else(|| format!("#{id}"));
            (vec!["ACHIEVEMENT_EARNED"], Some(format!("Haut fait obtenu : {nom}.")))
        }
        E::Gagne { .. } => (vec![], None),
        E::Critere(p) => {
            match h.criteres.iter_mut().find(|(c, _)| *c == p.critere) {
                Some(c) => c.1 = p.compteur,
                None => h.criteres.push((p.critere, p.compteur)),
            }
            (vec!["CRITERIA_UPDATE"], None)
        }
        E::HautFaitSupprime(id) => {
            h.acquis.retain(|(i, ..)| *i != id);
            (vec!["ACHIEVEMENT_EARNED_REFRESH"], None)
        }
        E::CritereSupprime(id) => {
            h.criteres.retain(|(c, _)| *c != id);
            (vec!["CRITERIA_UPDATE"], None)
        }
        // TSK-953 : hauts faits d'un autre joueur ; premier du royaume ; les titres sont appliques
        // par l'appelant (ils vivent hors de `HautsFaitsLua`).
        E::Inspection { guid, acquis, progression } => {
            h.comparaison = Some((
                guid,
                acquis.into_iter().map(|a| (a.id, a.date.annee, a.date.mois, a.date.jour)).collect(),
                progression.into_iter().map(|p| (p.critere, p.compteur)).collect(),
            ));
            (vec!["INSPECT_ACHIEVEMENT_READY"], None)
        }
        E::PremierDuRoyaume { nom, id, .. } => {
            let haut_fait = h.catalogue.iter().find(|c| c.id == id).map(|c| c.nom.clone()).unwrap_or_else(|| format!("#{id}"));
            (vec![], Some(format!("{nom} est le premier du royaume a obtenir [{haut_fait}] !")))
        }
        E::Titre { .. } => (vec![], None),
    }
}

/// Reponses du calendrier, posees par `net_movement` (TSK-668).
#[derive(Resource, Default)]
pub struct EvenementsCalendrier(pub Vec<quest3d_net::world::calendrier::EvenementCalendrierReseau>);

/// Ce qu'une reponse du calendrier demande a l'hote.
#[derive(Debug, Default, PartialEq)]
pub struct SortieCalendrier {
    /// Evenements Lua a tirer, avec leurs arguments.
    pub tires: Vec<(&'static str, Vec<String>)>,
    pub message: Option<String>,
    /// Relire la liste du calendrier.
    pub relire: bool,
    /// Relire le detail de cet evenement (il est ouvert).
    pub relire_evenement: Option<u64>,
    /// GUID dont le nom manque encore.
    pub noms_a_demander: Vec<u64>,
    /// TSK-816 : fetes dont le serveur a change les dates, a croiser avec `Holidays.dbc` (hote).
    pub fetes_modifiees: Option<Vec<quest3d_net::world::calendrier::FeteCalendrier>>,
}

/// `CALENDAR_FLAG_*` -> 0 joueur, 1 evenement de guilde, 2 annonce de guilde.
fn calendrier_de(drapeaux: u32) -> u8 {
    match (drapeaux & 0x400 != 0, drapeaux & 0x40 != 0) {
        (true, true) => 2,
        (true, false) => 1,
        _ => 0,
    }
}

/// Nom et classe d'un invite : le serveur ne donne que le GUID, le niveau et le statut.
pub type ClasseDe<'a> = &'a dyn Fn(&str) -> (String, String);

fn invite_lua(
    i: &quest3d_net::world::calendrier::InviteDetail,
    nom_de: &dyn Fn(u64) -> String,
    classe_de: ClasseDe,
    sortie: &mut SortieCalendrier,
) -> quest3d_lua::state::InviteCalendrierLua {
    let nom = nom_de(i.guid);
    if nom.is_empty() {
        sortie.noms_a_demander.push(i.guid);
    }
    let (classe, jeton_classe) = classe_de(&nom);
    quest3d_lua::state::InviteCalendrierLua {
        guid: i.guid,
        nom,
        niveau: u32::from(i.niveau),
        classe,
        jeton_classe,
        statut: i.statut,
        rang: i.rang,
        invitation: i.invitation,
        texte: i.texte.clone(),
        de_guilde: i.de_guilde,
        // 946684800 (1er janvier 2000) est la valeur « pas encore repondu » du serveur.
        reponse: (i.heure_reponse.annee > 2000).then_some((
            i.heure_reponse.annee, i.heure_reponse.mois, i.heure_reponse.jour, i.heure_reponse.heure, i.heure_reponse.minute,
        )),
    }
}

/// Applique une reponse du calendrier. `moi` : GUID du joueur local ; `nom_de` retrouve un nom par GUID.
pub fn appliquer_calendrier(
    c: &mut quest3d_lua::state::CalendrierLua,
    ev: quest3d_net::world::calendrier::EvenementCalendrierReseau,
    moi: u64,
    nom_de: &dyn Fn(u64) -> String,
    classe_de: ClasseDe,
) -> SortieCalendrier {
    use quest3d_lua::state::{EvenementCalendrierLua as L, EvenementOuvertLua as O};
    use quest3d_net::world::calendrier::{texte_de_l_erreur, EvenementCalendrierReseau as E};
    let mut sortie = SortieCalendrier::default();
    // Toute reponse du serveur met fin a l'attente d'un ordre.
    let etait_en_attente = std::mem::take(&mut c.action_en_cours);
    match ev {
        E::Calendrier { invitations, evenements, maintenant, verrous } => {
            c.charge = true;
            c.aujourdhui = Some((maintenant.annee, maintenant.mois, maintenant.jour));
            // TSK-816 : les verrous de raid a leur echeance ; les remises suivent (`Complements`).
            let base = (maintenant.annee, maintenant.mois, maintenant.jour, maintenant.heure, maintenant.minute);
            c.maintenant = Some(base);
            c.raids = verrous
                .iter()
                .map(|v| {
                    let (annee, mois, jour, heure, minute) = quest3d_lua::api::calendrier::decaler_date(base, i64::from(v.reste));
                    quest3d_lua::state::RaidCalendrierLua {
                        carte: v.carte, difficulte: v.difficulte, instance: v.instance, annee, mois, jour, heure, minute, ..Default::default()
                    }
                })
                .collect();
            c.en_attente = invitations.iter().filter(|i| i.statut == 0).count() as u32;
            c.evenements = evenements
                .into_iter()
                .map(|e| {
                    // Un evenement dont je suis l'invite porte mon statut et mon invitation ; le mien n'en a pas.
                    let invitation = invitations.iter().find(|i| i.evenement == e.id);
                    L {
                        id: e.id,
                        titre: e.titre,
                        annee: e.heure.annee,
                        mois: e.heure.mois,
                        jour: e.heure.jour,
                        heure: e.heure.heure,
                        minute: e.heure.minute,
                        genre: e.genre,
                        de_guilde: invitation.is_some_and(|i| i.de_guilde),
                        statut: invitation.map(|i| i.statut),
                        invite_par: nom_de(e.createur),
                        invitation: invitation.map_or(0, |i| i.invitation),
                        createur_guid: e.createur,
                        calendrier: calendrier_de(e.drapeaux),
                        rang: invitation.map_or(2, |i| i.rang),
                    }
                })
                .collect();
            for e in &c.evenements {
                if e.invite_par.is_empty() && e.createur_guid != 0 {
                    sortie.noms_a_demander.push(e.createur_guid);
                }
            }
            sortie.tires.push(("CALENDAR_UPDATE_EVENT_LIST", vec![]));
            sortie.tires.push(("CALENDAR_UPDATE_PENDING_INVITES", vec![]));
        }
        // TSK-816 : remises de raid (meme base que les verrous) ; les fetes vont a l'hote, qui a `Holidays.dbc`.
        E::Complements { remises, fetes } => {
            if let Some(base) = c.maintenant {
                c.raids.retain(|r| !r.reinitialisation);
                for r in remises.iter().filter(|r| r.dans > 0) {
                    let (annee, mois, jour, heure, minute) = quest3d_lua::api::calendrier::decaler_date(base, i64::from(r.dans));
                    c.raids.push(quest3d_lua::state::RaidCalendrierLua {
                        carte: r.carte, reinitialisation: true, annee, mois, jour, heure, minute, ..Default::default()
                    });
                }
            }
            sortie.fetes_modifiees = Some(fetes);
            sortie.tires.push(("CALENDAR_UPDATE_EVENT_LIST", vec![]));
        }
        E::EnAttente(n) => {
            c.en_attente = n;
            sortie.tires.push(("CALENDAR_UPDATE_PENDING_INVITES", vec![]));
        }
        E::Resultat { erreur, parametre } => {
            sortie.message = texte_de_l_erreur(erreur, &parametre);
            if let Some(m) = &sortie.message {
                sortie.tires.push(("CALENDAR_UPDATE_ERROR", vec![m.clone()]));
            }
        }
        E::Detail(d) => match d.envoi {
            // Ajout ou copie reussis : le brouillon se ferme et la liste est relue.
            1 | 2 => {
                c.ouvert = None;
                sortie.relire = true;
                sortie.tires.push(("CALENDAR_CLOSE_EVENT", vec![]));
            }
            _ => {
                let attendu = c.ouvert.as_ref().is_some_and(|o| o.id == d.id);
                if attendu {
                    let ancien = c.ouvert.take().unwrap_or_default();
                    let invitations: Vec<_> = d.invites.iter().map(|i| invite_lua(i, nom_de, classe_de, &mut sortie)).collect();
                    let createur = nom_de(d.createur);
                    if createur.is_empty() {
                        sortie.noms_a_demander.push(d.createur);
                    }
                    let mut o = O {
                        id: d.id,
                        brouillon: false,
                        titre: d.titre,
                        description: d.description,
                        genre: d.genre,
                        repetition: d.repetition,
                        max_invites: d.max_invites,
                        donjon: d.donjon,
                        drapeaux: d.drapeaux,
                        annee: d.heure.annee,
                        mois: d.heure.mois,
                        jour: d.heure.jour,
                        heure: d.heure.heure,
                        minute: d.heure.minute,
                        createur,
                        createur_guid: d.createur,
                        guilde: d.guilde,
                        calendrier: calendrier_de(d.drapeaux),
                        ma_invitation: invitations.iter().find(|i| i.guid == moi).map_or(ancien.ma_invitation, |i| i.invitation),
                        invitations,
                        selection: 0,
                        tri: ancien.tri,
                        position: ancien.position,
                        modifie: false,
                    };
                    let tri = o.tri.clone();
                    o.invitations.sort_by(|a, b| match tri.0.as_str() {
                        "level" => a.niveau.cmp(&b.niveau),
                        "class" => a.classe.cmp(&b.classe),
                        "status" => a.statut.cmp(&b.statut),
                        _ => a.nom.to_lowercase().cmp(&b.nom.to_lowercase()),
                    });
                    if tri.1 {
                        o.invitations.reverse();
                    }
                    c.ouvert = Some(o);
                    sortie.tires.push(("CALENDAR_OPEN_EVENT", vec![]));
                }
            }
        },
        E::Invitation { invite, evenement, invitation, niveau, statut, heure_reponse, .. } => {
            if let Some(o) = c.ouvert.as_mut().filter(|o| o.id == evenement || (o.brouillon && evenement == 0)) {
                let nom = nom_de(invite);
                if nom.is_empty() {
                    sortie.noms_a_demander.push(invite);
                }
                let (classe, jeton_classe) = classe_de(&nom);
                let nouvelle = quest3d_lua::state::InviteCalendrierLua {
                    guid: invite,
                    nom,
                    niveau: u32::from(niveau),
                    classe,
                    jeton_classe,
                    statut,
                    rang: 0,
                    invitation,
                    texte: String::new(),
                    de_guilde: false,
                    reponse: heure_reponse.filter(|h| h.annee > 2000).map(|h| (h.annee, h.mois, h.jour, h.heure, h.minute)),
                };
                match o.invitations.iter_mut().find(|i| i.guid == invite) {
                    Some(i) => *i = quest3d_lua::state::InviteCalendrierLua { rang: i.rang, ..nouvelle },
                    None => o.invitations.push(nouvelle),
                }
                sortie.tires.push(("CALENDAR_UPDATE_INVITE_LIST", vec![]));
            } else {
                // Une invitation a un evenement que ce client n'a pas ouvert : la liste doit etre relue.
                sortie.relire = true;
            }
        }
        E::StatutInvite { invite, evenement, statut, rang, heure_reponse } => {
            if let Some(i) = c.ouvert.as_mut().filter(|o| o.id == evenement).and_then(|o| o.invitations.iter_mut().find(|i| i.guid == invite)) {
                i.statut = statut;
                i.rang = rang;
                i.reponse = (heure_reponse.annee > 2000).then_some((heure_reponse.annee, heure_reponse.mois, heure_reponse.jour, heure_reponse.heure, heure_reponse.minute));
                sortie.tires.push(("CALENDAR_UPDATE_INVITE_LIST", vec![]));
            }
            if invite == moi {
                if let Some(e) = c.evenements.iter_mut().find(|e| e.id == evenement) {
                    e.statut = Some(statut);
                    sortie.tires.push(("CALENDAR_UPDATE_EVENT_LIST", vec![]));
                }
                c.en_attente = c.evenements.iter().filter(|e| e.invitation != 0 && e.statut == Some(0)).count() as u32;
                sortie.tires.push(("CALENDAR_UPDATE_PENDING_INVITES", vec![]));
            }
        }
        E::EvenementRetire(id) => {
            c.evenements.retain(|e| e.id != id);
            if c.ouvert.as_ref().is_some_and(|o| o.id == id) {
                c.ouvert = None;
                sortie.tires.push(("CALENDAR_CLOSE_EVENT", vec![]));
            }
            c.en_attente = c.evenements.iter().filter(|e| e.invitation != 0 && e.statut == Some(0)).count() as u32;
            sortie.tires.push(("CALENDAR_UPDATE_EVENT_LIST", vec![]));
            sortie.tires.push(("CALENDAR_UPDATE_PENDING_INVITES", vec![]));
        }
        E::Relecture(evenement) => {
            sortie.relire = true;
            sortie.relire_evenement = evenement.filter(|id| c.ouvert.as_ref().is_some_and(|o| o.id == *id));
        }
    }
    if etait_en_attente {
        sortie.tires.push(("CALENDAR_ACTION_PENDING", vec![]));
    }
    sortie
}

/// Complete les noms arrives depuis la derniere image ; vrai si quelque chose a change.
pub fn completer_les_noms(c: &mut quest3d_lua::state::CalendrierLua, nom_de: &dyn Fn(u64) -> String, classe_de: ClasseDe) -> bool {
    let mut change = false;
    for e in c.evenements.iter_mut().filter(|e| e.invite_par.is_empty() && e.createur_guid != 0) {
        let nom = nom_de(e.createur_guid);
        if !nom.is_empty() {
            e.invite_par = nom;
            change = true;
        }
    }
    if let Some(o) = c.ouvert.as_mut() {
        if o.createur.is_empty() && o.createur_guid != 0 {
            let nom = nom_de(o.createur_guid);
            change |= !nom.is_empty();
            o.createur = nom;
        }
        for i in o.invitations.iter_mut().filter(|i| i.nom.is_empty()) {
            let nom = nom_de(i.guid);
            if !nom.is_empty() {
                (i.classe, i.jeton_classe) = classe_de(&nom);
                i.nom = nom;
                change = true;
            }
        }
    }
    change
}

fn heure_de(annee: u32, mois: u32, jour: u32, heure: u32, minute: u32) -> quest3d_net::world::calendrier::HeureCompacte {
    quest3d_net::world::calendrier::HeureCompacte { annee, mois, jour, heure, minute }
}

/// Ordre du protocole pour un geste d'edition ; `Relire` est traite a part.
pub fn ordre_calendrier(i: quest3d_lua::state::IntentionCalendrier) -> Option<quest3d_net::world::calendrier::OrdreCalendrier> {
    use quest3d_lua::state::IntentionCalendrier as I;
    use quest3d_net::world::calendrier::{EvenementEcrit, OrdreCalendrier as O};
    let ecrit = |c: quest3d_lua::state::ContenuCalendrierLua| EvenementEcrit {
        titre: c.titre,
        description: c.description,
        genre: c.genre,
        repetition: c.repetition,
        max_invites: c.max_invites,
        donjon: c.donjon,
        heure: heure_de(c.annee, c.mois, c.jour, c.heure, c.minute),
        drapeaux: c.drapeaux,
        invites: c.invites,
    };
    Some(match i {
        I::Relire => return None,
        I::Evenement(id) => O::Evenement(id),
        I::Ecrire { existant: None, contenu } => O::Ajouter(ecrit(contenu)),
        I::Ecrire { existant: Some((evenement, invitation)), contenu } => O::MettreAJour { evenement, invitation, contenu: ecrit(contenu) },
        I::Supprimer(id) => O::Supprimer(id),
        I::Copier { evenement, invitation, annee, mois, jour, heure, minute } => {
            O::Copier { evenement, invitation, heure: heure_de(annee, mois, jour, heure, minute) }
        }
        I::Inviter { evenement, invitation, nom, pre, guilde } => O::Inviter { evenement, invitation, nom, pre_invitation: pre, guilde },
        I::Repondre { evenement, invitation, statut } => O::Repondre { evenement, invitation, statut },
        I::Inscrire { evenement, provisoire } => O::Inscrire { evenement, provisoire },
        I::RetirerInvite { invite, invitation, ma_invitation, evenement } => O::RetirerInvite { invite, invitation, mon_invitation: ma_invitation, evenement },
        I::Statut { invite, evenement, invitation, ma_invitation, statut } => O::Statut { invite, evenement, invitation, mon_invitation: ma_invitation, statut },
        I::Moderateur { invite, evenement, invitation, ma_invitation, rang } => O::Moderateur { invite, evenement, invitation, mon_invitation: ma_invitation, rang },
    })
}

/// Reponses de guilde, posees par `net_movement`.
#[derive(Resource, Default)]
pub struct EvenementsGuilde(pub Vec<EvenementGuilde>);

/// Ce qu'une reponse change cote Lua : evenements a tirer, message, relecture du roster.
#[derive(Debug, Default, PartialEq)]
pub struct SortieGuilde {
    pub evenements: Vec<(&'static str, Vec<String>)>,
    pub message: Option<String>,
    pub relire: bool,
    /// Ordres a envoyer en suite de la reponse (requete de charte).
    pub ordres: Vec<OrdreGuilde>,
    /// TSK-1346 : objets cites (recompenses, actualites d'objet) dont le nom et l'icone sont a demander.
    pub objets: Vec<u32>,
}

/// Transfert d'objet du coffre pour un geste, `None` pour tout autre geste.
fn transfert_de(i: &IntentionGuilde) -> Option<quest3d_net::world::bank::TransfertCoffre> {
    use quest3d_net::world::bank::TransfertCoffre as T;
    match *i {
        IntentionGuilde::CoffreVersSac { onglet, emplacement, nombre } => Some(T::VersLeSacAuto { onglet, emplacement, nombre }),
        IntentionGuilde::CoffreDeplacer { de_onglet, de_emplacement, onglet, emplacement, nombre } => {
            Some(T::DansLeCoffre { de_onglet, de_emplacement, onglet, emplacement, nombre })
        }
        _ => None,
    }
}

/// Ordre du protocole pour un geste ; `None` pour les gestes locaux ou sans cible connue.
fn ordre_de(i: IntentionGuilde, charte: &CharteLua, guid_de: &dyn Fn(&str) -> Option<u64>) -> Option<OrdreGuilde> {
    Some(match i {
        IntentionGuilde::Roster => OrdreGuilde::Roster,
        IntentionGuilde::Info => OrdreGuilde::Info,
        IntentionGuilde::Inviter(n) => OrdreGuilde::Inviter(n),
        IntentionGuilde::Accepter => OrdreGuilde::Accepter,
        IntentionGuilde::Refuser => OrdreGuilde::Refuser,
        IntentionGuilde::Quitter => OrdreGuilde::Quitter,
        IntentionGuilde::Dissoudre => OrdreGuilde::Dissoudre,
        IntentionGuilde::Exclure(n) => OrdreGuilde::Exclure(n),
        IntentionGuilde::Promouvoir(n) => OrdreGuilde::Promouvoir(n),
        IntentionGuilde::Retrograder(n) => OrdreGuilde::Retrograder(n),
        IntentionGuilde::Chef(n) => OrdreGuilde::Chef(n),
        IntentionGuilde::Motd(t) => OrdreGuilde::Motd(t),
        IntentionGuilde::NotePublique { nom, note } => OrdreGuilde::NotePublique { nom, note },
        IntentionGuilde::NoteOfficier { nom, note } => OrdreGuilde::NoteOfficier { nom, note },
        IntentionGuilde::TexteInfo(t) => OrdreGuilde::TexteInfo(t),
        IntentionGuilde::Permissions => OrdreGuilde::Permissions,
        IntentionGuilde::JournalDeBanque(o) => OrdreGuilde::JournalDeBanque(o),
        IntentionGuilde::JournalDEvenements => OrdreGuilde::JournalDEvenements,
        IntentionGuilde::Actualites => OrdreGuilde::Actualites,
        IntentionGuilde::Recompenses => OrdreGuilde::Recompenses,
        IntentionGuilde::Defis => OrdreGuilde::Defis,
        IntentionGuilde::DefinirRang { id, droits, nom, retrait_or } => OrdreGuilde::DefinirRang { id, droits, nom, retrait_or, onglets: Vec::new() },
        IntentionGuilde::AjouterRang(n) => OrdreGuilde::AjouterRang(n),
        IntentionGuilde::SupprimerRang => OrdreGuilde::SupprimerRang,
        IntentionGuilde::AcheterCharte(nom) => OrdreGuilde::AcheterCharte { pnj: charte.vendeur?.0, nom },
        IntentionGuilde::CoffreVersSac { .. } | IntentionGuilde::CoffreDeplacer { .. } => return None,
        IntentionGuilde::RenommerCharte(nom) if charte.ouverte => OrdreGuilde::RenommerCharte { charte: charte.guid, nom },
        IntentionGuilde::RefuserCharte if charte.ouverte => OrdreGuilde::RefuserCharte(charte.guid),
        IntentionGuilde::TexteDeBanque { onglet, texte } => OrdreGuilde::TexteDeBanque { onglet, texte },
        IntentionGuilde::DemanderTexteDeBanque(onglet) => OrdreGuilde::DemanderTexteDeBanque(onglet),
        IntentionGuilde::SignerCharte if charte.ouverte => OrdreGuilde::SignerCharte(charte.guid),
        IntentionGuilde::RendreCharte if charte.ouverte => OrdreGuilde::RendreCharte(charte.guid),
        IntentionGuilde::ProposerCharte(nom) if charte.ouverte => OrdreGuilde::ProposerCharte { charte: charte.guid, cible: guid_de(&nom)? },
        _ => return None,
    })
}

/// Applique une reponse du serveur a l'etat de guilde. `nom_local` retrouve le rang du joueur.
pub fn appliquer(g: &mut GuildeLua, ev: EvenementGuilde, noms: &NomsDuClient, nom_local: &str, nom_de: &dyn Fn(u64) -> String) -> SortieGuilde {
    let mut sortie = SortieGuilde::default();
    match ev {
        EvenementGuilde::Roster { motd, info, rangs, membres } => {
            g.dans_guilde = true;
            g.motd = motd;
            g.info = info;
            // Les noms de rang viennent de la requete ; le roster apporte les droits.
            let noms_de_rang: Vec<String> = g.rangs.iter().map(|r| r.nom.clone()).collect();
            g.rangs = rangs
                .into_iter()
                .enumerate()
                .map(|(i, r)| RangGuildeLua { nom: noms_de_rang.get(i).cloned().unwrap_or_default(), droits: r.droits })
                .collect();
            g.membres = membres
                .into_iter()
                .map(|m| MembreGuildeLua {
                    guid: m.guid,
                    jeton_classe: crate::gui_host::get_class_name(m.classe).0.to_string(),
                    classe: noms.classe(u32::from(m.classe)).unwrap_or_default().to_string(),
                    zone: u32::try_from(m.zone).ok().and_then(|z| noms.zone(z)).unwrap_or_default().to_string(),
                    nom: m.nom,
                    rang: m.rang,
                    niveau: u32::from(m.niveau),
                    note: m.note,
                    note_officier: m.note_officier,
                    en_ligne: m.statut & 1 != 0,
                    statut: m.statut,
                    jours_hors_ligne: m.derniere_connexion,
                })
                .collect();
            g.rang_local = g.membres.iter().find(|m| m.nom.eq_ignore_ascii_case(nom_local)).map(|m| m.rang);
            sortie.evenements.push(("GUILD_ROSTER_UPDATE", vec![]));
            sortie.evenements.push(("PLAYER_GUILD_UPDATE", vec!["player".into()]));
        }
        EvenementGuilde::Requete { nom, rangs, .. } => {
            g.nom = nom;
            for (i, n) in rangs.into_iter().enumerate() {
                if g.rangs.len() <= i {
                    g.rangs.push(RangGuildeLua::default());
                }
                g.rangs[i].nom = n;
            }
            sortie.evenements.push(("PLAYER_GUILD_UPDATE", vec!["player".into()]));
        }
        EvenementGuilde::Info { nom, membres, comptes, .. } => {
            g.nom = nom;
            g.nb_comptes = comptes;
            let _ = membres;
            sortie.evenements.push(("PLAYER_GUILD_UPDATE", vec!["player".into()]));
        }
        EvenementGuilde::Invitation { inviteur, guilde } => {
            sortie.evenements.push(("GUILD_INVITE_REQUEST", vec![inviteur.clone(), guilde.clone()]));
            g.invitation = Some((inviteur, guilde));
        }
        EvenementGuilde::Evenement { genre, params, .. } => {
            // TSK-1344 : le message du jour est affiche par le chat du FrameXML (`GUILD_MOTD`) : l'ecrire aussi le
            // doublait ; la connexion du joueur lui-meme ne s'annonce pas (le serveur l'envoie, le client la tait).
            let soi = params.first().is_some_and(|n| n.eq_ignore_ascii_case(nom_local));
            sortie.message = match genre {
                2 => None,
                12 | 13 if soi => None,
                _ => texte_de_l_evenement(genre, &params),
            };
            match genre {
                2 => {
                    g.motd = params.first().cloned().unwrap_or_default();
                    sortie.evenements.push(("GUILD_MOTD", vec![g.motd.clone()]));
                }
                // Dissolution, depart ou expulsion du joueur : la guilde disparait de l'etat.
                8 => *g = GuildeLua::default(),
                4 | 5 if params.first().is_some_and(|n| n.eq_ignore_ascii_case(nom_local)) => *g = GuildeLua::default(),
                _ => {}
            }
            // Tout autre changement (rang, arrivee, depart, connexion) : le roster doit etre relu.
            sortie.relire = !matches!(genre, 2 | 8) && g.dans_guilde;
            sortie.evenements.push(("GUILD_ROSTER_UPDATE", vec![]));
            sortie.evenements.push(("PLAYER_GUILD_UPDATE", vec!["player".into()]));
        }
        EvenementGuilde::ListeChartes { pnj, prix, signatures, entrees } => {
            g.charte.vendeur = Some((pnj, prix));
            g.charte.requises = signatures;
            // Le maitre de guilde (une charte) ouvre `GuildRegistrarFrame` ; le maitre d'arene (trois) ouvre son propre cadre.
            sortie.evenements.push((if entrees == 1 { "GUILD_REGISTRAR_SHOW" } else { "PETITION_VENDOR_SHOW" }, vec![]));
        }
        EvenementGuilde::SignaturesCharte { charte, proprietaire, id, signataires } => {
            let ouverture = !g.charte.ouverte || g.charte.guid != charte;
            g.charte.ouverte = true;
            g.charte.guid = charte;
            g.charte.id = id;
            g.charte.proprietaire_guid = proprietaire;
            g.charte.proprietaire = nom_de(proprietaire);
            g.charte.signataires = signataires.iter().map(|&s| nom_de(s)).collect();
            // Le titre et le nombre de signatures requises se demandent a part, comme le client d'origine.
            if ouverture || g.charte.titre.is_empty() {
                sortie.ordres.push(OrdreGuilde::RequeteCharte { id, charte });
            }
            sortie.evenements.push(("PETITION_SHOW", vec![]));
        }
        EvenementGuilde::InfosCharte { id, proprietaire, nom, requises, maximum } => {
            if g.charte.id == id {
                g.charte.titre = nom;
                g.charte.requises = requises;
                g.charte.maximum = maximum;
                g.charte.proprietaire_guid = proprietaire;
                g.charte.proprietaire = nom_de(proprietaire);
                sortie.evenements.push(("PETITION_SHOW", vec![]));
            }
        }
        EvenementGuilde::ResultatSignature { joueur, resultat, .. } => {
            sortie.message = Some(texte_de_la_signature(resultat).to_string());
            let nom = nom_de(joueur);
            if resultat == 0 && g.charte.ouverte && !nom.is_empty() && !g.charte.signataires.contains(&nom) {
                g.charte.signataires.push(nom);
                sortie.evenements.push(("PETITION_SHOW", vec![]));
            }
        }
        EvenementGuilde::ResultatRemise(resultat) => {
            sortie.message = texte_de_la_remise(resultat).map(str::to_string);
            if resultat == 0 {
                g.charte = CharteLua::default();
                sortie.evenements.push(("PETITION_CLOSED", vec![]));
            }
        }
        // TSK-984 lot S : droits du joueur et journaux.
        EvenementGuilde::Permissions { rang, droits, retrait_or, onglets_achetes, onglets } => {
            g.permissions = Some(quest3d_lua::state::PermissionsGuildeLua { rang, droits, retrait_or, onglets_achetes, onglets });
            sortie.evenements.push(("GUILDBANK_UPDATE_TABS", vec![]));
        }
        // TSK-996.
        EvenementGuilde::CharteRenommee { charte, nom } => {
            if g.charte.guid == charte {
                g.charte.titre = nom;
                sortie.evenements.push(("PETITION_SHOW", vec![]));
            }
        }
        EvenementGuilde::CharteRefusee(joueur) => {
            sortie.message = Some(format!("{} a refuse de signer la charte.", nom_de(joueur)));
        }
        EvenementGuilde::ResultatDEmbleme(code) => {
            sortie.message = Some(match code {
                0 => "Le tabard de guilde est enregistre.".into(),
                1 => "Vous n'etes pas dans une guilde.".into(),
                2 => "Seul le chef de guilde peut changer le tabard.".into(),
                3 => "Vous n'avez pas assez d'or pour le tabard.".into(),
                _ => "Impossible d'enregistrer le tabard.".into(),
            });
            if code == 0 {
                sortie.relire = true;
            }
        }
        EvenementGuilde::TabardActif(_) => sortie.evenements.push(("OPEN_TABARD_FRAME", vec![])),
        EvenementGuilde::TexteDeBanque { onglet, texte } => {
            g.textes_de_banque.insert(onglet, texte);
            sortie.evenements.push(("GUILDBANK_UPDATE_TEXT", vec![(onglet as u32 + 1).to_string()]));
        }
        EvenementGuilde::JournalDEvenements(lignes) => {
            g.journal_d_evenements = lignes
                .into_iter()
                .map(|l| quest3d_lua::state::EvenementDeGuildeLua {
                    genre: ["", "invite", "join", "promote", "demote", "remove", "quit"].get(l.genre as usize).copied().unwrap_or("").to_string(),
                    joueur1: nom_de(l.joueur1),
                    joueur2: if l.joueur2 == 0 { String::new() } else { nom_de(l.joueur2) },
                    rang: l.rang,
                    depuis_s: l.depuis_s,
                })
                .collect();
            sortie.evenements.push(("GUILD_EVENT_LOG_UPDATE", vec![]));
        }
        EvenementGuilde::JournalDeBanque { onglet, lignes } => {
            let lignes = lignes
                .into_iter()
                .map(|l| {
                    let or = quest3d_net::world::guilde::ligne_d_or(l.genre);
                    quest3d_lua::state::TransactionGuildeLua {
                        genre: match l.genre {
                            1 | 4 => "deposit",
                            2 | 5 => "withdraw",
                            3 | 7 => "move",
                            6 => "repair",
                            9 => "buyTab",
                            _ => "unknown",
                        }
                        .to_string(),
                        joueur: nom_de(l.joueur),
                        objet: if or { 0 } else { l.valeur },
                        nombre: l.nombre,
                        argent: if or { l.valeur } else { 0 },
                        onglet1: onglet,
                        onglet2: l.onglet_cible,
                        depuis_s: l.depuis_s,
                    }
                })
                .collect();
            g.journaux_de_banque.retain(|(o, _)| *o != onglet);
            g.journaux_de_banque.push((onglet, lignes));
            sortie.evenements.push(("GUILDBANKLOG_UPDATE", vec![]));
        }
        // TSK-1346 (Cata) : actualites (epinglees d'abord, puis les plus recentes), recompenses et defis.
        EvenementGuilde::Actualites(v) => {
            let mut v: Vec<_> = v
                .into_iter()
                .map(|a| {
                    let qui = if a.nom.is_empty() && a.membre != 0 { nom_de(a.membre) } else { a.nom };
                    // `WowTime` compacte : jour de semaine bits 11-13, jour 14-19, mois 20-23, annee depuis 2000 24-28.
                    let d = a.date;
                    quest3d_lua::state::ActualiteGuildeLua {
                        id: a.id,
                        genre: a.genre,
                        epinglee: a.drapeaux & 1 != 0,
                        qui,
                        donnees: a.donnees,
                        jour_semaine: (d >> 11) & 7,
                        jour: (d >> 14) & 0x3F,
                        mois: (d >> 20) & 0xF,
                        annee: 2000 + ((d >> 24) & 0x1F),
                    }
                })
                .collect();
            let cle = |a: &quest3d_lua::state::ActualiteGuildeLua| (!a.epinglee, std::cmp::Reverse((a.annee, a.mois, a.jour, a.id)));
            v.sort_by_key(cle);
            // Objets ramasses, fabriques, achetes ou legendaires : leur lien est construit par `GetItemInfo`.
            sortie.objets = v.iter().filter(|a| matches!(a.genre, 3 | 4 | 5 | 8)).filter_map(|a| u32::try_from(a.donnees[0]).ok()).collect();
            g.actualites = v;
            sortie.evenements.push(("GUILD_NEWS_UPDATE", vec![]));
        }
        EvenementGuilde::Recompenses(v) => {
            g.recompenses = v.into_iter().map(|r| (r.objet, r.hauts_faits.first().copied().unwrap_or(0), r.races, r.reputation_min, r.cout)).collect();
            sortie.objets = g.recompenses.iter().map(|r| r.0).collect();
            sortie.evenements.push(("GUILD_REWARDS_LIST", vec![]));
        }
        EvenementGuilde::Defis(v) => {
            g.defis = v;
            sortie.evenements.push(("GUILD_CHALLENGE_UPDATED", vec![]));
        }
        EvenementGuilde::Resultat { commande, nom, resultat } => {
            // TSK-1157 : 9 sur la commande « roster » dit seulement « pas de guilde » : le client d'origine
            // ne demande pas le roster hors guilde, il n'affiche donc rien ici.
            sortie.message = if commande == 5 && resultat == 9 { None } else { texte_du_resultat(&nom, resultat) };
            // 20 force une relecture du roster ; 9 sur la commande « roster » : pas de guilde.
            sortie.relire = resultat == 20;
            if commande == 5 && resultat == 9 {
                *g = GuildeLua::default();
                sortie.evenements.push(("PLAYER_GUILD_UPDATE", vec!["player".into()]));
            }
        }
    }
    sortie
}

/// Le roster et les informations partent a l'entree en jeu si le joueur est dans une guilde.
pub fn roster_a_l_entree(guilde: Option<u32>) -> bool {
    guilde.is_some_and(|g| g != 0)
}

#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn guilde_system(
    mut evenements: ResMut<EvenementsGuilde>,
    noms: Option<Res<NomsDuClient>>,
    world_conn: Option<Res<crate::net_movement::WorldConnection>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut chat_log: Option<ResMut<crate::chat_ui::ChatLog>>,
    stats: Option<Res<PlayerStats>>,
    noms_joueurs: Option<Res<crate::net_entities::NameCache>>,
    coffre: Option<Res<crate::bank_ui::GuildBankWindowState>>,
    statut: Option<Res<WorldStatusRes>>,
    mut calendrier: ResMut<EvenementsCalendrier>,
    mut hauts_faits: ResMut<EvenementsHautsFaits>,
    // TSK-816 : avec les fetes du calendrier (`Holidays.dbc`) ; groupees, la fonction est a 16 parametres.
    (catalogue, catalogue_fetes): (Option<Res<CatalogueHautsFaits>>, Option<Res<crate::fetes_calendrier::CatalogueDesFetes>>),
    guid_joueur: Option<Res<crate::net_movement::LocalPlayerGuid>>,
    icones: Option<Res<crate::icon_cache::IconCache>>,
    mut demarre: Local<bool>,
    mut id_demande: Local<u32>,
) {
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };
    let en_jeu = statut.as_ref().is_some_and(|s| matches!(s.0, WorldStatus::InWorld { .. }));
    let envoyer = |ordre: OrdreGuilde| {
        if let Some(conn) = world_conn.as_ref() {
            conn.send(WorldCommand::OrdreGuilde(ordre));
        }
    };
    if !en_jeu {
        // Changement de personnage ou deconnexion : aucune guilde fantome.
        if *demarre {
            *demarre = false;
            *id_demande = 0;
            engine.state.write().guilde = GuildeLua::default();
        }
        evenements.0.clear();
        calendrier.0.clear();
        hauts_faits.0.clear();
        engine.state.write().calendrier = Default::default();
        engine.state.write().hauts_faits = Default::default();
        return;
    }
    // Comme le client d'origine : roster et informations a l'entree en jeu, seulement dans une guilde
    // (`PLAYER_GUILDID`, attendu avant de decider) : sans guilde, le serveur repondait « Vous n'etes pas
    // dans une guilde. » a chaque connexion.
    let guilde_du_joueur = stats.as_ref().and_then(|s| s.guild_id);
    let deja_en_jeu = *demarre;
    if !*demarre && guilde_du_joueur.is_some() {
        *demarre = true;
        if roster_a_l_entree(guilde_du_joueur) {
            envoyer(OrdreGuilde::Roster);
            envoyer(OrdreGuilde::Info);
        }
        if let Some(conn) = world_conn.as_ref() {
            conn.send(WorldCommand::DemanderCalendrier(true));
        }
    }
    if std::mem::take(&mut engine.state.write().pending_calendrier) {
        if let Some(conn) = world_conn.as_ref() {
            conn.send(WorldCommand::DemanderCalendrier(true));
        }
    }
    // Le nom des rangs et de la guilde se demande par identifiant (`PLAYER_GUILDID`).
    match stats.as_ref().and_then(|s| s.guild_id) {
        Some(0) if *id_demande != 0 => {
            *id_demande = 0;
            engine.state.write().guilde = GuildeLua::default();
            let _ = engine.fire_event("PLAYER_GUILD_UPDATE", &["player"]);
        }
        Some(id) if id != 0 && id != *id_demande => {
            *id_demande = id;
            envoyer(OrdreGuilde::Requete(id));
            // TSK-1344 : guilde rejointe ou creee apres l'entree en jeu : le roster (qui pose `IsInGuild`) n'etait
            // demande qu'a l'entree ; sans lui, `GetGuildInfo` restait vide jusqu'a la reconnexion.
            if deja_en_jeu {
                envoyer(OrdreGuilde::Roster);
                envoyer(OrdreGuilde::Info);
            }
        }
        _ => {}
    }
    let nom_de = |g: u64| noms_joueurs.as_ref().and_then(|n| n.players.get(&g).cloned()).unwrap_or_default();
    let guid_de = |nom: &str| noms_joueurs.as_ref().and_then(|n| n.players.iter().find(|(_, v)| v.eq_ignore_ascii_case(nom)).map(|(g, _)| *g));
    // TSK-1113 : la liste est prise avant la boucle ; dans l'en-tete du `for`, le verrou d'ecriture vivait toute la
    // boucle et le `state.write()` du corps bloquait le fil pour toujours (client fige au premier `FermerCharte`).
    let intentions = std::mem::take(&mut engine.state.write().intentions_guilde);
    for i in intentions {
        info!("[guilde] demande : {i:?}");
        if i == IntentionGuilde::FermerCharte {
            engine.state.write().guilde.charte.ouverte = false;
            let _ = engine.fire_event("PETITION_CLOSED", &[]);
            continue;
        }
        // TSK-545 : les objets du coffre partent vers le coffre ouvert, jamais vers un GUID suppose.
        if let Some(t) = transfert_de(&i) {
            match coffre.as_ref().filter(|c| c.open && c.vault_guid != 0) {
                Some(c) => {
                    if let Some(conn) = world_conn.as_ref() {
                        conn.send(WorldCommand::GuildBankSwapItems { vault_guid: c.vault_guid, transfert: t });
                    }
                }
                None => {
                    if let Some(chat) = chat_log.as_mut() {
                        chat.push_system("Le coffre de guilde n'est pas ouvert.");
                    }
                }
            }
            continue;
        }
        let ordre = ordre_de(i.clone(), &engine.state.read().guilde.charte, &guid_de);
        match ordre {
            Some(o) => envoyer(o),
            None => {
                if let Some(chat) = chat_log.as_mut() {
                    chat.push_system("Impossible d'envoyer cette demande de charte (charte fermee, joueur ou vendeur inconnu).");
                }
            }
        }
    }
    if let Some(c) = catalogue.as_ref().filter(|c| !c.est_vide()) {
        let mut st = engine.state.write();
        if st.hauts_faits.catalogue.is_empty() {
            st.hauts_faits.catalogue = c.hauts_faits.clone();
            st.hauts_faits.categories = c.categories.clone();
            st.hauts_faits.criteres_catalogue = c.criteres.clone();
        }
    }
    let moi = guid_joueur.as_ref().map_or(0, |g| g.0);
    for ev in std::mem::take(&mut hauts_faits.0) {
        // TSK-953 : un titre gagne ou perdu touche le masque et les evenements de titre.
        if let quest3d_net::world::hauts_faits::EvenementHautFait::Titre { index, gagne } = ev {
            let nom_du_titre = {
                let mut st = engine.state.write();
                if (index as usize) < 192 {
                    let (mot, bit) = (index as usize / 32, index % 32);
                    if gagne {
                        st.titres_connus[mot] |= 1 << bit;
                    } else {
                        st.titres_connus[mot] &= !(1 << bit);
                    }
                }
                let feminin = st.player_sheet.gender == 3;
                st.titres.iter().find(|(b, ..)| *b == index).map(|(_, m, f)| if feminin { f.clone() } else { m.clone() }).unwrap_or_default()
            };
            let evenement = if gagne { "NEW_TITLE_EARNED" } else { "OLD_TITLE_LOST" };
            let _ = engine.fire_event(evenement, &[nom_du_titre.as_str()]);
            let _ = engine.fire_event("KNOWN_TITLES_UPDATE", &[]);
            if let Some(chat) = chat_log.as_mut() {
                if gagne && !nom_du_titre.is_empty() {
                    chat.push_system(&format!("Nouveau titre : {}", nom_du_titre.replace("%s", "").trim()));
                }
            }
            continue;
        }
        let guid_inspecte = if let quest3d_net::world::hauts_faits::EvenementHautFait::Inspection { guid, .. } = &ev { Some(*guid) } else { None };
        let id_gagne = if let quest3d_net::world::hauts_faits::EvenementHautFait::Gagne { id, .. } = &ev { Some(*id) } else { None };
        let (tires, message) = appliquer_hauts_faits(&mut engine.state.write().hauts_faits, ev, moi);
        if let (Some(chat), Some(t)) = (chat_log.as_mut(), message.as_deref()) {
            chat.push_system(t);
        }
        for nom in tires {
            let args = arguments_d_evenement(nom, guid_inspecte, id_gagne);
            let resultat = engine.fire_event(nom, &args.iter().map(String::as_str).collect::<Vec<_>>());
            if let Err(e) = resultat {
                warn!("[hauts_faits] {nom} en echec : {e}");
            }
        }
    }
    // Classe d'un invite : le serveur ne la donne pas, on la retrouve dans le roster de guilde et la liste d'amis.
    let classes: std::collections::HashMap<String, (String, String)> = {
        let st = engine.state.read();
        st.guilde
            .membres
            .iter()
            .map(|m| (m.nom.to_lowercase(), (m.classe.clone(), m.jeton_classe.clone())))
            .chain(st.amis.iter().map(|a| (a.nom.to_lowercase(), (a.classe.clone(), String::new()))))
            .collect()
    };
    let classe_de = |nom: &str| classes.get(&nom.to_lowercase()).cloned().unwrap_or_default();
    let mut a_relire = false;
    let mut evenement_a_relire = None;
    for ev in std::mem::take(&mut calendrier.0) {
        let sortie = appliquer_calendrier(&mut engine.state.write().calendrier, ev, moi, &nom_de, &classe_de);
        if let (Some(chat), Some(t)) = (chat_log.as_mut(), sortie.message.as_deref()) {
            chat.push_system(t);
        }
        for g in &sortie.noms_a_demander {
            if let Some(conn) = world_conn.as_ref() {
                conn.send(WorldCommand::QueryPlayerName(*g));
            }
        }
        // TSK-816 : fetes de la table du client, dates du serveur ; noms des raids de `Map.dbc`.
        if let Some(modifiees) = sortie.fetes_modifiees.as_deref() {
            let mut st = engine.state.write();
            if let Some(c) = catalogue_fetes.as_ref() {
                st.calendrier.fetes = crate::fetes_calendrier::fetes_lua(&c.0, modifiees);
            }
            for r in st.calendrier.raids.iter_mut().filter(|r| r.nom.is_empty()) {
                r.nom = noms.as_ref().and_then(|n| n.carte(r.carte)).map_or_else(|| format!("Carte {}", r.carte), |(n, _)| n.to_string());
            }
        }
        a_relire |= sortie.relire;
        evenement_a_relire = sortie.relire_evenement.or(evenement_a_relire);
        for (nom, args) in sortie.tires {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            if let Err(e) = engine.fire_event(nom, &args) {
                warn!("[calendrier] {nom} en echec : {e}");
            }
        }
    }
    // TSK-816 : fete ou raid ouvert dans la grille, sans aller-retour au serveur.
    let special = engine.state.write().calendrier.special_a_annoncer.take();
    if let Some(genre) = special {
        if let Err(e) = engine.fire_event("CALENDAR_OPEN_EVENT", &[genre.as_str()]) {
            warn!("[calendrier] CALENDAR_OPEN_EVENT {genre} en echec : {e}");
        }
    }
    // Les noms arrivent apres la liste : on les complete des qu'ils sont connus.
    if completer_les_noms(&mut engine.state.write().calendrier, &nom_de, &classe_de) {
        for nom in ["CALENDAR_UPDATE_EVENT_LIST", "CALENDAR_UPDATE_INVITE_LIST"] {
            let _ = engine.fire_event(nom, &[]);
        }
    }
    let gestes = std::mem::take(&mut engine.state.write().intentions_calendrier);
    if !gestes.is_empty() {
        let _ = engine.fire_event("CALENDAR_ACTION_PENDING", &[]);
    }
    for geste in gestes {
        info!("[calendrier] demande : {geste:?}");
        match ordre_calendrier(geste) {
            Some(o) => {
                if let Some(conn) = world_conn.as_ref() {
                    conn.send(WorldCommand::OrdreCalendrier(o));
                }
            }
            None => a_relire = true,
        }
    }
    if a_relire {
        if let Some(conn) = world_conn.as_ref() {
            conn.send(WorldCommand::DemanderCalendrier(true));
            if let Some(id) = evenement_a_relire {
                conn.send(WorldCommand::OrdreCalendrier(quest3d_net::world::calendrier::OrdreCalendrier::Evenement(id)));
            }
        }
    }
    let vide = NomsDuClient::default();
    let noms = noms.as_deref().unwrap_or(&vide);
    // TSK-1346 : nom, icone et qualite des objets cites (recompenses, actualites d'objet) des que leur fiche arrive ;
    // la liste concernee est alors redessinee par son propre evenement.
    if let Some(cache) = noms_joueurs.as_ref() {
        let manquants: Vec<(u32, bool)> = {
            let s = engine.state.read();
            let g = &s.guilde;
            let recompenses = g.recompenses.iter().map(|r| (r.0, true));
            let actualites = g.actualites.iter().filter(|a| matches!(a.genre, 3 | 4 | 5 | 8)).filter_map(|a| u32::try_from(a.donnees[0]).ok()).map(|o| (o, false));
            recompenses.chain(actualites).filter(|(o, _)| !g.objets_cites.contains_key(o) && cache.items.contains_key(o)).collect()
        };
        if !manquants.is_empty() {
            let mut s = engine.state.write();
            for (o, _) in &manquants {
                let f = &cache.items[o];
                let icone = icones.as_ref().and_then(|i| i.get_item_icon_name(f.display_id)).map_or_else(|| "Interface\\Icons\\INV_Misc_QuestionMark".to_string(), |n| format!("Interface\\Icons\\{n}"));
                s.guilde.objets_cites.insert(*o, (f.name.clone(), icone, u32::from(f.quality)));
            }
            drop(s);
            if manquants.iter().any(|(_, r)| *r) {
                let _ = engine.fire_event("GUILD_REWARDS_LIST", &[]);
            }
            if manquants.iter().any(|(_, r)| !*r) {
                let _ = engine.fire_event("GUILD_NEWS_UPDATE", &[]);
            }
        }
    }
    for ev in std::mem::take(&mut evenements.0) {
        let nom_local = engine.state.read().player.name.clone();
        let sortie = appliquer(&mut engine.state.write().guilde, ev, noms, &nom_local, &nom_de);
        for o in sortie.ordres {
            envoyer(o);
        }
        if let Some(conn) = world_conn.as_ref() {
            let connus = noms_joueurs.as_ref().map(|n| &n.items);
            for entree in sortie.objets.iter().copied().filter(|e| *e != 0 && !connus.is_some_and(|c| c.contains_key(e))).collect::<std::collections::BTreeSet<_>>() {
                conn.send(WorldCommand::QueryItem { entry: entree, guid: 0 });
            }
        }
        if let (Some(chat), Some(texte)) = (chat_log.as_mut(), sortie.message.as_deref()) {
            chat.push_system(texte);
        }
        if sortie.relire {
            envoyer(OrdreGuilde::Roster);
        }
        for (nom, args) in sortie.evenements {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            if let Err(e) = engine.fire_event(nom, &args) {
                warn!("[guilde] {nom} en echec : {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_net::world::guilde::{MembreGuilde, RangGuilde};

    /// TSK-1113 : une demande de guilde ne doit pas bloquer le fil (verrou d'ecriture garde par l'en-tete du `for`).
    /// Le systeme tourne sur un fil a part : bloque, il ne rend jamais la main.
    #[test]
    fn tsk1113_fermer_la_charte_ne_bloque_pas_le_systeme() {
        use bevy::prelude::*;
        let engine = quest3d_lua::LuaEngine::new().expect("moteur Lua");
        engine.state.write().guilde.charte.ouverte = true;
        engine.state.write().intentions_guilde.push(IntentionGuilde::FermerCharte);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut app = App::new();
            app.add_plugins(MinimalPlugins);
            app.init_resource::<EvenementsGuilde>();
            app.init_resource::<EvenementsCalendrier>();
            app.init_resource::<EvenementsHautsFaits>();
            app.insert_resource(WorldStatusRes(WorldStatus::InWorld { player_guid: 1, map_id: 0 }));
            app.insert_resource(crate::gui_bridge::LuaRuntime(std::sync::Arc::new(std::sync::RwLock::new(engine))));
            app.add_systems(Update, guilde_system);
            app.update();
            let rt = app.world().resource::<crate::gui_bridge::LuaRuntime>();
            let ouverte = rt.0.read().unwrap().state.read().guilde.charte.ouverte;
            let _ = tx.send(ouverte);
        });
        let ouverte = rx.recv_timeout(quest3d_plateforme::time::Duration::from_secs(10)).expect("guilde_system bloque (verrou de l'etat Lua)");
        assert!(!ouverte, "charte fermee");
    }

    #[test]
    fn tsk1346_actualites_triees_et_datees() {
        use quest3d_net::world::guilde::ActualiteGuilde;
        let mut g = GuildeLua::default();
        // 2026, mois 10 (novembre), jour 24 (le 25), jeudi (4).
        let date = (26 << 24) | (10 << 20) | (24 << 14) | (4 << 11);
        let a = |id, drapeaux, date, nom: &str| ActualiteGuilde { id, date, genre: 3, drapeaux, donnees: [2589, 0], membre: 9, nom: nom.into() };
        let s = appliquer(&mut g, EvenementGuilde::Actualites(vec![a(1, 0, date - (1 << 14), "Ancien"), a(2, 0, date, ""), a(3, 1, date - (5 << 14), "Epingle")]), &NomsDuClient::default(), "moi", &|_| "Parguid".into());
        assert_eq!(s.evenements, vec![("GUILD_NEWS_UPDATE", vec![])]);
        let ordre: Vec<_> = g.actualites.iter().map(|a| (a.id, a.qui.as_str())).collect();
        assert_eq!(ordre, vec![(3, "Epingle"), (2, "Parguid"), (1, "Ancien")]);
        let n = &g.actualites[1];
        assert_eq!((n.annee, n.mois, n.jour, n.jour_semaine), (2026, 10, 24, 4));
        let s = appliquer(&mut g, EvenementGuilde::Defis(vec![(0, 0, 0, 0), (2, 7, 250, 125)]), &NomsDuClient::default(), "moi", &|_| String::new());
        assert_eq!((s.evenements[0].0, g.defis[1]), ("GUILD_CHALLENGE_UPDATED", (2, 7, 250, 125)));
    }

    fn roster() -> EvenementGuilde {
        EvenementGuilde::Roster {
            motd: "Salut".into(),
            info: "Infos".into(),
            rangs: vec![RangGuilde { droits: 0x1DF1FF, retrait_or: 0 }, RangGuilde { droits: 0x41, retrait_or: 0 }],
            membres: vec![
                MembreGuilde { guid: 5, statut: 1, nom: "Toile".into(), rang: 0, niveau: 80, classe: 6, zone: 1519, ..Default::default() },
                MembreGuilde { guid: 6, statut: 0, nom: "Moi".into(), rang: 1, niveau: 70, classe: 1, derniere_connexion: 3.0, ..Default::default() },
            ],
        }
    }

    #[test]
    fn le_roster_pose_les_membres_les_droits_et_le_rang_du_joueur() {
        let mut g = GuildeLua::default();
        let s = appliquer(&mut g, roster(), &NomsDuClient::default(), "moi", &|_| String::new());
        assert!(g.dans_guilde);
        assert_eq!((g.motd.as_str(), g.membres.len(), g.rang_local), ("Salut", 2, Some(1)));
        assert_eq!(g.rangs[1].droits, 0x41);
        assert!(g.membres[0].en_ligne && !g.membres[1].en_ligne);
        assert_eq!(g.membres[0].jeton_classe, "DEATHKNIGHT");
        assert!(s.evenements.iter().any(|e| e.0 == "GUILD_ROSTER_UPDATE"));
    }

    #[test]
    fn la_requete_apporte_le_nom_sans_perdre_les_droits_et_l_inverse() {
        let mut g = GuildeLua::default();
        appliquer(&mut g, EvenementGuilde::Requete { id: 42, nom: "Les Gardiens".into(), rangs: vec!["Maitre".into(), "Membre".into()] }, &NomsDuClient::default(), "moi", &|_| String::new());
        appliquer(&mut g, roster(), &NomsDuClient::default(), "moi", &|_| String::new());
        assert_eq!(g.nom, "Les Gardiens");
        assert_eq!((g.rangs[0].nom.as_str(), g.rangs[0].droits), ("Maitre", 0x1DF1FF));
    }

    #[test]
    fn un_evenement_relit_le_roster_et_le_depart_du_joueur_efface_la_guilde() {
        let mut g = GuildeLua::default();
        appliquer(&mut g, roster(), &NomsDuClient::default(), "moi", &|_| String::new());
        let s = appliquer(&mut g, EvenementGuilde::Evenement { genre: 12, params: vec!["Toile".into()], guid: Some(5) }, &NomsDuClient::default(), "moi", &|_| String::new());
        assert!(s.relire && s.message.is_some() && g.dans_guilde);
        let s = appliquer(&mut g, EvenementGuilde::Evenement { genre: 2, params: vec!["Nouveau".into()], guid: None }, &NomsDuClient::default(), "moi", &|_| String::new());
        assert_eq!(g.motd, "Nouveau");
        assert!(!s.relire && s.evenements.iter().any(|e| e.0 == "GUILD_MOTD"));
        assert!(s.message.is_none(), "TSK-1344 : le message du jour est affiche par le FrameXML, pas en double");
        let s = appliquer(&mut g, EvenementGuilde::Evenement { genre: 12, params: vec!["Moi".into()], guid: None }, &NomsDuClient::default(), "moi", &|_| String::new());
        assert!(s.message.is_none(), "TSK-1344 : sa propre connexion ne s'annonce pas");
        appliquer(&mut g, EvenementGuilde::Evenement { genre: 5, params: vec!["Moi".into(), "Toile".into()], guid: None }, &NomsDuClient::default(), "moi", &|_| String::new());
        assert_eq!(g, GuildeLua::default(), "expulse : plus de guilde");
    }

    #[test]
    fn pas_de_guilde_invitation_et_refus_du_serveur() {
        let mut g = GuildeLua::default();
        appliquer(&mut g, roster(), &NomsDuClient::default(), "moi", &|_| String::new());
        let s = appliquer(&mut g, EvenementGuilde::Resultat { commande: 5, nom: String::new(), resultat: 9 }, &NomsDuClient::default(), "moi", &|_| String::new());
        assert!(!g.dans_guilde && g.membres.is_empty());
        assert!(s.message.is_none(), "TSK-1157 : roster hors guilde, rien a l'ecran a l'entree en jeu");
        let s = appliquer(&mut g, EvenementGuilde::Invitation { inviteur: "Toile".into(), guilde: "Les Gardiens".into() }, &NomsDuClient::default(), "moi", &|_| String::new());
        assert_eq!(g.invitation, Some(("Toile".into(), "Les Gardiens".into())));
        assert_eq!(s.evenements[0], ("GUILD_INVITE_REQUEST", vec!["Toile".into(), "Les Gardiens".into()]));
        let s = appliquer(&mut g, EvenementGuilde::Resultat { commande: 1, nom: "Lutop".into(), resultat: 11 }, &NomsDuClient::default(), "moi", &|_| String::new());
        assert_eq!(s.message.as_deref(), Some("Joueur Lutop introuvable."));
        assert!(appliquer(&mut g, EvenementGuilde::Resultat { commande: 6, nom: String::new(), resultat: 20 }, &NomsDuClient::default(), "moi", &|_| String::new()).relire);
        // TSK-984 lot S : droits et journaux, noms resolus par l'hote.
        let nom = |g: u64| match g { 1 => "Toile".to_string(), 2 => "Moi".to_string(), _ => String::new() };
        let s = appliquer(&mut g, EvenementGuilde::Permissions { rang: 1, droits: 0x41, retrait_or: 50, onglets_achetes: 1, onglets: vec![(3, 10)] }, &NomsDuClient::default(), "moi", &nom);
        assert_eq!(s.evenements[0].0, "GUILDBANK_UPDATE_TABS");
        assert_eq!(g.permissions.as_ref().map(|p| (p.rang, p.retrait_or)), Some((1, 50)));
        let lignes = vec![quest3d_net::world::guilde::LigneDEvenement { genre: 3, joueur1: 1, joueur2: 2, rang: 1, depuis_s: 30 }, quest3d_net::world::guilde::LigneDEvenement { genre: 2, joueur1: 2, ..Default::default() }];
        let s = appliquer(&mut g, EvenementGuilde::JournalDEvenements(lignes), &NomsDuClient::default(), "moi", &nom);
        assert_eq!(s.evenements[0].0, "GUILD_EVENT_LOG_UPDATE");
        assert_eq!((g.journal_d_evenements[0].genre.as_str(), g.journal_d_evenements[0].joueur1.as_str(), g.journal_d_evenements[0].joueur2.as_str()), ("promote", "Toile", "Moi"));
        assert_eq!((g.journal_d_evenements[1].genre.as_str(), g.journal_d_evenements[1].joueur2.as_str()), ("join", ""));
        // TSK-996 : charte renommee ou refusee, embleme, tabard, texte de coffre.
        g.charte.guid = 9;
        let s = appliquer(&mut g, EvenementGuilde::CharteRenommee { charte: 9, nom: "Les Gardiens".into() }, &NomsDuClient::default(), "moi", &nom);
        assert_eq!((g.charte.titre.as_str(), s.evenements[0].0), ("Les Gardiens", "PETITION_SHOW"));
        let s = appliquer(&mut g, EvenementGuilde::CharteRefusee(1), &NomsDuClient::default(), "moi", &nom);
        assert_eq!(s.message.as_deref(), Some("Toile a refuse de signer la charte."));
        let s = appliquer(&mut g, EvenementGuilde::ResultatDEmbleme(2), &NomsDuClient::default(), "moi", &nom);
        assert_eq!(s.message.as_deref(), Some("Seul le chef de guilde peut changer le tabard."));
        assert_eq!(appliquer(&mut g, EvenementGuilde::TabardActif(5), &NomsDuClient::default(), "moi", &nom).evenements[0].0, "OPEN_TABARD_FRAME");
        let s = appliquer(&mut g, EvenementGuilde::TexteDeBanque { onglet: 1, texte: "Potions".into() }, &NomsDuClient::default(), "moi", &nom);
        assert_eq!((g.textes_de_banque.get(&1).map(String::as_str), s.evenements[0].clone()), (Some("Potions"), ("GUILDBANK_UPDATE_TEXT", vec!["2".to_string()])));
        let c = CharteLua { ouverte: true, guid: 9, ..Default::default() };
        assert_eq!(ordre_de(IntentionGuilde::RenommerCharte("Rex".into()), &c, &|_| None), Some(OrdreGuilde::RenommerCharte { charte: 9, nom: "Rex".into() }));
        assert_eq!(ordre_de(IntentionGuilde::DemanderTexteDeBanque(1), &c, &|_| None), Some(OrdreGuilde::DemanderTexteDeBanque(1)));
        let lignes = vec![quest3d_net::world::guilde::LigneDeBanque { genre: 4, joueur: 1, valeur: 999, ..Default::default() }];
        let s = appliquer(&mut g, EvenementGuilde::JournalDeBanque { onglet: 6, lignes }, &NomsDuClient::default(), "moi", &nom);
        assert_eq!(s.evenements[0].0, "GUILDBANKLOG_UPDATE");
        assert_eq!((g.journaux_de_banque[0].0, g.journaux_de_banque[0].1[0].genre.as_str(), g.journaux_de_banque[0].1[0].argent), (6, "deposit", 999));
    }

    #[test]
    fn la_charte_s_ouvre_se_renseigne_se_signe_et_se_ferme_a_la_remise() {
        let noms = NomsDuClient::default();
        let nom_de = |g: u64| match g {
            5 => "Toile".to_string(),
            6 => "Lutop".to_string(),
            _ => String::new(),
        };
        let mut g = GuildeLua::default();
        let s = appliquer(&mut g, EvenementGuilde::ListeChartes { pnj: 9, prix: 1000, signatures: 9, entrees: 1 }, &noms, "moi", &nom_de);
        assert_eq!(g.charte.vendeur, Some((9, 1000)));
        assert_eq!(s.evenements[0].0, "GUILD_REGISTRAR_SHOW", "une charte : maitre de guilde");
        let s = appliquer(&mut g, EvenementGuilde::ListeChartes { pnj: 9, prix: 1000, signatures: 2, entrees: 3 }, &noms, "moi", &nom_de);
        assert_eq!(s.evenements[0].0, "PETITION_VENDOR_SHOW", "trois chartes : maitre d'arene");
        let s = appliquer(&mut g, EvenementGuilde::SignaturesCharte { charte: 100, proprietaire: 5, id: 42, signataires: vec![6] }, &noms, "moi", &nom_de);
        assert!(g.charte.ouverte && g.charte.proprietaire == "Toile" && g.charte.signataires == vec!["Lutop"]);
        assert_eq!(s.ordres, vec![OrdreGuilde::RequeteCharte { id: 42, charte: 100 }]);
        appliquer(&mut g, EvenementGuilde::InfosCharte { id: 42, proprietaire: 5, nom: "Les Gardiens".into(), requises: 9, maximum: 9 }, &noms, "moi", &nom_de);
        assert_eq!((g.charte.titre.as_str(), g.charte.requises), ("Les Gardiens", 9));
        // Une autre charte (autre identifiant) ne ecrase pas celle qui est ouverte.
        appliquer(&mut g, EvenementGuilde::InfosCharte { id: 1, proprietaire: 5, nom: "Autre".into(), requises: 1, maximum: 1 }, &noms, "moi", &nom_de);
        assert_eq!(g.charte.titre, "Les Gardiens");
        let s = appliquer(&mut g, EvenementGuilde::ResultatSignature { charte: 100, joueur: 5, resultat: 3 }, &noms, "moi", &nom_de);
        assert_eq!(s.message.as_deref(), Some("Vous ne pouvez pas signer votre propre charte."));
        assert_eq!(g.charte.signataires.len(), 1, "un refus n'ajoute pas de signature");
        let s = appliquer(&mut g, EvenementGuilde::ResultatRemise(4), &noms, "moi", &nom_de);
        assert!(s.message.is_some() && g.charte.ouverte, "signatures manquantes : la charte reste");
        let s = appliquer(&mut g, EvenementGuilde::ResultatRemise(0), &noms, "moi", &nom_de);
        assert_eq!(g.charte, CharteLua::default());
        assert_eq!(s.evenements[0].0, "PETITION_CLOSED");
    }

    #[test]
    fn les_gestes_du_coffre_deviennent_des_transferts_et_pas_des_ordres_de_guilde() {
        use quest3d_net::world::bank::TransfertCoffre as T;
        let i = IntentionGuilde::CoffreVersSac { onglet: 1, emplacement: 4, nombre: 0 };
        assert_eq!(transfert_de(&i), Some(T::VersLeSacAuto { onglet: 1, emplacement: 4, nombre: 0 }));
        assert_eq!(ordre_de(i, &CharteLua::default(), &|_| None), None);
        assert_eq!(transfert_de(&IntentionGuilde::Roster), None);
        // Sans guilde (ou avant de le savoir), rien a l'entree en jeu : plus de message d'erreur a chaque connexion.
        assert!(!roster_a_l_entree(None) && !roster_a_l_entree(Some(0)) && roster_a_l_entree(Some(7)));
    }

    #[test]
    fn les_intentions_donnent_les_ordres_du_protocole() {
        let c = CharteLua { ouverte: true, guid: 100, vendeur: Some((9, 1000)), ..Default::default() };
        let guid = |n: &str| (n == "Lutop").then_some(6u64);
        assert_eq!(ordre_de(IntentionGuilde::Promouvoir("Lutop".into()), &c, &guid), Some(OrdreGuilde::Promouvoir("Lutop".into())));
        assert_eq!(ordre_de(IntentionGuilde::AcheterCharte("G".into()), &c, &guid), Some(OrdreGuilde::AcheterCharte { pnj: 9, nom: "G".into() }));
        assert_eq!(ordre_de(IntentionGuilde::ProposerCharte("Lutop".into()), &c, &guid), Some(OrdreGuilde::ProposerCharte { charte: 100, cible: 6 }));
        assert_eq!(ordre_de(IntentionGuilde::ProposerCharte("Inconnu".into()), &c, &guid), None, "joueur inconnu : rien d'envoye");
        assert_eq!(ordre_de(IntentionGuilde::SignerCharte, &CharteLua::default(), &guid), None, "charte fermee");
        assert_eq!(ordre_de(IntentionGuilde::AcheterCharte("G".into()), &CharteLua::default(), &guid), None, "pas de vendeur");
    }

    fn heure_c(a: u32, m: u32, j: u32) -> quest3d_net::world::calendrier::HeureCompacte {
        quest3d_net::world::calendrier::HeureCompacte { annee: a, mois: m, jour: j, heure: 20, minute: 0 }
    }

    fn noms_cal(g: u64) -> String {
        match g {
            1 => "Moi".to_string(),
            5 => "Toile".to_string(),
            6 => "Lutop".to_string(),
            _ => String::new(),
        }
    }

    fn classe_cal(nom: &str) -> (String, String) {
        if nom == "Toile" { ("Chevalier de la mort".into(), "DEATHKNIGHT".into()) } else { Default::default() }
    }

    fn liste() -> quest3d_net::world::calendrier::EvenementCalendrierReseau {
        use quest3d_net::world::calendrier::{EvenementCalendrier, EvenementCalendrierReseau as E, InvitationCalendrier};
        E::Calendrier {
            invitations: vec![InvitationCalendrier { evenement: 1, invitation: 9, statut: 0, rang: 0, de_guilde: true, createur: 5 }],
            evenements: vec![
                EvenementCalendrier { id: 1, titre: "Raid".into(), genre: 0, heure: heure_c(2026, 10, 12), drapeaux: 0x400, donjon: 533, createur: 5 },
                EvenementCalendrier { id: 2, titre: "Le mien".into(), genre: 4, heure: heure_c(2026, 10, 13), drapeaux: 0, donjon: 0, createur: 1 },
            ],
            maintenant: heure_c(2026, 10, 9),
            verrous: vec![],
        }
    }

    /// TSK-816 : verrous du calendrier a leur echeance (base : l'heure du serveur), remises de raid de la
    /// suite du paquet, fetes modifiees rendues a l'hote.
    #[test]
    fn tsk816_verrous_et_remises_de_raid_datees_depuis_l_heure_du_serveur() {
        use quest3d_net::world::calendrier::{EvenementCalendrierReseau as E, FeteCalendrier, RemiseCalendrier, VerrouCalendrier};
        let mut c = quest3d_lua::state::CalendrierLua::default();
        let mut l = liste();
        if let E::Calendrier { verrous, maintenant, .. } = &mut l {
            maintenant.heure = 22;
            verrous.push(VerrouCalendrier { carte: 533, difficulte: 1, reste: 3 * 3600, instance: 42 });
        }
        appliquer_calendrier(&mut c, l, 1, &noms_cal, &classe_cal);
        assert_eq!(c.raids.len(), 1);
        let r = &c.raids[0];
        assert_eq!((r.carte, r.instance, r.reinitialisation, r.annee, r.mois, r.jour, r.heure), (533, 42, false, 2026, 10, 10, 1));
        let s = appliquer_calendrier(
            &mut c,
            E::Complements { remises: vec![RemiseCalendrier { carte: 615, dans: 86_400, decalage: 0 }], fetes: vec![FeteCalendrier { id: 372, ..Default::default() }] },
            1,
            &noms_cal,
            &classe_cal,
        );
        assert_eq!(c.raids.len(), 2);
        assert!(c.raids[1].reinitialisation && c.raids[1].jour == 10 && c.raids[1].heure == 22);
        assert_eq!(s.fetes_modifiees.as_ref().map(|f| f[0].id), Some(372));
        assert!(s.tires.iter().any(|t| t.0 == "CALENDAR_UPDATE_EVENT_LIST"));
    }

    #[test]
    fn le_calendrier_pose_les_evenements_la_date_du_serveur_et_les_erreurs() {
        use quest3d_net::world::calendrier::EvenementCalendrierReseau as E;
        let mut c = quest3d_lua::state::CalendrierLua::default();
        let s = appliquer_calendrier(&mut c, liste(), 1, &noms_cal, &classe_cal);
        assert!(s.tires.iter().any(|t| t.0 == "CALENDAR_UPDATE_EVENT_LIST") && s.message.is_none());
        assert_eq!((c.aujourdhui, c.en_attente, c.evenements.len()), (Some((2026, 10, 9)), 1, 2));
        let e = &c.evenements[0];
        assert_eq!((e.statut, e.de_guilde, e.invite_par.as_str(), e.invitation, e.calendrier), (Some(0), true, "Toile", 9, 1));
        assert_eq!(c.evenements[1].statut, None, "mon propre evenement n'a pas d'invitation");
        assert_eq!((c.evenements[1].rang, c.evenements[1].invitation), (2, 0));
        let s = appliquer_calendrier(&mut c, E::EnAttente(4), 1, &noms_cal, &classe_cal);
        assert_eq!((c.en_attente, s.tires[0].0), (4, "CALENDAR_UPDATE_PENDING_INVITES"));
        c.action_en_cours = true;
        let s = appliquer_calendrier(&mut c, E::Resultat { erreur: 20, parametre: String::new() }, 1, &noms_cal, &classe_cal);
        assert_eq!(s.message.as_deref(), Some("Cet evenement est deja passe."));
        assert!(s.tires.iter().any(|t| t.0 == "CALENDAR_UPDATE_ERROR" && t.1 == vec!["Cet evenement est deja passe.".to_string()]));
        assert!(!c.action_en_cours && s.tires.iter().any(|t| t.0 == "CALENDAR_ACTION_PENDING"), "la reponse met fin a l'attente");
        assert_eq!(c.evenements.len(), 2, "un refus ne change pas la liste");
    }

    #[test]
    fn un_evenement_ouvert_recoit_son_detail_ses_invites_et_leurs_changements() {
        use quest3d_net::world::calendrier::{DetailEvenement, EvenementCalendrierReseau as E, InviteDetail};
        let mut c = quest3d_lua::state::CalendrierLua::default();
        appliquer_calendrier(&mut c, liste(), 1, &noms_cal, &classe_cal);
        // Le detail d'un evenement que personne n'a ouvert est ignore.
        let invite = |guid, statut, rang, id| InviteDetail { guid, niveau: 80, statut, rang, de_guilde: false, invitation: id, heure_reponse: heure_c(2000, 1, 1), texte: String::new() };
        let detail = |envoi| DetailEvenement {
            envoi, createur: 5, id: 1, titre: "Raid".into(), description: "Naxx".into(), genre: 0, repetition: 0, max_invites: 100,
            donjon: 533, drapeaux: 0x400, heure: heure_c(2026, 10, 12), guilde: 42,
            invites: vec![invite(5, 3, 2, 1), invite(1, 0, 0, 9), invite(77, 0, 0, 10)],
        };
        let s = appliquer_calendrier(&mut c, E::Detail(Box::new(detail(0))), 1, &noms_cal, &classe_cal);
        assert!(c.ouvert.is_none() && s.tires.is_empty());
        c.ouvert = Some(quest3d_lua::state::EvenementOuvertLua { id: 1, tri: ("name".into(), false), position: Some((0, 12, 1)), ..Default::default() });
        let s = appliquer_calendrier(&mut c, E::Detail(Box::new(detail(0))), 1, &noms_cal, &classe_cal);
        let o = c.ouvert.clone().unwrap();
        assert_eq!((o.titre.as_str(), o.createur.as_str(), o.ma_invitation, o.guilde, o.calendrier), ("Raid", "Toile", 9, 42, 1));
        assert_eq!(o.position, Some((0, 12, 1)), "la position dans la grille est conservee");
        assert_eq!(o.invitations.len(), 3);
        // Tri par nom : « Lutop » inconnu (nom vide) d'abord, puis Moi, Toile.
        assert_eq!(o.invitations.iter().map(|i| i.nom.as_str()).collect::<Vec<_>>(), vec!["", "Moi", "Toile"]);
        assert_eq!(o.invitations[2].jeton_classe, "DEATHKNIGHT");
        assert!(o.invitations[0].reponse.is_none(), "1er janvier 2000 = pas encore repondu");
        assert_eq!(s.noms_a_demander, vec![77]);
        assert!(s.tires.iter().any(|t| t.0 == "CALENDAR_OPEN_EVENT"));
        // Le nom arrive plus tard.
        let tard = |g: u64| if g == 77 { "Abel".to_string() } else { noms_cal(g) };
        assert!(completer_les_noms(&mut c, &tard, &classe_cal));
        assert!(c.ouvert.as_ref().unwrap().invitations.iter().any(|i| i.nom == "Abel"));
        // Un invite change de statut ; mon propre statut met a jour la liste et le compteur.
        let s = appliquer_calendrier(&mut c, E::StatutInvite { invite: 1, evenement: 1, statut: 1, rang: 0, heure_reponse: heure_c(2026, 10, 9) }, 1, &tard, &classe_cal);
        assert_eq!(c.evenements[0].statut, Some(1));
        assert_eq!(c.en_attente, 0);
        assert!(c.ouvert.as_ref().unwrap().invitations.iter().any(|i| i.guid == 1 && i.statut == 1 && i.reponse.is_some()));
        assert!(s.tires.iter().any(|t| t.0 == "CALENDAR_UPDATE_INVITE_LIST"));
        // Une nouvelle invitation s'ajoute ; une alerte impose une relecture ; la suppression ferme tout.
        appliquer_calendrier(&mut c, E::Invitation { invite: 6, evenement: 1, invitation: 11, niveau: 70, statut: 0, heure_reponse: None, par_autrui: true }, 1, &tard, &classe_cal);
        assert_eq!(c.ouvert.as_ref().unwrap().invitations.len(), 4);
        let s = appliquer_calendrier(&mut c, E::Relecture(Some(1)), 1, &tard, &classe_cal);
        assert!(s.relire && s.relire_evenement == Some(1));
        let s = appliquer_calendrier(&mut c, E::Relecture(Some(99)), 1, &tard, &classe_cal);
        assert!(s.relire && s.relire_evenement.is_none(), "un autre evenement n'est pas relu");
        let s = appliquer_calendrier(&mut c, E::EvenementRetire(1), 1, &tard, &classe_cal);
        assert!(c.ouvert.is_none() && c.evenements.len() == 1);
        assert!(s.tires.iter().any(|t| t.0 == "CALENDAR_CLOSE_EVENT"));
    }

    #[test]
    fn creer_un_evenement_recoit_les_pre_invites_et_se_ferme_a_l_ajout() {
        use quest3d_net::world::calendrier::{DetailEvenement, EvenementCalendrierReseau as E};
        let mut c = quest3d_lua::state::CalendrierLua {
            ouvert: Some(quest3d_lua::state::EvenementOuvertLua { brouillon: true, ..Default::default() }),
            ..Default::default()
        };
        // Le serveur repond a une pre-invitation par un invite d'evenement 0.
        let s = appliquer_calendrier(&mut c, E::Invitation { invite: 6, evenement: 0, invitation: 0, niveau: 70, statut: 0, heure_reponse: None, par_autrui: true }, 1, &noms_cal, &classe_cal);
        assert_eq!(c.ouvert.as_ref().unwrap().invitations[0].nom, "Lutop");
        assert!(s.tires.iter().any(|t| t.0 == "CALENDAR_UPDATE_INVITE_LIST"));
        let ajout = DetailEvenement {
            envoi: 1, createur: 1, id: 8, titre: "Soiree".into(), description: String::new(), genre: 4, repetition: 0, max_invites: 100,
            donjon: 0, drapeaux: 0, heure: heure_c(2026, 12, 24), guilde: 0, invites: vec![],
        };
        let s = appliquer_calendrier(&mut c, E::Detail(Box::new(ajout)), 1, &noms_cal, &classe_cal);
        assert!(c.ouvert.is_none() && s.relire, "l'ajout ferme le brouillon et relit la liste");
        // Sans brouillon, une pre-invitation orpheline demande une relecture et ne cree rien.
        let s = appliquer_calendrier(&mut c, E::Invitation { invite: 6, evenement: 0, invitation: 0, niveau: 70, statut: 0, heure_reponse: None, par_autrui: true }, 1, &noms_cal, &classe_cal);
        assert!(c.ouvert.is_none() && s.relire);
    }

    #[test]
    fn les_gestes_d_edition_deviennent_les_ordres_du_protocole() {
        use quest3d_lua::state::{ContenuCalendrierLua, IntentionCalendrier as I};
        use quest3d_net::world::calendrier::OrdreCalendrier as O;
        assert_eq!(ordre_calendrier(I::Relire), None);
        assert_eq!(ordre_calendrier(I::Evenement(7)), Some(O::Evenement(7)));
        let contenu = ContenuCalendrierLua { titre: "T".into(), genre: 3, annee: 2026, mois: 12, jour: 24, heure: 21, minute: 30, invites: vec![(6, 0, 0)], ..Default::default() };
        let Some(O::Ajouter(e)) = ordre_calendrier(I::Ecrire { existant: None, contenu: contenu.clone() }) else { panic!() };
        assert_eq!((e.titre.as_str(), e.genre, e.heure.jour, e.heure.heure, e.invites.clone()), ("T", 3, 24, 21, vec![(6, 0, 0)]));
        assert!(matches!(ordre_calendrier(I::Ecrire { existant: Some((7, 9)), contenu }), Some(O::MettreAJour { evenement: 7, invitation: 9, .. })));
        assert_eq!(ordre_calendrier(I::Repondre { evenement: 7, invitation: 9, statut: 8 }), Some(O::Repondre { evenement: 7, invitation: 9, statut: 8 }));
        assert_eq!(ordre_calendrier(I::Inscrire { evenement: 7, provisoire: false }), Some(O::Inscrire { evenement: 7, provisoire: false }));
        assert!(matches!(
            ordre_calendrier(I::RetirerInvite { invite: 6, invitation: 3, ma_invitation: 2, evenement: 7 }),
            Some(O::RetirerInvite { invite: 6, mon_invitation: 2, evenement: 7, .. })
        ));
        let Some(O::Copier { heure, .. }) = ordre_calendrier(I::Copier { evenement: 7, invitation: 0, annee: 2027, mois: 1, jour: 20, heure: 20, minute: 30 }) else { panic!() };
        assert_eq!((heure.annee, heure.mois, heure.jour, heure.minute), (2027, 1, 20, 30));
    }

    #[test]
    fn les_hauts_faits_du_serveur_se_posent_sans_confondre_un_voisin() {
        use quest3d_net::world::calendrier::HeureCompacte;
        use quest3d_net::world::hauts_faits::{EvenementHautFait as E, HautFaitAcquis, Progression};
        let d = HeureCompacte { annee: 2026, mois: 10, jour: 9, heure: 0, minute: 0 };
        let mut h = quest3d_lua::state::HautsFaitsLua {
            catalogue: vec![quest3d_lua::state::HautFaitCatalogue { id: 6, nom: "Niveau 10".into(), points: 10, ..Default::default() }],
            ..Default::default()
        };
        let (tires, _) = appliquer_hauts_faits(&mut h, E::Tout { acquis: vec![HautFaitAcquis { id: 7, date: d }], progression: vec![Progression { critere: 1, compteur: 5, date: d }] }, 5);
        assert!(h.recu && h.acquis == vec![(7, 2026, 10, 9)] && h.criteres == vec![(1, 5)] && tires.contains(&"RECEIVED_ACHIEVEMENT_LIST"));
        let (tires, msg) = appliquer_hauts_faits(&mut h, E::Gagne { guid: 99, id: 6, date: d }, 5);
        assert!(tires.is_empty() && msg.is_none() && h.acquis.len() == 1, "un voisin n'entre pas dans mes hauts faits");
        let (tires, msg) = appliquer_hauts_faits(&mut h, E::Gagne { guid: 5, id: 6, date: d }, 5);
        assert_eq!(tires, vec!["ACHIEVEMENT_EARNED"]);
        assert_eq!(arguments_d_evenement("ACHIEVEMENT_EARNED", None, Some(6)), vec!["6"], "TSK-1071 : l'alerte recoit l'id");
        assert_eq!(msg.as_deref(), Some("Haut fait obtenu : Niveau 10."));
        appliquer_hauts_faits(&mut h, E::Gagne { guid: 5, id: 6, date: d }, 5);
        assert_eq!(h.acquis.len(), 2, "un gain repete n'ajoute pas de doublon");
        appliquer_hauts_faits(&mut h, E::Critere(Progression { critere: 1, compteur: 9, date: d }), 5);
        assert_eq!(h.criteres, vec![(1, 9)]);
        appliquer_hauts_faits(&mut h, E::HautFaitSupprime(7), 5);
        assert_eq!(h.acquis.iter().map(|a| a.0).collect::<Vec<_>>(), vec![6]);
    }

    /// Le catalogue vient du client reel (si installe) : nom, points, chaines, categories et criteres mesures.
    #[test]
    fn le_catalogue_se_lit_dans_le_client() {
        let data = quest3d_mpq::chemin_du_client_de_test();
        if !std::path::Path::new(data).existe() {
            return;
        }
        let enus = format!("{data}/enUS");
        let mpq = quest3d_mpq::MpqSet::open(data, &[enus.as_str()]).expect("mpq");
        let c = CatalogueHautsFaits::load(&mpq);
        let h6 = c.hauts_faits.iter().find(|h| h.id == 6).expect("haut fait 6");
        assert_eq!((h6.nom.as_str(), h6.points, h6.description.as_str(), h6.precedent), ("Level 10", 10, "Reach level 10.", 0));
        assert!(h6.icone.starts_with("Interface\\Icons\\"), "icone : {:?}", h6.icone);
        let h7 = c.hauts_faits.iter().find(|h| h.id == 7).expect("haut fait 7");
        assert_eq!(h7.precedent, 6, "le niveau 20 suit le niveau 10");
        assert!(c.hauts_faits.len() > 1500 && c.categories.len() >= 80 && c.criteres.len() > 7000);
        let general = c.categories.iter().find(|k| k.id == 92).expect("categorie 92");
        assert_eq!((general.nom.as_str(), general.parent), ("General", -1));
        assert!(c.categories.iter().any(|k| k.id == 1), "racine des statistiques");
        assert!(c.criteres.iter().any(|k| k.haut_fait == 6 && k.requis == 10), "le critere du niveau 10 demande 10");
    }
}
