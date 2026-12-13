//! TSK-654 -- ce que liste la recherche de donjons.
//!
//! Le catalogue vient de `LFGDungeons.dbc`, comme dans le client (et WoWee,
//! `GameHandler::loadLfgDungeonDbc`) ; ce que le serveur ouvre ou ferme a ce
//! personnage vient de `SMSG_LFG_PLAYER_INFO`. Rien n'est invente : avant la
//! reponse du serveur, aucun donjon aleatoire et aucun verrou.
//!
//! Le fichier servi aujourd'hui est la table 3.0 de `patch-enUS.MPQ` (24
//! champs, sans groupe ni donjon aleatoire) et non celle de
//! `patch-enUS-3.MPQ` (49 champs) : ordre des archives, TSK-678. Les deux
//! dispositions sont lues.

use bevy::prelude::*;
use quest3d_lua::state::{LfgBootProposal, LfgDungeonData, LfgProposal, LfgProposalMember, LfgQueueStats, LfgRewardItem, LfgRoleCheck, LfgState};
use quest3d_formats::dbc::DbcTable;
use quest3d_mpq::MpqSet;
use quest3d_net::world::lfg::{EvenementLfg, LfgInfosJoueur};

/// Colonnes d'une ligne, selon la disposition du fichier servi.
struct Disposition {
    niveau_min: usize,
    niveau_max: usize,
    /// Niveaux conseilles et difficulte : absents de la table 3.0.
    niveaux_conseilles: Option<(usize, usize, usize)>,
    difficulte: Option<usize>,
    type_: usize,
    texture: usize,
    extension: usize,
    /// Ordre et groupe : absents de la table 3.0, ou le groupe se deduit de
    /// l'extension et du type.
    ordre_et_groupe: Option<(usize, usize)>,
    description: Option<usize>,
}

/// 3.3.5a (49 champs, `patch-enUS-3.MPQ`) : relevee par WoWee
/// (`GameHandler::loadLfgDungeonDbc`).
const DISPOSITION_335: Disposition = Disposition {
    niveau_min: 18,
    niveau_max: 19,
    niveaux_conseilles: Some((20, 21, 22)),
    difficulte: Some(24),
    type_: 26,
    texture: 28,
    extension: 29,
    ordre_et_groupe: Some((30, 31)),
    description: Some(32),
};

/// 3.0 (24 champs, `patch-enUS.MPQ`) : celle que le jeu lit aujourd'hui
/// (TSK-678). Mesuree : Wailing Caverns 16-24, type 1, faction -1, texture
/// `WailingCaverns`, extension 0.
const DISPOSITION_30: Disposition = Disposition {
    niveau_min: 18,
    niveau_max: 19,
    niveaux_conseilles: None,
    difficulte: None,
    type_: 20,
    texture: 22,
    extension: 23,
    ordre_et_groupe: None,
    description: None,
};

/// Groupe d'une ligne de la table 3.0 : la numerotation des groupes de la
/// 3.3.5a (donjons Classic 1, BC 2, BC heroiques 3, WotLK 4, WotLK heroiques 5).
fn groupe_deduit(extension: u32, type_: u32) -> u32 {
    match (extension, type_) {
        (0, TYPE_DONJON) => 1,
        (1, TYPE_DONJON) => 2,
        (1, TYPE_HEROIQUE) => 3,
        (2, TYPE_DONJON) => 4,
        (2, TYPE_HEROIQUE) => 5,
        _ => 0,
    }
}

const TYPE_DONJON: u32 = 1;
/// TSK-984 suite : raid, liste du navigateur de raids (`LFRFrame`).
const TYPE_RAID: u32 = 2;
const TYPE_HEROIQUE: u32 = 5;
const TYPE_ALEATOIRE: u32 = 6;
/// Les quatre boss saisonniers ; la table n'a pas d'autre marque de fete.
const GROUPE_FETES: u32 = 11;

/// La table ne nomme pas ses categories ; le client porte ces noms.
fn nom_du_groupe(groupe: u32) -> &'static str {
    match groupe {
        1 => "Classic Dungeons",
        2 => "Burning Crusade Dungeons",
        3 => "Burning Crusade Heroic Dungeons",
        4 => "Wrath of the Lich King Dungeons",
        5 => "Wrath of the Lich King Heroic Dungeons",
        11 => "Holiday Dungeons",
        _ => "Dungeons",
    }
}

/// Le FrameXML numerote un en-tete par l'oppose de son groupe (`LFGIsIDHeader`
/// est `id < 0`), et lit ce meme numero comme groupe de chaque donjon.
fn en_tete(groupe: u32) -> i32 {
    -(groupe as i32)
}

#[derive(Resource, Default)]
pub struct CatalogueDesDonjons {
    /// En-tete puis ses donjons, dans l'ordre de la liste.
    pub liste: Vec<LfgDungeonData>,
    pub aleatoires: Vec<LfgDungeonData>,
    /// TSK-984 suite : en-tete puis ses raids, pour le navigateur de raids (`GetLFRChoiceOrder`).
    pub raids: Vec<LfgDungeonData>,
}

impl CatalogueDesDonjons {
    pub fn load(mpq: &MpqSet) -> Self {
        let Some(table) = mpq.read("DBFilesClient\\LFGDungeons.dbc").and_then(|o| DbcTable::parse(&o).ok()) else {
            warn!("[lfd] LFGDungeons.dbc illisible : recherche de donjons vide");
            return Self::default();
        };
        let dispo = match table.field_count {
            49 => &DISPOSITION_335,
            24 => &DISPOSITION_30,
            n => {
                warn!("[lfd] LFGDungeons.dbc a {n} colonnes, disposition inconnue");
                return Self::default();
            }
        };
        let mut lignes: Vec<(u32, u32, LfgDungeonData)> = Vec::new();
        for i in 0..table.record_count {
            let Some(r) = table.get_row_by_index(i) else { continue };
            let nom = r.get_string(1);
            if r.get_u32(0) == 0 || nom.is_empty() {
                continue;
            }
            let type_ = r.get_u32(dispo.type_);
            let extension = r.get_u32(dispo.extension);
            let (ordre, groupe) = match dispo.ordre_et_groupe {
                Some((o, g)) => (r.get_u32(o), r.get_u32(g)),
                None => (0, groupe_deduit(extension, type_)),
            };
            let (conseille, conseille_min, conseille_max) =
                dispo.niveaux_conseilles.map_or((0, 0, 0), |(a, b, c)| (r.get_u32(a), r.get_u32(b), r.get_u32(c)));
            let d = LfgDungeonData {
                id: r.get_u32(0) as i32,
                name: nom.to_string(),
                type_id: type_,
                min_level: r.get_u32(dispo.niveau_min),
                max_level: r.get_u32(dispo.niveau_max),
                rec_level: conseille,
                min_rec_level: conseille_min,
                max_rec_level: conseille_max,
                expansion_level: extension,
                group_id: if groupe == 0 { 0 } else { en_tete(groupe) },
                texture: r.get_string(dispo.texture).to_string(),
                difficulty: dispo.difficulte.map_or(0, |c| r.get_u32(c)),
                max_players: 5,
                description: dispo.description.map_or(String::new(), |c| r.get_string(c).to_string()),
                is_holiday: groupe == GROUPE_FETES,
                ..Default::default()
            };
            lignes.push((groupe, ordre, d));
        }
        // Temoin de disposition : la ligne 1 est Wailing Caverns, 15-25 environ.
        let temoin = table.get_row(1).map(|r| (r.get_string(1).to_string(), r.get_u32(dispo.niveau_min)));
        if !temoin.as_ref().is_some_and(|(n, niveau)| n == "Wailing Caverns" && (10..=20).contains(niveau)) {
            warn!("[lfd] LFGDungeons.dbc : la ligne 1 donne {temoin:?}, colonnes a revoir");
        }
        lignes.sort_by(|a, b| {
            (a.0, a.1, a.2.rec_level, a.2.min_level, a.2.id).cmp(&(b.0, b.1, b.2.rec_level, b.2.min_level, b.2.id))
        });

        // TSK-1356 : noms traduits des en-tetes, de `LFGDungeonGroup` du client 4.4 s'il est monte ; sinon les noms
        // anglais ci-dessus (WotLK).
        #[cfg(feature = "cata")]
        let noms_du_client = quest3d_donnees_cata::dbc_cata::noms_des_groupes_de_donjons(|t| mpq.read(&format!("DBFilesClient\\{t}.db2")));
        #[cfg(not(feature = "cata"))]
        let noms_du_client = std::collections::BTreeMap::<u32, String>::new();
        let nom_du_groupe = |g: u32| noms_du_client.get(&g).cloned().unwrap_or_else(|| nom_du_groupe(g).to_string());
        let mut c = Self::default();
        let mut groupe_courant = 0;
        let mut groupe_de_raid = 0;
        for (groupe, _, mut d) in lignes {
            if d.type_id == TYPE_ALEATOIRE {
                c.aleatoires.push(d);
                continue;
            }
            // TSK-984 suite : les raids classes vont au navigateur de raids, par en-tete.
            if groupe != 0 && d.type_id == TYPE_RAID {
                if groupe != groupe_de_raid {
                    groupe_de_raid = groupe;
                    c.raids.push(LfgDungeonData {
                        id: en_tete(groupe),
                        name: nom_du_groupe(groupe),
                        expansion_level: d.expansion_level,
                        group_id: en_tete(groupe),
                        ..Default::default()
                    });
                }
                d.max_players = if d.difficulty == 1 { 25 } else { 10 };
                c.raids.push(d);
                continue;
            }
            // Le chercheur de donjons ne liste que des donjons classes.
            if groupe == 0 || !(d.type_id == TYPE_DONJON || d.type_id == TYPE_HEROIQUE) {
                continue;
            }
            if groupe != groupe_courant {
                groupe_courant = groupe;
                c.liste.push(LfgDungeonData {
                    id: en_tete(groupe),
                    name: nom_du_groupe(groupe),
                    expansion_level: d.expansion_level,
                    group_id: en_tete(groupe),
                    ..Default::default()
                });
            }
            c.liste.push(d);
        }
        info!(
            "[lfd] LFGDungeons.dbc ({} colonnes) : {} lignes listables, {} aleatoires {:?}, {} lignes de raids",
            table.field_count,
            c.liste.len(),
            c.aleatoires.len(),
            c.aleatoires.iter().map(|d| d.id).collect::<Vec<_>>(),
            c.raids.len()
        );
        c
    }
}

/// Reponses `SMSG_LFG_PLAYER_INFO`, posees par `net_movement`.
#[derive(Resource, Default)]
pub struct InfosLfgRecues(pub Vec<LfgInfosJoueur>);

/// Aleatoires ouverts (avec leurs recompenses) et verrous, depuis la reponse
/// du serveur. `objet` donne (nom, icone) d'une recompense quand on les
/// connait ; sinon le FrameXML attend (« waiting on the item data »).
pub fn appliquer(lfg: &mut LfgState, infos: &LfgInfosJoueur, objet: impl Fn(u32, u32) -> (String, String)) {
    lfg.random_dungeons = infos
        .aleatoires
        .iter()
        .filter_map(|r| {
            let mut d = lfg.catalogue_aleatoires.iter().find(|d| d.id == r.donjon as i32)?.clone();
            d.done_today = r.fait_aujourd_hui;
            d.money_base = r.argent;
            d.xp_base = r.experience;
            d.rewards = r
                .objets
                .iter()
                .map(|&(id, affichage, nombre)| {
                    let (name, texture) = objet(id, affichage);
                    LfgRewardItem { name, texture, num_items: nombre, ..Default::default() }
                })
                .collect();
            Some(d)
        })
        .collect();
    lfg.verrous = infos.verrous.iter().map(|&(d, v)| (d as i32, v)).collect();
}

/// Evenements du cycle LFG (`SMSG_LFG_UPDATE_*`, proposition, roles, vote), poses par `net_movement`.
#[derive(Resource, Default)]
pub struct EvenementsLfgRecus(pub Vec<EvenementLfg>);

/// Ce qu'une reponse du serveur change cote Lua : evenements a tirer et message a afficher.
#[derive(Debug, Default, PartialEq)]
pub struct SortieLfg {
    pub evenements: Vec<(&'static str, Vec<String>)>,
    pub message: Option<String>,
}

fn role_en_texte(bits: u32) -> &'static str {
    // 2 tank, 4 soigneur, 8 degats ; un joueur sans role annonce n'est pas un soigneur.
    if bits & 2 != 0 {
        "TANK"
    } else if bits & 4 != 0 {
        "HEALER"
    } else {
        "DAMAGER"
    }
}

/// Applique une reponse du serveur a l'etat LFG. Rien n'est devine : la file, la proposition
/// et le vote n'existent que parce que le serveur les a annonces.
#[cfg(test)]
pub fn appliquer_cycle(lfg: &mut LfgState, ev: EvenementLfg, moi: u64, nom_de: impl Fn(u64) -> String) -> SortieLfg {
    appliquer_cycle_complet(lfg, ev, moi, nom_de, |zone| zone.to_string())
}

/// `appliquer_cycle` avec le nom des zones (TSK-984 suite : la liste du navigateur de raids
/// affiche la zone de chaque inscrit).
pub fn appliquer_cycle_complet(
    lfg: &mut LfgState,
    ev: EvenementLfg,
    moi: u64,
    nom_de: impl Fn(u64) -> String,
    zone_de: impl Fn(u32) -> String,
) -> SortieLfg {
    let mut sortie = SortieLfg::default();
    let nom_du_donjon = |lfg: &LfgState, id: u32| {
        lfg.catalogue_aleatoires
            .iter()
            .chain(lfg.specific_dungeons.iter())
            .find(|d| d.id == id as i32)
            .cloned()
    };
    match ev {
        EvenementLfg::MiseAJour { donjons, en_file, .. } => {
            lfg.is_queued = en_file;
            lfg.queued_dungeons = if en_file { donjons.iter().map(|&d| d as i32).collect() } else { Vec::new() };
            if !en_file {
                lfg.queue_stats.clear();
            }
            sortie.evenements.push(("LFG_UPDATE", vec![]));
        }
        EvenementLfg::Statut { donjon, attente_moyenne, attente, tanks, soigneurs, degats, en_file_depuis } => {
            let d = nom_du_donjon(lfg, donjon);
            lfg.queue_stats.insert(
                1,
                LfgQueueStats {
                    has_data: true,
                    tank_needs: u32::from(tanks),
                    healer_needs: u32::from(soigneurs),
                    dps_needs: u32::from(degats),
                    instance_type: d.as_ref().map_or(0, |d| d.type_id),
                    instance_name: d.map(|d| d.name).unwrap_or_default(),
                    average_wait: attente_moyenne,
                    my_wait: attente,
                    queued_time: en_file_depuis,
                    ..Default::default()
                },
            );
            sortie.evenements.push(("LFG_QUEUE_STATUS_UPDATE", vec![]));
        }
        EvenementLfg::Proposition { donjon, etat, id, rencontres, silencieuse, membres } => match etat {
            0 => {
                let nouvelle = lfg.proposal.as_ref().is_none_or(|p| p.id != id);
                let d = nom_du_donjon(lfg, donjon);
                let moi_m = membres.iter().find(|m| m.soi);
                lfg.proposal = Some(LfgProposal {
                    exists: true,
                    type_id: d.as_ref().map_or(1, |d| d.type_id),
                    id,
                    name: d.as_ref().map(|d| d.name.clone()).unwrap_or_default(),
                    texture: d.map(|d| d.texture).unwrap_or_default(),
                    role: moi_m.map_or("DAMAGER", |m| role_en_texte(m.role)).to_string(),
                    has_responded: moi_m.is_some_and(|m| m.a_repondu),
                    encounters: rencontres,
                    members: membres
                        .iter()
                        .map(|m| LfgProposalMember {
                            is_leader: m.role & 1 != 0,
                            role: role_en_texte(m.role).to_string(),
                            responded: m.a_repondu,
                            is_accepted: m.a_accepte,
                        })
                        .collect(),
                });
                if nouvelle && !silencieuse {
                    sortie.evenements.push(("LFG_PROPOSAL_SHOW", vec![]));
                }
                sortie.evenements.push(("LFG_PROPOSAL_UPDATE", vec![]));
            }
            1 => {
                sortie.evenements.push(("LFG_PROPOSAL_FAILED", vec![]));
                lfg.proposal = None;
            }
            _ => {
                sortie.evenements.push(("LFG_PROPOSAL_SUCCEEDED", vec![]));
                lfg.proposal = None;
            }
        },
        EvenementLfg::VerificationRoles { etat, initiale, donjons, membres } => {
            // 2 : verification en cours ; toute autre valeur (1 reussie, 5 annulee, ...) la ferme.
            let genre = |lfg: &LfgState, id: u32| nom_du_donjon(lfg, id).map_or(1, |d| d.type_id);
            let attente_de_moi = membres.iter().any(|m| m.guid == moi && !m.pret);
            lfg.role_check = Some(LfgRoleCheck {
                in_progress: initiale,
                donjons: donjons.iter().map(|&d| (d, genre(lfg, d))).collect(),
                membres: membres.len() as u32,
            });
            sortie.evenements.push(("LFG_ROLE_CHECK_UPDATE", vec![]));
            if initiale && attente_de_moi {
                sortie.evenements.push(("LFG_ROLE_CHECK_SHOW", vec![]));
            } else {
                sortie.evenements.push(("LFG_ROLE_CHECK_HIDE", vec![]));
            }
            if etat != 2 && !initiale {
                lfg.role_check = None;
            }
        }
        EvenementLfg::ResultatInscription { resultat, etat } => {
            if resultat != 0 {
                lfg.is_queued = false;
                sortie.message = Some(format!("Recherche de donjon : inscription refusee (code {resultat}, etat {etat})."));
                sortie.evenements.push(("LFG_UPDATE", vec![]));
            }
        }
        EvenementLfg::Vote { en_cours, a_vote, accord, victime, votes, pour, reste, raison, .. } => {
            lfg.boot_proposal = Some(LfgBootProposal {
                in_progress: en_cours,
                did_vote: a_vote,
                my_vote: accord,
                target_name: nom_de(victime),
                total_votes: votes,
                boot_votes: pour,
                time_left: reste,
                reason: raison,
            });
            sortie.evenements.push(("LFG_BOOT_PROPOSAL_UPDATE", vec![]));
        }
        EvenementLfg::TeleportationRefusee(code) => {
            sortie.message = Some(format!("Teleportation vers le donjon refusee (code {code})."));
        }
        // TSK-942 : offre de poursuivre le donjon ; `StaticPopup` `LFG_OFFER_CONTINUE` lit le nom.
        EvenementLfg::Continuer(donjon) => {
            let nom = nom_du_donjon(lfg, donjon).map(|d| d.name).unwrap_or_else(|| format!("donjon {donjon}"));
            sortie.evenements.push(("LFG_OFFER_CONTINUE", vec![nom, donjon.to_string()]));
        }
        // TSK-942 : recompense du donjon aleatoire ; `LFG_COMPLETION_REWARD` ouvre le dialogue.
        EvenementLfg::Recompense { aleatoire, donjon, termine, etrangers, argent, experience, objets } => {
            let nom = nom_du_donjon(lfg, aleatoire).or_else(|| nom_du_donjon(lfg, donjon)).map(|d| d.name).unwrap_or_else(|| format!("donjon {donjon}"));
            lfg.recompense_terminee = Some(quest3d_lua::state::RecompenseDeDonjon { nom: nom.clone(), argent, experience, etrangers, objets });
            if termine {
                sortie.message = Some(format!("Donjon aleatoire termine : {nom} ({} cuivre, {experience} points d'experience).", argent));
            }
            sortie.evenements.push(("LFG_COMPLETION_REWARD", vec![]));
        }
        EvenementLfg::Desactive => {
            lfg.is_queued = false;
            sortie.message = Some("La recherche de donjons est desactivee sur ce serveur.".to_string());
            sortie.evenements.push(("LFG_UPDATE", vec![]));
        }
        // TSK-984 suite : la liste du navigateur de raids ; une liste complete remplace la
        // precedente, une liste partielle retire puis ajoute ou met a jour.
        EvenementLfg::Liste(liste) => {
            if liste.complete {
                lfg.lfr.joueurs.clear();
            } else {
                lfg.lfr.joueurs.retain(|j| !liste.retires.contains(&j.guid));
            }
            let membres_du_groupe = |g: u64| liste.joueurs.iter().filter(|j| g != 0 && j.groupe == g).count() as u32;
            for j in &liste.joueurs {
                let (jeton, _) = crate::gui_host::get_class_name(j.classe);
                let nouveau = quest3d_lua::state::JoueurLfrLua {
                    guid: j.guid,
                    nom: nom_de(j.guid),
                    niveau: j.niveau as u32,
                    zone: zone_de(j.zone),
                    classe: crate::gui_host::nom_de_classe(j.classe).to_string(),
                    jeton_classe: jeton.to_string(),
                    commentaire: j.commentaire.clone(),
                    membres: membres_du_groupe(j.groupe),
                    chef: j.roles & 1 != 0,
                    tank: j.roles & 2 != 0,
                    soigneur: j.roles & 4 != 0,
                    degats: j.roles & 8 != 0,
                };
                match lfg.lfr.joueurs.iter_mut().find(|e| e.guid == j.guid) {
                    Some(e) => *e = nouveau,
                    None => lfg.lfr.joueurs.push(nouveau),
                }
            }
            sortie.evenements.push(("LFG_UPDATE", vec![]));
        }
    }
    sortie
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_net::world::lfg::LfgRecompense;

    /// TSK-984 suite : la liste du navigateur de raids se traduit en inscrits lisibles par le FrameXML.
    #[test]
    fn la_liste_des_raids_remplit_les_inscrits() {
        use quest3d_net::world::lfg::{JoueurLfr, ListeLfr};
        let mut lfg = LfgState::default();
        let j = |guid, classe, roles, groupe| JoueurLfr { guid, niveau: 80, classe, race: 1, commentaire: "LFR".into(), groupe, roles, zone: 12, statut: 1 };
        let liste = ListeLfr { donjon: 249, complete: true, retires: vec![], groupes: vec![], joueurs: vec![j(7, 8, 8, 100), j(8, 1, 3, 100)] };
        let s = appliquer_cycle_complet(&mut lfg, EvenementLfg::Liste(liste), 1, |g| format!("Joueur{g}"), |z| format!("Zone{z}"));
        assert_eq!(s.evenements, vec![("LFG_UPDATE", vec![])]);
        assert_eq!(lfg.lfr.joueurs.len(), 2);
        let m = &lfg.lfr.joueurs[0];
        assert_eq!((m.nom.as_str(), m.jeton_classe.as_str(), m.classe.as_str(), m.zone.as_str(), m.membres, m.degats, m.tank), ("Joueur7", "MAGE", "Mage", "Zone12", 2, true, false));
        assert!(lfg.lfr.joueurs[1].chef && lfg.lfr.joueurs[1].tank);
        // Mise a jour partielle : 8 retire, 7 mis a jour.
        let liste = ListeLfr { donjon: 249, complete: false, retires: vec![8], groupes: vec![], joueurs: vec![j(7, 8, 4, 0)] };
        appliquer_cycle(&mut lfg, EvenementLfg::Liste(liste), 1, |g| format!("Joueur{g}"));
        assert_eq!(lfg.lfr.joueurs.len(), 1);
        assert!(lfg.lfr.joueurs[0].soigneur && lfg.lfr.joueurs[0].membres == 0 && lfg.lfr.joueurs[0].zone == "12");
    }

    /// Un aleatoire annonce par le serveur prend le nom du catalogue ; un
    /// identifiant inconnu du catalogue est ecarte plutot qu'invente.
    #[test]
    fn les_aleatoires_viennent_du_serveur_et_du_catalogue() {
        let mut lfg = LfgState {
            catalogue_aleatoires: vec![LfgDungeonData { id: 258, name: "Random Classic Dungeon".into(), type_id: 6, ..Default::default() }],
            ..Default::default()
        };
        let infos = LfgInfosJoueur {
            aleatoires: vec![
                LfgRecompense { donjon: 258, argent: 1500, experience: 4200, objets: vec![(29434, 1, 2)], ..Default::default() },
                LfgRecompense { donjon: 999, ..Default::default() },
            ],
            verrous: vec![(4, 2)],
        };
        appliquer(&mut lfg, &infos, |id, _| (format!("objet {id}"), String::new()));
        assert_eq!(lfg.random_dungeons.len(), 1);
        let d = &lfg.random_dungeons[0];
        assert_eq!((d.name.as_str(), d.money_base, d.xp_base), ("Random Classic Dungeon", 1500, 4200));
        assert_eq!(d.rewards[0].name, "objet 29434");
        assert_eq!(d.rewards[0].num_items, 2);
        assert_eq!(lfg.verrous.get(&4), Some(&2));
    }

    use quest3d_net::world::lfg::{MembreProposition, MembreRoles};

    fn lfg_avec_donjon() -> LfgState {
        LfgState {
            catalogue_aleatoires: vec![LfgDungeonData { id: 258, name: "Donjon aleatoire".into(), type_id: 6, ..Default::default() }],
            ..Default::default()
        }
    }

    #[test]
    fn la_file_n_existe_que_par_la_reponse_du_serveur() {
        let mut lfg = lfg_avec_donjon();
        let s = appliquer_cycle(&mut lfg, EvenementLfg::MiseAJour { groupe: false, genre: 6, en_file: true, donjons: vec![258], commentaire: String::new() }, 1, |_| String::new());
        assert!(lfg.is_queued && lfg.queued_dungeons == vec![258]);
        assert_eq!(s.evenements, vec![("LFG_UPDATE", vec![])]);
        let s = appliquer_cycle(&mut lfg, EvenementLfg::Statut { donjon: 258, attente_moyenne: 300, attente: 90, tanks: 0, soigneurs: 1, degats: 2, en_file_depuis: 30 }, 1, |_| String::new());
        let q = &lfg.queue_stats[&1];
        assert!(q.has_data && q.healer_needs == 1 && q.instance_name == "Donjon aleatoire" && q.my_wait == 90);
        assert_eq!(s.evenements[0].0, "LFG_QUEUE_STATUS_UPDATE");
        appliquer_cycle(&mut lfg, EvenementLfg::MiseAJour { groupe: false, genre: 7, en_file: false, donjons: vec![], commentaire: String::new() }, 1, |_| String::new());
        assert!(!lfg.is_queued && lfg.queue_stats.is_empty());
    }

    #[test]
    fn la_proposition_s_ouvre_une_fois_puis_se_ferme_sur_echec_ou_reussite() {
        let mut lfg = lfg_avec_donjon();
        let membres = vec![
            MembreProposition { role: 2, soi: true, a_repondu: false, a_accepte: false },
            MembreProposition { role: 4, soi: false, a_repondu: true, a_accepte: true },
        ];
        let ev = |etat, silencieuse| EvenementLfg::Proposition { donjon: 258, etat, id: 77, rencontres: 0, silencieuse, membres: membres.clone() };
        let s = appliquer_cycle(&mut lfg, ev(0, false), 1, |_| String::new());
        assert_eq!(s.evenements.iter().map(|e| e.0).collect::<Vec<_>>(), vec!["LFG_PROPOSAL_SHOW", "LFG_PROPOSAL_UPDATE"]);
        let p = lfg.proposal.clone().unwrap();
        assert_eq!((p.id, p.role.as_str(), p.has_responded, p.members.len()), (77, "TANK", false, 2));
        // La meme proposition mise a jour ne rouvre pas la fenetre.
        let s = appliquer_cycle(&mut lfg, ev(0, false), 1, |_| String::new());
        assert_eq!(s.evenements.iter().map(|e| e.0).collect::<Vec<_>>(), vec!["LFG_PROPOSAL_UPDATE"]);
        let s = appliquer_cycle(&mut lfg, ev(1, false), 1, |_| String::new());
        assert_eq!(s.evenements[0].0, "LFG_PROPOSAL_FAILED");
        assert!(lfg.proposal.is_none());
        appliquer_cycle(&mut lfg, ev(0, false), 1, |_| String::new());
        let s = appliquer_cycle(&mut lfg, ev(2, false), 1, |_| String::new());
        assert_eq!(s.evenements[0].0, "LFG_PROPOSAL_SUCCEEDED");
    }

    #[test]
    fn la_verification_des_roles_n_ouvre_que_pour_qui_n_a_pas_repondu() {
        let mut lfg = lfg_avec_donjon();
        let membres = vec![MembreRoles { guid: 5, pret: true, roles: 2, niveau: 80 }, MembreRoles { guid: 1, pret: false, roles: 0, niveau: 80 }];
        let s = appliquer_cycle(&mut lfg, EvenementLfg::VerificationRoles { etat: 2, initiale: true, donjons: vec![258], membres: membres.clone() }, 1, |_| String::new());
        assert!(s.evenements.iter().any(|e| e.0 == "LFG_ROLE_CHECK_SHOW"));
        assert_eq!(lfg.role_check.as_ref().map(|r| (r.in_progress, r.donjons.clone(), r.membres)), Some((true, vec![(258, 6)], 2)));
        let s = appliquer_cycle(&mut lfg, EvenementLfg::VerificationRoles { etat: 2, initiale: true, donjons: vec![258], membres }, 5, |_| String::new());
        assert!(s.evenements.iter().any(|e| e.0 == "LFG_ROLE_CHECK_HIDE"), "le chef a deja repondu");
        let s = appliquer_cycle(&mut lfg, EvenementLfg::VerificationRoles { etat: 1, initiale: false, donjons: vec![], membres: vec![] }, 1, |_| String::new());
        assert!(s.evenements.iter().any(|e| e.0 == "LFG_ROLE_CHECK_HIDE"));
        assert!(lfg.role_check.is_none());
    }

    #[test]
    fn le_vote_nomme_la_victime_et_les_refus_laissent_un_message() {
        let mut lfg = LfgState::default();
        let s = appliquer_cycle(&mut lfg, EvenementLfg::Vote { en_cours: true, a_vote: false, accord: false, victime: 9, votes: 1, pour: 1, reste: 100, requis: 3, raison: "AFK".into() }, 1, |g| format!("Joueur{g}"));
        let b = lfg.boot_proposal.clone().unwrap();
        assert_eq!((b.target_name.as_str(), b.reason.as_str(), b.boot_votes), ("Joueur9", "AFK", 1));
        assert_eq!(s.evenements[0].0, "LFG_BOOT_PROPOSAL_UPDATE");
        lfg.is_queued = true;
        let s = appliquer_cycle(&mut lfg, EvenementLfg::ResultatInscription { resultat: 6, etat: 0 }, 1, |_| String::new());
        assert!(!lfg.is_queued && s.message.is_some());
        let s = appliquer_cycle(&mut lfg, EvenementLfg::TeleportationRefusee(4), 1, |_| String::new());
        assert!(s.message.unwrap().contains('4'));
    }
}

