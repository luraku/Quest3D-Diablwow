//! Cablage reseau des familles Echange, Inspection, JcJ, Hotel des ventes et
//! Maitre de vol (TSK-656/661/662/663/664).
//!
//! Chaque famille avait ses paquets (`quest3d-net`), son API Lua et son
//! FrameXML, mais rien entre les deux : les intentions posees par le Lua
//! (`pending_*`) n'etaient lues par personne, et les evenements du serveur
//! etaient journalises puis jetes dans `net_movement`. Ce module fait les deux
//! sens, sur le modele de la recherche de donjons (`sync_lua_lfd_system`).

use bevy::prelude::*;
use quest3d_lua::mlua::prelude::*;
use quest3d_lua::state::{AuctionItemLua, BattlefieldStatusLua, LuaGameState, TradeItemLua};
use quest3d_net::world::auction::{AuctionCommandResult, AuctionItem, AuctionListResult};
use quest3d_net::world::inspect::{InspectArenaTeamStats, InspectHonorStats};
use quest3d_net::world::pvp::BattlefieldStatus;
use quest3d_net::world::opcodes;
use quest3d_net::world::taxi::ShowTaxiNodesData;
use quest3d_net::world::trade::{TradeItem, TradeStatusExtended, TradeStatusMessage, TradeStatusType};
use quest3d_net::world::WorldCommand;

/// Liste d'objets de l'Hotel des ventes, selon la requete qui l'a produite.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListeDesVentes {
    Recherche,
    MesVentes,
    MesEncheres,
}

/// Un evenement du serveur pour l'une des familles.
#[derive(Debug, Clone)]
pub enum EvenementFamille {
    Vols(ShowTaxiNodesData),
    VolReponse(u32),
    HotelBonjour { guid: u64, house_id: u32, enabled: bool },
    HotelListe(ListeDesVentes, AuctionListResult),
    HotelResultat(AuctionCommandResult),
    ChampDeBataille(BattlefieldStatus),
    /// TSK-940 : etats du monde, scores, positions, liste du maitre de guerre, gardien de zone.
    Pvp(quest3d_net::world::pvp::EvenementPvp),
    /// TSK-955 : gemmes, jeux d'equipement, barbier, donnees de compte, courrier, posture.
    Service(quest3d_net::world::services::EvenementService),
    /// TSK-941 : vehicules.
    Vehicule(quest3d_net::world::vehicule::EvenementVehicule),
    /// TSK-942 : phase, invocation annulee, depouille, descente de monture, cadavre, arene.
    Ambiance(quest3d_net::world::ambiance::EvenementAmbiance),
    /// TSK-950 : canaux de discussion.
    Canal(quest3d_net::world::canaux::EvenementCanal),
    /// TSK-951 : points d'interet et objets recus (les messages de progression vont a `InfosUi`).
    Quete(quest3d_net::world::suivi_de_quete::EvenementDeQuete),
    /// TSK-952 : combo, runes, menace, rencontre.
    Classe(quest3d_net::world::classes::EvenementDeClasse),
    Echange(TradeStatusMessage),
    EchangeDetail(TradeStatusExtended),
    InspectionHonneur(InspectHonorStats),
    InspectionArene(InspectArenaTeamStats),
    /// TSK-995 : le joueur (mort, exploration, POI, monture, peche, divers).
    Joueur(quest3d_net::world::joueur::EvenementJoueur),
    /// TSK-996 : talents et equipement de la cible inspectee (`SMSG_INSPECT_TALENT`).
    InspectionTalents(quest3d_net::world::inspect::InspectTalent),
    /// TSK-1000 : reponses aux requetes et signalements restants.
    Requete(quest3d_net::world::requetes::EvenementRequete),
    /// TSK-679 : minuteries miroir (souffle, fatigue, feu) pour `MirrorTimer.xml`.
    Minuterie(quest3d_net::world::mirror_timer::MirrorTimerEvent),
}

const ID_ALEATOIRE: u32 = 32;

/// Les champs de bataille que le client connait (`BattlemasterList.dbc`).
///
/// Personne ne remplissait `battleground_types` : la fenetre JcJ n'avait rien
/// a proposer et `JoinBattlefield` rien a envoyer. La disposition est celle
/// mesuree sur le client monte (35 colonnes) : carte en 1, type d'instance en
/// 9 (3 = champ de bataille), niveaux en 10 et 11, joueurs par equipe en 12,
/// nom en 16. WoWee lit un fichier a plus de 31 colonnes avec le nom en 11 :
/// ce n'est pas celui-ci (cf. le piege de `factions::champs_de_texte`).
/// TSK-940 -- `WorldStateUI.dbc` du client : ce que l'AlwaysUpFrame affiche par carte et zone.
/// Disposition 3.3.5a (63 colonnes) : id, carte, zone, masque de phase, icone, texte (17),
/// infobulle (17), variable d'etat, type, icone dynamique, infobulle dynamique (17), interface
/// etendue, trois variables etendues. Un fichier a 62 colonnes (sans masque de phase) se lit aussi.
#[derive(Resource, Default, Clone)]
pub struct InterfaceDesEtatsDuMonde(pub Vec<quest3d_lua::state::EntreeUiEtatDuMonde>);

impl InterfaceDesEtatsDuMonde {
    pub fn load(mpq: &quest3d_mpq::MpqSet) -> Self {
        let chemin = r"DBFilesClient\WorldStateUI.dbc";
        let Some(octets) = mpq.read(chemin) else {
            warn!("[familles_reseau] {chemin} introuvable");
            return Self::default();
        };
        let Ok(table) = quest3d_formats::dbc::DbcTable::parse(&octets) else {
            warn!("[familles_reseau] {chemin} illisible");
            return Self::default();
        };
        let decalage = match table.field_count {
            63 => 1,
            62 => 0,
            n => {
                warn!("[familles_reseau] {chemin} : {n} colonnes, disposition inconnue");
                return Self::default();
            }
        };
        let c = |i: usize| i + decalage;
        let entrees = (0..table.record_count)
            .filter_map(|i| table.get_row_by_index(i))
            .map(|r| quest3d_lua::state::EntreeUiEtatDuMonde {
                id: r.get_u32(0),
                carte: r.get_u32(1),
                zone: r.get_u32(2),
                icone: r.get_string(c(3)).to_string(),
                texte: r.get_string(c(4)).to_string(),
                infobulle: r.get_string(c(21)).to_string(),
                variable: r.get_u32(c(38)),
                genre: r.get_u32(c(39)),
                icone_dynamique: r.get_string(c(40)).to_string(),
                infobulle_dynamique: r.get_string(c(41)).to_string(),
                ui_etendue: r.get_string(c(58)).to_string(),
                variables_etendues: [r.get_u32(c(59)), r.get_u32(c(60)), r.get_u32(c(61))],
            })
            .collect();
        Self(entrees)
    }
}

#[derive(Resource, Default, Clone)]
pub struct ChampsDeBataille(pub Vec<quest3d_lua::state::BattlegroundTypeLua>);

impl ChampsDeBataille {
    pub fn load(mpq: &quest3d_mpq::MpqSet) -> Self {
        let chemin = r"DBFilesClient\BattlemasterList.dbc";
        let Some(octets) = mpq.read(chemin) else {
            warn!("[familles_reseau] {chemin} introuvable");
            return Self::default();
        };
        let Ok(table) = quest3d_formats::dbc::DbcTable::parse(&octets) else {
            warn!("[familles_reseau] {chemin} illisible");
            return Self::default();
        };
        // TSK-678 : 3.3.5a (32 colonnes) -- type 9, nom 11, niveaux 30-31, pas
        // de nombre de joueurs ; 3.0 (35) -- type 9, niveaux 10-11, joueurs
        // 12, nom 16.
        let (col_nom, col_min, col_max, col_joueurs) = match table.field_count {
            32 => (11, 30, 31, None),
            35 => (16, 10, 11, Some(12)),
            n => {
                warn!("[familles_reseau] {chemin} : {n} colonnes, disposition inconnue");
                return Self::default();
            }
        };
        let mut liste = Vec::new();
        for i in 0..table.record_count {
            let Some(r) = table.get_row_by_index(i) else { continue };
            let (id, genre, nom) = (r.get_u32(0), r.get_u32(9), r.get_string(col_nom));
            // Le champ de bataille aleatoire (id 32) a un type d'instance nul ;
            // le client le propose en tete de liste.
            let aleatoire = id == ID_ALEATOIRE;
            if id == 0 || (genre != 3 && !aleatoire) || nom.is_empty() {
                continue;
            }
            liste.push(quest3d_lua::state::BattlegroundTypeLua {
                id,
                name: nom.to_string(),
                can_enter: true,
                is_holiday: false,
                is_random: aleatoire,
                map_description: String::new(),
                max_players: col_joueurs.map_or(0, |c| r.get_u32(c)),
                game_type: String::new(),
                icon_texture: String::new(),
                short_description: String::new(),
                min_level: if aleatoire { 10 } else { r.get_u32(col_min) },
                max_level: if aleatoire { 80 } else { r.get_u32(col_max) },
            });
        }
        liste.sort_by_key(|b| (!b.is_random, b.id));
        info!("[familles_reseau] {} champs de bataille lus dans {chemin}", liste.len());
        Self(liste)
    }
}

/// File remplie par `net_movement::world_events_system`.
#[derive(Resource, Default)]
pub struct EvenementsDesFamilles(pub Vec<EvenementFamille>);

/// Ce que le serveur a dit, rendu en etat Lua et en evenements FrameXML.
/// Rend la liste des evenements a tirer, dans l'ordre.
/// TSK-950 : les onze arguments de `CHAT_MSG_CHANNEL_*` (texte ou genre d'avis, joueur, langue,
/// « N. canal », cible ou auteur, drapeaux, 0, N, canal, 0, 0) et ceux des evenements de la
/// fenetre des canaux (`CHANNEL_COUNT_UPDATE(N, nombre)`, `CHANNEL_ROSTER_UPDATE(N)`).
fn arguments_de_canal(lua: &Lua, st: &LuaGameState, e: &quest3d_net::world::canaux::EvenementCanal, nom_evt: &str, nom: &dyn Fn(u64) -> String) -> LuaMultiValue {
    use quest3d_net::world::canaux::{EvenementCanal as C, GENRES_D_AVIS};
    let chaine = |s: &str| LuaValue::String(lua.create_string(s).unwrap());
    let canal = match e {
        C::Avis { canal, .. } | C::Liste { canal, .. } | C::NombreDeMembres { canal, .. } => canal.as_str(),
    };
    let numero = st.canaux.iter().position(|c| c.nom == canal).map(|p| p as quest3d_lua::mlua::Integer + 1).unwrap_or(0);
    let numerote = if numero > 0 { format!("{numero}. {canal}") } else { canal.to_string() };
    match (e, nom_evt) {
        (_, "CHANNEL_UI_UPDATE") => LuaMultiValue::new(),
        (_, "CHANNEL_ROSTER_UPDATE") => LuaMultiValue::from_vec(vec![LuaValue::Integer(numero)]),
        (C::NombreDeMembres { nombre, .. }, "CHANNEL_COUNT_UPDATE") => LuaMultiValue::from_vec(vec![LuaValue::Integer(numero), LuaValue::Integer(*nombre as quest3d_lua::mlua::Integer)]),
        _ => {
            let (premier, joueur, auteur) = match e {
                C::Avis { genre, guid, guid2, nom: nom_cite, .. } => (
                    GENRES_D_AVIS.get(*genre as usize).copied().unwrap_or("UNKNOWN").to_string(),
                    guid.map(nom).or_else(|| nom_cite.clone()).unwrap_or_default(),
                    guid2.map(nom).unwrap_or_default(),
                ),
                C::Liste { membres, .. } => (membres.iter().map(|(g, _)| nom(*g)).collect::<Vec<_>>().join(", "), String::new(), String::new()),
                C::NombreDeMembres { .. } => (String::new(), String::new(), String::new()),
            };
            LuaMultiValue::from_vec(vec![
                chaine(&premier),
                chaine(&joueur),
                chaine(""),
                chaine(&numerote),
                chaine(&auteur),
                chaine(""),
                LuaValue::Integer(0),
                LuaValue::Integer(numero),
                chaine(canal),
                LuaValue::Integer(0),
                LuaValue::Integer(0),
            ])
        }
    }
}

pub fn appliquer(
    st: &mut LuaGameState,
    evenement: &EvenementFamille,
    objet: &dyn Fn(u32) -> Option<(String, String, u32)>,
    nom: &dyn Fn(u64) -> String,
) -> Vec<&'static str> {
    match evenement {
        // TSK-679 : l'etat de la minuterie, puis l'evenement que `MirrorTimer.lua` attend.
        EvenementFamille::Minuterie(m) => {
            use quest3d_lua::api::minuteries as mm;
            use quest3d_net::world::mirror_timer::MirrorTimerEvent as M;
            match *m {
                M::Start { timer, value, max, scale, paused, spell_id } if mm::demarrer(st, timer, value, max, scale, paused, spell_id) => vec!["MIRROR_TIMER_START"],
                M::Pause { timer, paused } if mm::suspendre(st, timer, paused) => vec!["MIRROR_TIMER_PAUSE"],
                M::Stop { timer } if mm::arreter(st, timer) => vec!["MIRROR_TIMER_STOP"],
                _ => vec![],
            }
        }
        // TSK-1000 : requetes et signalements restants.
        EvenementFamille::Requete(e) => {
            use quest3d_net::world::requetes::EvenementRequete as R;
            match e {
                R::PlainteEnregistree => {
                    st.messages_de_champ.push("Plainte enregistree.".into());
                    vec![]
                }
                R::AbsentSignale { resultat, guid } => {
                    let qui = nom(*guid);
                    st.messages_de_champ.push(if *resultat == quest3d_net::world::requetes::AFK_SIGNALE { format!("{qui} est signale(e) absent(e).") } else { format!("Impossible de signaler {qui} (code {resultat}).") });
                    vec![]
                }
                R::DeconnexionAnnulee => {
                    st.pending_logout = false;
                    st.messages_de_champ.push("Deconnexion annulee.".into());
                    vec!["LOGOUT_CANCEL"]
                }
                R::RoleChoisi { .. } => vec!["LFG_ROLE_CHECK_ROLE_CHOSEN"],
                R::RechercheMiseAJour(en_file) => {
                    if !*en_file {
                        st.lfg.lfr.recherche = None;
                    }
                    vec!["LFG_UPDATE"]
                }
                R::OuvrirOutilDonjon(_) => vec!["LFG_OPEN_FROM_GOSSIP"],
                R::InvitesDeMasse { guilde, guids } => {
                    let Some(ouvert) = st.calendrier.ouvert.as_mut() else { return vec![] };
                    for g in guids {
                        if ouvert.invitations.iter().any(|i| i.guid == *g) {
                            continue;
                        }
                        ouvert.invitations.push(quest3d_lua::state::InviteCalendrierLua { guid: *g, nom: nom(*g), de_guilde: *guilde, ..Default::default() });
                    }
                    vec!["CALENDAR_UPDATE_EVENT"]
                }
                R::Verrou { ajoute, carte, difficulte, secondes, instance } => {
                    if *ajoute {
                        if !st.verrous_de_raid.iter().any(|v| v.instance == *instance) {
                            let fin = f64::from(st.current_time) + f64::from(*secondes);
                            st.verrous_de_raid.push(quest3d_lua::state::VerrouDeRaid { carte: *carte, instance: *instance, difficulte: *difficulte, verrouille: true, fin, raid: true, ..Default::default() });
                        }
                    } else {
                        st.verrous_de_raid.retain(|v| v.instance != *instance);
                    }
                    vec!["UPDATE_INSTANCE_INFO"]
                }
                R::VerrouMisAJour { carte, difficulte, nouveau, .. } => {
                    let maintenant = f64::from(st.current_time);
                    for v in st.verrous_de_raid.iter_mut().filter(|v| v.carte == *carte && v.difficulte == *difficulte) {
                        v.etendu = !v.etendu;
                        v.fin = maintenant + f64::from(*nouveau);
                    }
                    vec!["UPDATE_INSTANCE_INFO"]
                }
                R::NoteDInvite { invitation, texte, .. } | R::NoteRecue { invitation, texte } => {
                    let Some(ouvert) = st.calendrier.ouvert.as_mut() else { return vec![] };
                    for i in ouvert.invitations.iter_mut().filter(|i| i.invitation == *invitation) {
                        i.texte = texte.clone();
                    }
                    vec!["CALENDAR_UPDATE_EVENT"]
                }
                R::RetraitRestant(restant) => {
                    st.retrait_restant_guilde = *restant;
                    vec!["GUILDBANK_UPDATE_WITHDRAWMONEY"]
                }
            }
        }
        EvenementFamille::Vols(d) => {
            st.current_taxi_npc_guid = Some(d.npc_guid);
            st.current_taxi_node_id = Some(d.nearest_node);
            // TSK-1130 : les points connus (masque du serveur) de la carte du point courant, places sur la
            // carte de son continent (`TaxiNodes.dbc`, `WorldMapArea`), prix du trajet direct (`TaxiPath.dbc`).
            st.taxi_nodes = noeuds_de_la_carte(st, d);
            vec!["TAXIMAP_OPENED"]
        }
        // 0 = vol accepte ; toute autre valeur est un refus, la carte reste.
        EvenementFamille::VolReponse(0) => vec!["TAXIMAP_CLOSED"],
        // TSK-1187 : un refus du serveur s'affichait nulle part (vol en forme de felin : rien ne se passait).
        // Textes `ERR_TAXI*` du client, dans l'ordre de `ActivateTaxiReply` (AzerothCore, SharedDefines.h).
        EvenementFamille::VolReponse(code) => {
            if let Some(texte) = texte_de_refus_de_vol(*code) {
                st.messages_de_champ.push(texte.into());
            }
            vec![]
        }
        EvenementFamille::HotelBonjour { guid, house_id, enabled } => {
            if !enabled {
                return vec![];
            }
            st.current_auctioneer_guid = Some(*guid);
            st.current_auction_house_id = *house_id;
            vec!["AUCTION_HOUSE_SHOW"]
        }
        EvenementFamille::HotelListe(liste, res) => {
            let lignes: Vec<AuctionItemLua> = res.items.iter().map(|i| vente(i, st.player.guid, objet, nom)).collect();
            match liste {
                ListeDesVentes::Recherche => {
                    st.auction_items = lignes;
                    // Jusqu'a 50 resultats, le serveur ne trie pas : le client le fait.
                    let criteres = st.auction_sorts.get("list").cloned().unwrap_or_default();
                    quest3d_lua::api::auction::trier_ventes(&mut st.auction_items, &criteres);
                    st.auction_total_count = res.total_count;
                    vec!["AUCTION_ITEM_LIST_UPDATE"]
                }
                ListeDesVentes::MesVentes => {
                    st.auction_owner_items = lignes;
                    let criteres = st.auction_sorts.get("owner").cloned().unwrap_or_default();
                    quest3d_lua::api::auction::trier_ventes(&mut st.auction_owner_items, &criteres);
                    vec!["AUCTION_OWNED_LIST_UPDATE"]
                }
                ListeDesVentes::MesEncheres => {
                    st.auction_bidder_items = lignes;
                    let criteres = st.auction_sorts.get("bidder").cloned().unwrap_or_default();
                    quest3d_lua::api::auction::trier_ventes(&mut st.auction_bidder_items, &criteres);
                    vec!["AUCTION_BIDDER_LIST_UPDATE"]
                }
            }
        }
        // Apres une enchere, une vente ou une annulation, le client relit ses
        // deux listes ; une erreur ne change rien a relire.
        EvenementFamille::HotelResultat(r) => {
            if r.error_code == 0 {
                st.pending_auction_query_owner = true;
                st.pending_auction_query_bidder = true;
            }
            // Vente acceptee (action 0) : l'objet a quitte le sac, la case de vente se vide.
            if r.error_code == 0 && r.action == 0 && st.auction_sell_item.take().is_some() {
                return vec!["NEW_AUCTION_UPDATE", "AUCTION_OWNED_LIST_UPDATE"];
            }
            vec![]
        }
        EvenementFamille::Pvp(e) => pvp(st, e, nom),
        EvenementFamille::Service(e) => service(st, e, nom),
        EvenementFamille::Vehicule(e) => {
            use quest3d_net::world::vehicule::EvenementVehicule as V;
            match e {
                V::Donnees { vehicule, id } if *id != 0 => {
                    st.vehicule = Some((*vehicule, *id));
                    // Le siege du joueur n'est pas dans le paquet : pilote si un siege pilote existe et
                    // que le serveur a retire le controle au joueur (`ControleDuJoueur`), decide par l'hote.
                    if let Some(s) = st.vehicule_sieges.iter_mut().find(|s| s.passager == 0) {
                        s.passager = st.player.guid;
                    }
                    vec!["UNIT_ENTERING_VEHICLE", "UNIT_ENTERED_VEHICLE", "VEHICLE_UPDATE", "PLAYER_GAINS_VEHICLE_DATA", "VEHICLE_PASSENGERS_CHANGED"]
                }
                V::Donnees { .. } => {
                    st.vehicule = None;
                    st.vehicule_pilote = false;
                    st.vehicule_sieges.clear();
                    st.vehicule_indicateur = (0, String::new(), Vec::new());
                    vec!["UNIT_EXITING_VEHICLE", "UNIT_EXITED_VEHICLE", "PLAYER_LOSES_VEHICLE_DATA", "VEHICLE_UPDATE"]
                }
                V::AuraAnnulee => vec![],
                // TSK-943 : controle du vehicule donne ou repris par le serveur.
                V::Pilote(pilote) => {
                    st.vehicule_pilote = *pilote;
                    vec!["VEHICLE_UPDATE"]
                }
            }
        }
        EvenementFamille::Classe(e) => {
            use quest3d_net::world::classes::EvenementDeClasse as K;
            let maintenant = f64::from(st.current_time);
            match e {
                K::PointsDeCombo { cible, points } => {
                    st.combo = (*cible, *points);
                    vec!["UNIT_COMBO_POINTS"]
                }
                K::RuneConvertie { index, genre } => {
                    if let Some(r) = st.runes.get_mut(*index as usize) {
                        r.genre = *genre;
                        st.runes_a_annoncer.push((*index, false));
                        return vec!["RUNE_TYPE_UPDATE"];
                    }
                    vec![]
                }
                K::Runes(liste) => {
                    let mut evs = Vec::new();
                    for (i, (genre, ecoule)) in liste.iter().enumerate() {
                        if let Some(r) = st.runes.get_mut(i) {
                            r.genre = *genre;
                            r.prete = *ecoule >= 254;
                            // 255 = recharge finie ; sinon la part restante des 10 s de base.
                            r.duree = 10.0;
                            r.debut = maintenant - f64::from(*ecoule) / 255.0 * 10.0;
                            st.runes_a_annoncer.push((i as u8, false));
                            evs.push("RUNE_TYPE_UPDATE");
                            st.runes_a_annoncer.push((i as u8, true));
                            evs.push("RUNE_POWER_UPDATE");
                        }
                    }
                    evs
                }
                K::RunesPretes(masque) => {
                    let mut evs = Vec::new();
                    for i in 0..6u8 {
                        if masque & (1 << i) != 0 {
                            if let Some(r) = st.runes.get_mut(i as usize) {
                                r.prete = true;
                                st.runes_a_annoncer.push((i, true));
                                evs.push("RUNE_POWER_UPDATE");
                            }
                        }
                    }
                    evs
                }
                K::Menace { unite, plus_haute, liste } => {
                    let entree = st.menaces.entry(*unite).or_default();
                    entree.1 = liste.clone();
                    if plus_haute.is_some() {
                        entree.0 = *plus_haute;
                    }
                    vec!["UNIT_THREAT_LIST_UPDATE", "UNIT_THREAT_SITUATION_UPDATE"]
                }
                K::MenaceEffacee(unite) => {
                    st.menaces.remove(unite);
                    vec!["UNIT_THREAT_LIST_UPDATE", "UNIT_THREAT_SITUATION_UPDATE"]
                }
                K::MenaceRetiree { unite, victime } => {
                    if let Some(e) = st.menaces.get_mut(unite) {
                        e.1.retain(|(g, _)| g != victime);
                        if e.0 == Some(*victime) {
                            e.0 = None;
                        }
                    }
                    vec!["UNIT_THREAT_LIST_UPDATE", "UNIT_THREAT_SITUATION_UPDATE"]
                }
                K::Rencontre { genre, unite, p1, .. } => {
                    match (genre, unite) {
                        (0, Some(g)) => {
                            st.rencontre.retain(|(u, _)| u != g);
                            st.rencontre.push((*g, *p1));
                            st.rencontre.sort_by_key(|(_, p)| *p);
                        }
                        (1, Some(g)) => st.rencontre.retain(|(u, _)| u != g),
                        (2, Some(g)) => {
                            if let Some(e) = st.rencontre.iter_mut().find(|(u, _)| u == g) {
                                e.1 = *p1;
                            }
                            st.rencontre.sort_by_key(|(_, p)| *p);
                        }
                        _ => {}
                    }
                    vec!["INSTANCE_ENCOUNTER_ENGAGE_UNIT"]
                }
            }
        }
        EvenementFamille::Quete(e) => {
            use quest3d_net::world::suivi_de_quete::EvenementDeQuete as Q;
            match e {
                Q::PointsDInteret(pois) => {
                    for p in pois {
                        let entree = st.pois_de_quete.entry(p.quete).or_default();
                        entree.retain(|(o, ..)| *o != p.objectif);
                        entree.push((p.objectif, p.carte, p.zone, p.points.iter().map(|(x, y)| (*x as f32, *y as f32)).collect()));
                    }
                    vec!["QUEST_POI_UPDATE"]
                }
                Q::ObjetRecu { provenance, fabrique, afficher, objet: id, nombre, .. } => {
                    if *afficher {
                        let nom_objet = objet(*id).map(|(n, _, _)| n).unwrap_or_else(|| format!("objet {id}"));
                        let verbe = if *fabrique { "Vous fabriquez" } else if *provenance == 1 { "Vous recevez un objet" } else { "Vous recevez un butin" };
                        let texte = if *nombre > 1 { format!("{verbe} : [{nom_objet}]x{nombre}.") } else { format!("{verbe} : [{nom_objet}].") };
                        st.messages_de_champ.push(texte);
                    }
                    vec![]
                }
                _ => vec![],
            }
        }
        EvenementFamille::Canal(e) => {
            use quest3d_net::world::canaux::EvenementCanal as C;
            match e {
                C::Avis { genre, canal, guid, id, drapeaux, .. } => match *genre {
                    0x02 => {
                        if !st.canaux.iter().any(|c| c.nom == *canal) {
                            st.canaux.push(quest3d_lua::state::CanalLua { id: *id, nom: canal.clone(), drapeaux: *drapeaux, ..Default::default() });
                        }
                        vec!["CHAT_MSG_CHANNEL_NOTICE", "CHANNEL_UI_UPDATE"]
                    }
                    0x03 => {
                        st.canaux.retain(|c| c.nom != *canal);
                        vec!["CHAT_MSG_CHANNEL_NOTICE", "CHANNEL_UI_UPDATE"]
                    }
                    0x00 | 0x01 => {
                        if let (Some(c), Some(g)) = (st.canaux.iter_mut().find(|c| c.nom == *canal), guid) {
                            if *genre == 0x00 {
                                if !c.membres.iter().any(|m| m.0 == *g) {
                                    c.membres.push((*g, nom(*g), 0));
                                }
                            } else {
                                c.membres.retain(|m| m.0 != *g);
                            }
                        }
                        vec![if *genre == 0x00 { "CHAT_MSG_CHANNEL_JOIN" } else { "CHAT_MSG_CHANNEL_LEAVE" }, "CHANNEL_ROSTER_UPDATE"]
                    }
                    0x12 | 0x14 | 0x15 => vec!["CHAT_MSG_CHANNEL_NOTICE_USER"],
                    _ => vec!["CHAT_MSG_CHANNEL_NOTICE"],
                },
                C::Liste { canal, drapeaux, membres } => {
                    if let Some(c) = st.canaux.iter_mut().find(|c| c.nom == *canal) {
                        c.drapeaux = *drapeaux;
                        c.membres = membres.iter().map(|(g, f)| (*g, nom(*g), *f)).collect();
                    }
                    vec!["CHAT_MSG_CHANNEL_LIST", "CHANNEL_ROSTER_UPDATE"]
                }
                C::NombreDeMembres { canal, nombre, .. } => {
                    if let Some(c) = st.canaux.iter_mut().find(|c| c.nom == *canal) {
                        c.nombre = *nombre;
                    }
                    vec!["CHANNEL_COUNT_UPDATE"]
                }
            }
        }
        EvenementFamille::Joueur(e) => {
            use quest3d_net::world::joueur::{self as jr, EvenementJoueur as J};
            match e {
                J::LieuDeLiberation { x, y, .. } => {
                    st.lieu_de_liberation = Some((*x, *y));
                    st.cadavre_a_situer = true;
                    vec!["PLAYER_DEAD"]
                }
                J::DelaiDeRecuperation(ms) => {
                    st.fin_de_recuperation_du_cadavre = st.current_time as f64 + *ms as f64 / 1000.0;
                    vec!["CORPSE_IN_RANGE"]
                }
                J::Cadavre(Some((_, x, y, _, _))) => {
                    st.position_du_cadavre = Some((*x, *y));
                    vec!["CORPSE_POSITION_UPDATE"]
                }
                J::Cadavre(None) => {
                    st.position_du_cadavre = None;
                    vec![]
                }
                J::MortForcee => {
                    st.cadavre_a_situer = true;
                    vec!["PLAYER_DEAD"]
                }
                J::EchecDeResurrection => {
                    st.messages_de_champ.push("La resurrection a echoue.".into());
                    vec![]
                }
                J::FeinteResistee => {
                    st.messages_de_champ.push("Votre feinte de mort a ete percee a jour.".into());
                    vec![]
                }
                J::Exploration { aire, xp } => {
                    // TSK-1136 : chaines du client (`ERR_ZONE_EXPLORED_XP` / `ERR_ZONE_EXPLORED`) et nom de l'aire.
                    let lieu = st.noms_des_aires.get(aire).cloned().unwrap_or_else(|| format!("{aire}"));
                    st.messages_de_champ.push(if *xp > 0 {
                        format!("Discovered {lieu}: {xp} experience gained")
                    } else {
                        format!("Discovered: {lieu}")
                    });
                    vec!["ZONE_CHANGED_NEW_AREA"]
                }
                J::PointDInteret { x, y, icone, nom, .. } => {
                    st.poi_de_dialogue = Some((*x, *y, *icone, nom.clone()));
                    st.messages_de_champ.push(format!("Point d'interet : {nom}."));
                    vec!["WORLD_MAP_UPDATE"]
                }
                J::PnjMuet { .. } => {
                    st.messages_de_champ.push("Ce personnage ne veut pas vous parler.".into());
                    vec![]
                }
                J::ResultatDeMonture(code) => {
                    let texte = match *code {
                        jr::MONTURE_OK => return vec![],
                        jr::MONTURE_PAS_ICI => "Vous ne pouvez pas monter ici.",
                        jr::MONTURE_VOUS_ETES_DEJA_MONTE => "Vous etes deja en selle.",
                        jr::MONTURE_EN_COMBAT => "Impossible de monter en combat.",
                        jr::MONTURE_ENTRAINE => "Pas d'entrainement pour cette monture.",
                        _ => "Impossible de monter.",
                    };
                    st.messages_de_champ.push(texte.into());
                    vec![]
                }
                J::AnimationDeMonture(_) | J::Descente(_) | J::AffichageForce => vec![],
                // TSK-1000 : premier clic sur un maitre de vol inconnu (ERR_NEWTAXIPATH de GlobalStrings).
                // TSK-821 : le client 3.3.5 l'affiche en rouge (`ERR_CORPSE_IS_NOT_IN_INSTANCE`).
                J::CadavreHorsDInstance => vec!["UI_ERROR_MESSAGE"],
                J::NouveauCheminDeTaxi => {
                    st.messages_de_champ.push("New flight path discovered!".into());
                    vec![]
                }
                J::PoissonPasFerre => {
                    st.messages_de_champ.push("Pas de touche.".into());
                    vec![]
                }
                J::PoissonEchappe => {
                    st.messages_de_champ.push("Le poisson s'est echappe.".into());
                    vec![]
                }
                J::CombatAnnule => vec!["PLAYER_REGEN_ENABLED"],
                J::ReactionsForcees(r) => {
                    st.reactions_forcees = r.clone();
                    vec![]
                }
                J::Ivresse { guid, seuil, .. } => {
                    let texte = match (*guid == st.player.guid, *seuil) {
                        (true, 0) => "Vous etes sobre.",
                        (true, 1) => "Vous vous sentez pompette.",
                        (true, 2) => "Vous etes ivre.",
                        (true, _) => "Vous etes completement saoul.",
                        (false, 0) => return vec![],
                        (false, _) => "{nom} titube.",
                    };
                    st.messages_de_champ.push(texte.replace("{nom}", &nom(*guid)));
                    vec![]
                }
                J::TalentsRemis(familier) => {
                    st.messages_de_champ.push(if *familier == 1 { "Les talents de votre familier ont ete remis a zero.".into() } else { "Vos talents ont ete remis a zero.".into() });
                    vec!["PLAYER_TALENT_UPDATE"]
                }
                J::GainDXp(actif) => {
                    st.gain_d_xp_actif = *actif;
                    vec!["ENABLE_XP_GAIN", "PLAYER_XP_UPDATE"]
                }
                J::NiveauOffert(ami) => {
                    st.niveau_offert_par = Some(*ami);
                    st.messages_de_champ.push(format!("{} vous offre un niveau.", nom(*ami)));
                    vec!["LEVEL_GRANT_PROPOSED"]
                }
                J::ProprieteDInstance(_) | J::DerniereInstance(_) | J::LiaisonDeZone(_) => vec!["UPDATE_INSTANCE_INFO"],
                J::Lie { aire, .. } => {
                    // TSK-1181 : `ERR_DEATHBIND_SUCCESS_S` du client, avec le nom de l'aire (affichait un numero).
                    let lieu = st.noms_des_aires.get(aire).cloned().unwrap_or_else(|| format!("{aire}"));
                    st.messages_de_champ.push(format!("{lieu} is now your home."));
                    vec!["PLAYER_UPDATE_RESTING"]
                }
                J::ErreurDeLiaison(_) => {
                    st.messages_de_champ.push("Impossible de lier votre pierre de foyer ici.".into());
                    vec![]
                }
                J::EtatImpose { .. } | J::HauteurDeCollision { .. } | J::EtatDiffuse { .. } | J::ProjectionDiffusee { .. } | J::ModeDeCourse { .. } | J::Tangage { .. } | J::TempsSaute { .. } => vec![],
                // `LEARNED_SPELL_IN_TAB` porte l'onglet du sort appris : sans lui, `SpellBookFrame_OnEvent` echouait (concatenation de nil).
                J::SortsDesappris(_) => vec!["SPELLS_CHANGED"],
                J::MinuteurADistanceRemis(_) | J::RepoussementResiste => vec![],
                J::SecousseDeCamera { .. } | J::VieMiseAJour { .. } | J::JournalDeSort { .. } | J::Projectile { .. } | J::ImageMiroir(_) | J::AnimationForcee { .. } => vec![],
            }
        }
        EvenementFamille::Ambiance(e) => {
            use quest3d_net::world::ambiance::EvenementAmbiance as A;
            match e {
                A::Phase(masque) => {
                    st.masque_de_phase = *masque;
                    vec![]
                }
                A::InvocationAnnulee => vec!["CANCEL_SUMMON"],
                A::Depouille(_) => vec!["PLAYER_SKINNED"],
                A::ResultatDeDescente(code) => {
                    if *code != 0 {
                        st.messages_de_champ.push(format!("Impossible de descendre de monture (code {code})."));
                    }
                    vec![]
                }
                A::PositionDuCadavre { x, y, .. } => {
                    st.position_du_cadavre = Some((*x, *y));
                    vec!["CORPSE_POSITION_UPDATE"]
                }
                A::ErreurDArene { erreur, taille } => {
                    let texte = match (erreur, taille) {
                        (0, Some(t)) => format!("Vous n'appartenez pas a une equipe d'arene de cette taille ({}c{}).", t, t),
                        (1, _) => "Vous n'etes pas chef d'une equipe d'arene.".to_string(),
                        (e, _) => format!("Erreur d'arene (code {e})."),
                    };
                    st.messages_de_champ.push(texte);
                    vec![]
                }
                // Prepares par le serveur, sans evenement d'interface : l'unite d'arene detruite n'a pas
                // de jeton connu ici, les cibles en chaine n'ont pas encore d'effet visuel.
                A::PreResurrection(_) | A::UniteDAreneDetruite(_) | A::CiblesEnChaine { .. } => vec![],
                // TSK-950 : animation d'emote d'une unite (les graphes n'ont pas ces animations).
                A::EmoteAnimee { .. } => vec![],
                // Joues par l'hote (`ambiance_serveur`), jamais ici.
                A::Son(_) | A::Musique(_) | A::SonDObjet { .. } | A::LumiereForcee { .. } | A::EmoteTexte { .. } => vec![],
            }
        }
        EvenementFamille::ChampDeBataille(statut) => {
            let (slot, lua) = champ_de_bataille(statut);
            if let Some(case) = st.battlefield_status.get_mut(slot as usize) {
                *case = lua;
            }
            vec!["UPDATE_BATTLEFIELD_STATUS"]
        }
        EvenementFamille::Echange(m) => echange(st, m, nom),
        EvenementFamille::EchangeDetail(d) => {
            let (cases, argent, evt) = if d.is_partner {
                (&mut st.trade.target_items, &mut st.trade.target_money, "TRADE_TARGET_ITEM_CHANGED")
            } else {
                (&mut st.trade.player_items, &mut st.trade.player_money, "TRADE_PLAYER_ITEM_CHANGED")
            };
            *cases = Default::default();
            for item in &d.items {
                if let Some(case) = cases.get_mut(item.trade_slot as usize) {
                    *case = objet_echange(item, objet);
                }
            }
            *argent = d.copper;
            vec![evt, "TRADE_MONEY_CHANGED", "TRADE_UPDATE"]
        }
        // TSK-663 : une reponse qui ne vise pas le joueur inspecte maintenant (cible changee, fenetre
        // fermee) est une reponse perimee : elle ne touche pas la fenetre.
        EvenementFamille::InspectionHonneur(h) if st.inspect.guid != Some(h.guid) => {
            info!("[inspection] honneur perime ignore (reponse pour 0x{:X})", h.guid);
            vec![]
        }
        EvenementFamille::InspectionTalents(t) => {
            if st.inspect.guid.is_some_and(|g| g != t.guid) {
                info!("[inspection] talents perimes ignores (reponse pour 0x{:X})", t.guid);
                return vec![];
            }
            st.inspect.guid = Some(t.guid);
            // Les rangs de la specialisation active sur les onglets de la cible (copies de ceux du joueur).
            if st.inspect.talent_tabs.is_empty() {
                st.inspect.talent_tabs = st.talent_tabs.clone();
            }
            for tab in st.inspect.talent_tabs.iter_mut() {
                for talent in tab.talents.iter_mut() {
                    talent.current_rank = 0;
                }
            }
            if let Some(actifs) = t.talents.get(t.specialisation_active as usize) {
                for (id, rang) in actifs {
                    for tab in st.inspect.talent_tabs.iter_mut() {
                        if let Some(talent) = tab.talents.iter_mut().find(|x| x.id == *id) {
                            talent.current_rank = *rang as u32 + 1;
                        }
                    }
                }
            }
            for (emplacement, entree, _) in &t.objets {
                let (nom, icone, qualite) = objet(*entree).unwrap_or_default();
                if let Some(case) = st.inspect.equipment.get_mut(*emplacement as usize) {
                    *case = Some(quest3d_lua::state::ItemData { id: *entree, name: nom, icon: icone, quality: qualite, count: 1, ..Default::default() });
                }
            }
            vec!["INSPECT_TALENT_READY", "UNIT_INVENTORY_CHANGED"]
        }
        EvenementFamille::InspectionArene(a) if st.inspect.guid != Some(a.player_guid) => {
            info!("[inspection] equipes d'arene perimees ignorees (reponse pour 0x{:X})", a.player_guid);
            vec![]
        }
        EvenementFamille::InspectionHonneur(h) => {
            st.inspect.has_honor_data = true;
            st.inspect.honor.today_hk = h.kills_today;
            st.inspect.honor.today_honor = h.today_honor;
            st.inspect.honor.yesterday_honor = h.yesterday_honor;
            st.inspect.honor.lifetime_hk = h.lifetime_kills;
            vec!["INSPECT_HONOR_UPDATE"]
        }
        EvenementFamille::InspectionArene(a) => {
            if let Some(case) = st.inspect.arena_teams.get_mut(a.slot as usize) {
                let mut equipe = case.take().unwrap_or_default();
                equipe.team_size = [2, 3, 5].get(a.slot as usize).copied().unwrap_or(0);
                equipe.team_rating = a.rating;
                equipe.team_played = a.season_games;
                equipe.team_wins = a.season_wins;
                equipe.player_played = a.member_season_games;
                equipe.player_rating = a.personal_rating;
                *case = Some(equipe);
            }
            vec!["INSPECT_HONOR_UPDATE"]
        }
    }
}

/// L'unite que la fenetre d'inspection regarde (`InspectFrame.unit`), « target » a defaut.
fn unite_inspectee(lua: &Lua) -> String {
    lua.load("return InspectFrame and InspectFrame.unit or 'target'").eval::<String>().unwrap_or_else(|_| "target".into())
}

fn vente(
    i: &AuctionItem,
    joueur: u64,
    objet: &dyn Fn(u32) -> Option<(String, String, u32)>,
    nom: &dyn Fn(u64) -> String,
) -> AuctionItemLua {
    let (libelle, icone, qualite) = objet(i.item_entry)
        .unwrap_or_else(|| (format!("Objet {}", i.item_entry), "Interface\\Icons\\INV_Misc_QuestionMark".into(), 1));
    AuctionItemLua {
        auction_id: i.auction_id,
        item_link: format!("|Hitem:{}:0:0:0:0:0:0:0|h[{libelle}]|h", i.item_entry),
        name: libelle,
        texture: icone,
        count: i.count,
        quality: qualite,
        can_use: true,
        level: 0,
        min_bid: i.start_bid,
        min_increment: i.min_increment,
        buyout_price: i.buyout,
        bid_amount: i.current_bid,
        high_bidder: if i.bidder_guid != 0 { nom(i.bidder_guid) } else { String::new() },
        high_bidder_is_me: i.bidder_guid != 0 && i.bidder_guid == joueur,
        owner_name: nom(i.owner_guid),
        sale_status: 0,
        item_id: i.item_entry,
        has_all_info: true,
        time_left: duree_restante(i.time_left_ms),
    }
}

/// Categories de duree de `GetAuctionItemTimeLeft` (1 court .. 4 tres long).
fn duree_restante(ms: u32) -> u32 {
    match ms / 60_000 {
        0..=29 => 1,
        30..=119 => 2,
        120..=719 => 3,
        _ => 4,
    }
}

fn objet_echange(item: &TradeItem, objet: &dyn Fn(u32) -> Option<(String, String, u32)>) -> Option<TradeItemLua> {
    if item.item_entry == 0 {
        return None;
    }
    let (libelle, icone, qualite) = objet(item.item_entry)
        .unwrap_or_else(|| (format!("Objet {}", item.item_entry), "Interface\\Icons\\INV_Misc_QuestionMark".into(), 1));
    Some(TradeItemLua {
        item_link: format!("|Hitem:{}:0:0:0:0:0:0:0|h[{libelle}]|h", item.item_entry),
        name: libelle,
        texture: icone,
        num_items: item.stack_count.max(1),
        quality: qualite,
        is_usable: true,
        enchantment: None,
        bag: 0,
        slot: 0,
    })
}

/// TSK-940 : les evenements JcJ d'instance dans l'etat Lua, et les evenements FrameXML a tirer.
fn pvp(st: &mut LuaGameState, e: &quest3d_net::world::pvp::EvenementPvp, nom: &dyn Fn(u64) -> String) -> Vec<&'static str> {
    use quest3d_net::world::pvp::EvenementPvp as E;
    let maintenant = quest3d_plateforme::time::SystemTime::now().duration_since(quest3d_plateforme::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
    match e {
        E::EtatsDuMonde { carte, zone, zone_fine, etats } => {
            st.lieu_des_etats = (*carte, *zone, *zone_fine);
            st.etats_du_monde = etats.iter().copied().collect();
            vec!["UPDATE_WORLD_STATES"]
        }
        E::EtatDuMonde { id, valeur } => {
            st.etats_du_monde.insert(*id, *valeur);
            vec!["UPDATE_WORLD_STATES"]
        }
        E::MinuteurUi { heure } => {
            st.minuteur_ui = *heure;
            vec!["WORLD_STATE_UI_TIMER_UPDATE"]
        }
        E::Scores { arene, equipes, termine, lignes } => {
            st.champ_arene = *arene;
            st.equipes_d_arene = equipes.clone();
            st.vainqueur_du_champ = termine.map(u32::from);
            st.scores_de_champ = lignes
                .iter()
                .map(|l| {
                    let (race, classe, jeton) = st
                        .units_by_guid
                        .get(&l.guid)
                        .map(|u| (u.race_name.clone(), u.class_name.clone(), u.class_name.to_ascii_uppercase()))
                        .unwrap_or_default();
                    quest3d_lua::state::ScoreDeChamp {
                        guid: l.guid,
                        nom: nom(l.guid),
                        coups_fatals: l.coups_fatals,
                        kills_honorables: l.kills_honorables,
                        morts: l.morts,
                        honneur: l.honneur_bonus,
                        // Sans le camp dans le paquet, celui de l'unite connue ; sinon l'equipe d'arene.
                        faction: l.equipe.unwrap_or_else(|| {
                            st.units_by_guid.get(&l.guid).map(|u| u32::from(matches!(u.race_id, 1 | 3 | 4 | 7 | 11))).unwrap_or(0)
                        }),
                        race,
                        classe,
                        jeton_de_classe: jeton,
                        degats: l.degats,
                        soins: l.soins,
                        objectifs: l.objectifs.clone(),
                    }
                })
                .collect();
            vec!["UPDATE_BATTLEFIELD_SCORE"]
        }
        E::Positions(v) => {
            st.positions_de_champ = v.clone();
            vec![]
        }
        E::JoueurArrive(guid) => {
            st.messages_de_champ.push(format!("{} has joined the battle.", nom(*guid)));
            vec![]
        }
        E::JoueurParti(guid) => {
            st.messages_de_champ.push(format!("{} has left the battle.", nom(*guid)));
            vec![]
        }
        E::GroupeInscrit(resultat) => {
            let texte = match *resultat {
                -1 => "Your group has joined a battleground queue, but you cannot join because you are not in the same group.",
                -2 => "Your group has joined a battleground queue, but you are already queued for too many battlegrounds.",
                -3 => "Your group has joined a battleground queue, but you cannot queue for a different battleground.",
                -4 => "Your group has joined a battleground queue, but a member is not at the required level.",
                -5 => "Your group has joined a battleground queue, but a member is deserter.",
                -6 => "Your group has joined a battleground queue, but a member is in a different queue.",
                -7 => "Your group has joined the queue for a random battleground, but a member is already queued.",
                -8 => "Your group has joined a battleground queue, but a member is in an arena.",
                _ => "Your group has joined a battleground queue.",
            };
            st.messages_de_champ.push(texte.to_string());
            vec![]
        }
        E::ListeDesChamps { maitre, type_bg, instances, .. } => {
            st.instances_de_champ = instances.clone();
            if let Some(i) = st.battleground_types.iter().position(|b| b.id == *type_bg) {
                st.selected_battleground = i as u32 + 1;
            }
            // TSK-954 : chez un maitre d'arene (type 6, « toutes les arenes »), `JoinBattlefield` devient
            // `CMSG_BATTLEMASTER_JOIN_ARENA` ; un autre maitre de guerre efface ce choix.
            st.maitre_d_arene = (*type_bg == 6).then_some(*maitre);
            // Une liste demandee par l'interface (`RequestBattlegroundInstanceInfo`, GUID de maitre vide)
            // n'ouvre pas la fenetre d'inscription : le client emet `PVPQUEUE_ANYWHERE_SHOW`. Emettre
            // `BATTLEFIELDS_SHOW` ouvrait `BattlefieldFrame` a l'entree en jeu (TSK-1006).
            vec![if *maitre == 0 { "PVPQUEUE_ANYWHERE_SHOW" } else { "BATTLEFIELDS_SHOW" }]
        }
        E::PortRefuse => {
            st.messages_de_champ.push("You cannot join the battleground now.".to_string());
            vec![]
        }
        E::SoigneurDeZone { guid, delai_ms } => {
            st.soigneur_de_zone = Some((*guid, maintenant + f64::from(*delai_ms) / 1000.0));
            vec!["AREA_SPIRIT_HEALER_IN_RANGE"]
        }
        // TSK-1143 : le gardien des ames demande confirmation ; le client ouvre la boite XP_LOSS
        // (`UIParent` sur `CONFIRM_XP_LOSS`), `AcceptXPLoss()` envoie `CMSG_SPIRIT_HEALER_ACTIVATE`.
        // L'interroger comme un gardien de champ de bataille (`CMSG_AREA_SPIRIT_HEALER_QUERY`) relancait le dialogue en boucle.
        E::SoigneurConfirme { guid } => {
            st.soigneur_a_confirmer = Some(*guid);
            vec!["CONFIRM_XP_LOSS"]
        }
        // TSK-954 : duel.
        E::DuelDemande { arbitre, adversaire } => {
            st.duel = Some((*arbitre, *adversaire));
            // Le serveur envoie la demande aux deux joueurs avec le meme defieur : seul le defie voit la fenetre.
            if *adversaire == st.player.guid { vec![] } else { vec!["DUEL_REQUESTED"] }
        }
        E::DuelHorsLimites => vec!["DUEL_OUTOFBOUNDS"],
        E::DuelDansLimites => vec!["DUEL_INBOUNDS"],
        E::DuelTermine(_) => {
            st.duel = None;
            vec!["DUEL_FINISHED"]
        }
        E::DuelVainqueur { fui, vainqueur, perdant } => {
            st.messages_de_champ.push(if *fui {
                format!("{perdant} has fled from {vainqueur} in a duel.")
            } else {
                format!("{vainqueur} has defeated {perdant} in a duel.")
            });
            vec![]
        }
        E::DuelCompteARebours(secondes) => {
            st.messages_de_champ.push(format!("Duel starting in {secondes} seconds."));
            vec![]
        }
        // TSK-984 lot S : credit d'honneur (`COMBAT_HONOR_GAIN` du client d'origine).
        E::CreditPvp { honneur, victime, rang } => {
            let qui = nom(*victime);
            st.messages_de_champ.push(if qui.is_empty() {
                format!("You have been awarded {honneur} honor points.")
            } else {
                format!("{qui} dies, honorable kill Rank: {rang} (Estimated Honor Points: {honneur})")
            });
            vec!["PLAYER_PVP_KILLS_CHANGED"]
        }
        // TSK-954 : equipes d'arene.
        E::AreneResultat { action, equipe, joueur, erreur } => {
            if let Some(texte) = texte_de_resultat_d_arene(*action, equipe, joueur, *erreur) {
                st.messages_de_champ.push(texte);
            }
            vec![]
        }
        E::AreneEquipe(e) => {
            let Some(place) = place_d_arene(e.taille) else { return vec![] };
            let equipe = st.arena_teams[place].get_or_insert_with(Default::default);
            equipe.team_id = e.id;
            equipe.team_name = e.nom.clone();
            equipe.team_size = e.taille;
            equipe.background_color = couleur_argb(e.fond);
            equipe.emblem_style = e.embleme_style;
            equipe.emblem_color = couleur_argb(e.embleme_couleur);
            equipe.border_style = e.bordure_style;
            equipe.border_color = couleur_argb(e.bordure_couleur);
            vec!["ARENA_TEAM_UPDATE"]
        }
        E::AreneEffectif { id, taille, membres } => {
            let Some(place) = place_d_arene(*taille) else { return vec![] };
            let moi = st.player.name.clone();
            let equipe = st.arena_teams[place].get_or_insert_with(Default::default);
            equipe.team_id = *id;
            equipe.team_size = *taille;
            equipe.is_captain = membres.iter().any(|m| m.capitaine && m.nom == moi);
            if let Some(m) = membres.iter().find(|m| m.nom == moi) {
                equipe.player_played = m.semaine_jouees;
                equipe.player_season_played = m.saison_jouees;
                equipe.player_rating = m.cote;
            }
            equipe.members = membres
                .iter()
                .map(|m| quest3d_lua::state::ArenaTeamMemberLua {
                    name: m.nom.clone(),
                    rank: u32::from(!m.capitaine),
                    level: u32::from(m.niveau),
                    class_name: crate::gui_host::nom_de_classe(m.classe).to_string(),
                    online: m.en_ligne,
                    played: m.semaine_jouees,
                    win: m.semaine_gagnees,
                    season_played: m.saison_jouees,
                    season_win: m.saison_gagnees,
                    personal_rating: m.cote,
                })
                .collect();
            vec!["ARENA_TEAM_ROSTER_UPDATE"]
        }
        E::AreneStats { id, cote, semaine_jouees, semaine_gagnees, saison_jouees, saison_gagnees, rang } => {
            let Some(equipe) = st.arena_teams.iter_mut().flatten().find(|t| t.team_id == *id) else { return vec![] };
            equipe.team_rating = *cote;
            equipe.team_played = *semaine_jouees;
            equipe.team_wins = *semaine_gagnees;
            equipe.season_team_played = *saison_jouees;
            equipe.season_team_wins = *saison_gagnees;
            equipe.team_rank = *rang;
            vec!["ARENA_TEAM_UPDATE"]
        }
        E::AreneInvitation { invitant, equipe } => {
            st.invitation_d_arene = Some((invitant.clone(), equipe.clone()));
            vec!["ARENA_TEAM_INVITE_REQUEST"]
        }
        E::AreneEvenement { genre, textes, .. } => {
            let t = |i: usize| textes.get(i).cloned().unwrap_or_default();
            let texte = match *genre {
                3 => format!("{} has joined the arena team {}.", t(0), t(1)),
                4 => format!("{} has left the arena team {}.", t(0), t(1)),
                5 => format!("{} has been removed from the arena team {} by {}.", t(0), t(1), t(2)),
                6 => format!("{} is the captain of the arena team {}.", t(0), t(1)),
                7 => format!("{} has replaced {} as captain of the arena team {}.", t(1), t(0), t(2)),
                8 => format!("{} has disbanded the arena team {}.", t(0), t(1)),
                _ => return vec![],
            };
            st.messages_de_champ.push(texte);
            vec![]
        }
        E::AreneChangementRefuse => {
            st.messages_de_champ.push("You cannot change your arena team while queued for an arena.".to_string());
            vec![]
        }
        // TSK-954 : Joug-d'hiver.
        E::JougInvitationFile { bataille, echauffement } => {
            st.joug.bataille = *bataille;
            st.joug.echauffement = *echauffement;
            vec!["BATTLEFIELD_MGR_QUEUE_INVITE"]
        }
        E::JougReponseFile { bataille, zone, accepte, echauffement, .. } => {
            st.joug.bataille = *bataille;
            st.joug.zone = *zone;
            st.joug.en_file = *accepte;
            st.joug.echauffement = *echauffement;
            vec!["BATTLEFIELD_MGR_QUEUE_REQUEST_RESPONSE"]
        }
        E::JougInvitationEntree { bataille, zone, delai } => {
            st.joug.bataille = *bataille;
            st.joug.zone = *zone;
            st.joug.invitation_entree = Some(*delai);
            vec!["BATTLEFIELD_MGR_ENTRY_INVITE"]
        }
        E::JougEntre { bataille, .. } => {
            st.joug.bataille = *bataille;
            st.joug.entre = true;
            st.joug.en_file = false;
            st.joug.invitation_entree = None;
            vec!["BATTLEFIELD_MGR_ENTERED"]
        }
        E::JougEjectionImminente { bataille, .. } => {
            st.joug.bataille = *bataille;
            vec!["BATTLEFIELD_MGR_EJECT_PENDING"]
        }
        E::JougEjecte { bataille, .. } => {
            st.joug.bataille = *bataille;
            st.joug.entre = false;
            st.joug.en_file = false;
            st.joug.invitation_entree = None;
            vec!["BATTLEFIELD_MGR_EJECTED"]
        }
    }
}

/// TSK-955 : gemmes, jeux d'equipement, barbier, donnees de compte, courrier et posture.
fn service(st: &mut LuaGameState, e: &quest3d_net::world::services::EvenementService, nom: &dyn Fn(u64) -> String) -> Vec<&'static str> {
    use quest3d_lua::state::IntentionService as I;
    use quest3d_net::world::services::EvenementService as E;
    match e {
        E::GemmesSerties { objet, enchantements } => {
            st.gemmes_par_guid.insert(*objet, *enchantements);
            if st.sertissage.as_ref().is_some_and(|o| o.guid == *objet) {
                st.sertissage = None;
                return vec!["SOCKET_INFO_CLOSE"];
            }
            vec![]
        }
        E::JeuxDEquipement(jeux) => {
            st.jeux_d_equipement = jeux
                .iter()
                .map(|j| quest3d_lua::state::JeuDEquipementLua { guid: j.guid, index: j.index, nom: j.nom.clone(), icone: j.icone.clone(), objets: j.objets, entrees: [0; 19] })
                .collect();
            st.jeux_d_equipement.sort_by_key(|j| j.index);
            vec!["EQUIPMENT_SETS_CHANGED"]
        }
        E::JeuDEquipementEnregistre { index, guid } => {
            // Le serveur attribue le guid d'un jeu nouveau ; la liste complete suit a la prochaine connexion.
            if let Some(j) = st.jeux_d_equipement.iter_mut().find(|j| j.index == *index) {
                j.guid = *guid;
            }
            vec!["EQUIPMENT_SETS_CHANGED"]
        }
        E::JeuDEquipementUtilise(resultat) => {
            st.dernier_jeu_utilise = (*resultat == 0, st.dernier_jeu_utilise.1.clone());
            vec!["EQUIPMENT_SWAP_FINISHED"]
        }
        E::BarbierOuvert => {
            st.barbier.ouvert = true;
            st.barbier.choix = st.barbier.actuel;
            vec!["BARBER_SHOP_OPEN"]
        }
        E::BarbierResultat(code) => match *code {
            0 => {
                st.barbier.actuel = st.barbier.choix;
                vec!["BARBER_SHOP_SUCCESS"]
            }
            1 => {
                st.messages_de_champ.push("You don't have enough money.".to_string());
                vec![]
            }
            _ => {
                st.messages_de_champ.push("You must be sitting in a barber chair.".to_string());
                vec![]
            }
        },
        E::HorodatagesDeCompte { masque, .. } => {
            // Les macros de compte (4) et de personnage (5), si le serveur en garde.
            for genre in [4u32, 5] {
                if masque & (1 << genre) != 0 {
                    st.intentions_service.push(I::DemanderDonneesDeCompte(genre));
                }
            }
            vec![]
        }
        E::DonneesDeCompte { genre, texte, .. } => {
            let macros = quest3d_lua::api::services::macros_du_texte(texte);
            match genre {
                4 if !macros.is_empty() || st.macros_de_compte.is_empty() => st.macros_de_compte = macros,
                5 if !macros.is_empty() || st.macros_de_personnage.is_empty() => st.macros_de_personnage = macros,
                _ => return vec![],
            }
            vec!["UPDATE_MACROS"]
        }
        E::DonneesDeCompteEnregistrees(_) => vec![],
        E::CourrierRecu => {
            st.intentions_service.push(I::DemanderProchainCourrier);
            vec![]
        }
        E::ProchainCourrier { courriers, .. } => {
            st.courriers_en_attente = courriers
                .iter()
                .map(|c| match c.genre {
                    2 => "Auction House".to_string(),
                    _ if c.expediteur != 0 => nom(c.expediteur),
                    _ => String::new(),
                })
                .filter(|n| !n.is_empty())
                .collect();
            vec!["UPDATE_PENDING_MAIL"]
        }
        E::Posture(etat) => {
            st.posture = *etat;
            if *etat == 0 && st.barbier.ouvert {
                st.barbier.ouvert = false;
                return vec!["BARBER_SHOP_CLOSE"];
            }
            vec![]
        }
    }
}

/// TSK-1130 : la liste de `TaxiFrame` pour le maitre de vol ouvert : points du camp du joueur sur la carte du
/// point courant, connus (masque du serveur) ; chacun avec son itineraire le plus court en sauts (`TaxiPath.dbc`),
/// dont `TaxiFrame.lua` trace les segments et deduit l'accessibilite (`GetNumRoutes`).
fn noeuds_de_la_carte(st: &LuaGameState, d: &quest3d_net::world::taxi::ShowTaxiNodesData) -> Vec<quest3d_lua::state::TaxiNodeLua> {
    use std::collections::{HashMap, VecDeque};
    let Some(courant) = st.noeuds_de_vol.iter().find(|n| n.id == d.nearest_node) else { return Vec::new() };
    let Some(continent) = st.cartes.iter().find(|c| c.map_id == courant.carte && c.aire == 0) else { return Vec::new() };
    let (l, h) = (continent.gauche - continent.droite, continent.haut - continent.bas);
    let alliance = matches!(st.player.race_id, 1 | 3 | 4 | 7 | 11);
    let utilisables: Vec<&quest3d_lua::state::NoeudDeVol> = st
        .noeuds_de_vol
        .iter()
        .filter(|n| n.carte == courant.carte && (n.id == courant.id || d.is_node_known(n.id)))
        .filter(|n| n.id == courant.id || if alliance { n.monture_alliance != 0 } else { n.monture_horde != 0 })
        .collect();
    // TSK-1187 : `TaxiFrame.lua` ancre chaque bouton au coin BAS gauche de la carte (`SetPoint("CENTER",
    // "TaxiMap", "BOTTOMLEFT", x*w, y*h)`) : y se compte depuis le bas (la carte etait retournee).
    let place = |n: &quest3d_lua::state::NoeudDeVol| ((continent.gauche - n.y) / l, (n.x - continent.bas) / h);
    // Plus court chemin en sauts depuis le point courant, sur les points utilisables.
    let mut precedent: HashMap<u32, u32> = HashMap::new();
    let mut file = VecDeque::from([courant.id]);
    while let Some(a) = file.pop_front() {
        for b in utilisables.iter().map(|n| n.id) {
            if b != courant.id && !precedent.contains_key(&b) && st.prix_des_trajets.contains_key(&(a, b)) {
                precedent.insert(b, a);
                file.push_back(b);
            }
        }
    }
    let par_id: HashMap<u32, &quest3d_lua::state::NoeudDeVol> = utilisables.iter().map(|n| (n.id, *n)).collect();
    utilisables
        .iter()
        .filter_map(|n| {
            let (x, y) = place(n);
            if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) {
                return None;
            }
            let mut routes = Vec::new();
            let mut cout = 0;
            let mut chemin = vec![n.id];
            let mut b = n.id;
            while let Some(&a) = precedent.get(&b) {
                chemin.push(a);
                let (sx, sy) = place(par_id[&a]);
                let (dx, dy) = place(par_id[&b]);
                routes.push((sx, sy, dx, dy));
                cout += st.prix_des_trajets.get(&(a, b)).copied().unwrap_or(0);
                b = a;
            }
            routes.reverse();
            chemin.reverse();
            let genre = if n.id == courant.id { "CURRENT" } else if routes.is_empty() { "DISTANT" } else { "REACHABLE" };
            Some(quest3d_lua::state::TaxiNodeLua { id: n.id, name: n.nom.clone(), x, y, cost: cout, node_type: genre.into(), routes, chemin })
        })
        .collect()
}

/// TSK-1187 : texte du client pour un code de `SMSG_ACTIVATETAXIREPLY` non nul.
fn texte_de_refus_de_vol(code: u32) -> Option<&'static str> {
    Some(match code {
        1 => "UNSPECIFIED TAXI SERVER ERROR",
        2 => "There is no direct path to that destination!",
        3 => "You don't have enough money!",
        4 => "You are too far away from the taxi stand!",
        5 => "There is no taxi vendor nearby!",
        6 => "You haven't reached that taxi node on foot yet!",
        7 => "You are busy and can't use the taxi service now.",
        8 => "You are already mounted! Dismount first.",
        9 => "You can't take a taxi while shapeshifted!",
        10 => "You are moving.",
        11 => "You are already there!",
        12 => "You need to be standing to go anywhere.",
        _ => return None,
    })
}

/// TSK-954 : la case Lua (0..=2) d'une equipe d'arene selon sa taille (2c2, 3c3, 5c5).
fn place_d_arene(taille: u32) -> Option<usize> {
    match taille {
        2 => Some(0),
        3 => Some(1),
        5 => Some(2),
        _ => None,
    }
}

/// TSK-954 : une couleur ARGB serveur en composantes 0..=1.
fn couleur_argb(c: u32) -> (f32, f32, f32) {
    (((c >> 16) & 0xFF) as f32 / 255.0, ((c >> 8) & 0xFF) as f32 / 255.0, (c & 0xFF) as f32 / 255.0)
}

/// TSK-954 : le texte de `SMSG_ARENA_TEAM_COMMAND_RESULT` (`ArenaTeam.h` d'AzerothCore).
fn texte_de_resultat_d_arene(action: u32, equipe: &str, joueur: &str, erreur: u32) -> Option<String> {
    Some(match (action, erreur) {
        (0, 0) => format!("Arena team {equipe} created."),
        (1, 0) => format!("You have invited {joueur} to join the arena team {equipe}."),
        (3, 0) => format!("You have left the arena team {equipe}."),
        (0x0E, 0) => format!("You are the founder of the arena team {equipe}."),
        (_, 0) => return None,
        (_, 1) => "Internal arena team error.".to_string(),
        (_, 2) => "You are already in an arena team of that size.".to_string(),
        (_, 3) => format!("{joueur} is already in an arena team of that size."),
        (_, 4) => "You are already invited to an arena team.".to_string(),
        (_, 5) => format!("{joueur} is already invited to an arena team."),
        (_, 6) => "That arena team name contains invalid characters.".to_string(),
        (_, 7) => format!("An arena team named {equipe} already exists."),
        (_, 8) => "You do not have permission to do that.".to_string(),
        (_, 9) => "You are not in an arena team of that size.".to_string(),
        (_, 0x0A) => format!("{joueur} is not in the arena team {equipe}."),
        (_, 0x0B) => format!("{joueur} not found."),
        (_, 0x0C) => "Arena teams must be of the same faction.".to_string(),
        (_, 0x13) => format!("{joueur} is ignoring you."),
        (_, 0x15) => format!("{joueur} is too low level to join an arena team."),
        (_, 0x16) => format!("{joueur} is too high level to join an arena team."),
        (_, 0x17) => format!("{joueur} cannot join: the arena team is full."),
        (_, 0x1B) => "Arena team not found.".to_string(),
        (_, 0x1E) => "Arena teams are locked.".to_string(),
        (_, e) => format!("Arena team error {e}."),
    })
}

/// Etat d'une file JcJ, et sa case (0-based).
pub fn champ_de_bataille(statut: &BattlefieldStatus) -> (u32, Option<BattlefieldStatusLua>) {
    let type_bg = match statut {
        BattlefieldStatus::WaitQueue { bg_type_id, .. }
        | BattlefieldStatus::WaitJoin { bg_type_id, .. }
        | BattlefieldStatus::InProgress { bg_type_id, .. } => *bg_type_id,
        BattlefieldStatus::None { .. } => 0,
    };
    let (slot, etat, niveaux, instance, rated, attente, restant) = match statut {
        BattlefieldStatus::None { queue_slot } => return (*queue_slot, None),
        BattlefieldStatus::WaitQueue { queue_slot, min_level, max_level, instance_id, is_rated, avg_wait_time_ms, time_in_queue_ms, .. } => {
            (*queue_slot, "queued", (*min_level, *max_level), *instance_id, *is_rated, (*avg_wait_time_ms, *time_in_queue_ms), 0)
        }
        BattlefieldStatus::WaitJoin { queue_slot, min_level, max_level, instance_id, is_rated, time_to_remove_ms, .. } => {
            (*queue_slot, "confirm", (*min_level, *max_level), *instance_id, *is_rated, (0, 0), *time_to_remove_ms)
        }
        BattlefieldStatus::InProgress { queue_slot, min_level, max_level, instance_id, is_rated, .. } => {
            (*queue_slot, "active", (*min_level, *max_level), *instance_id, *is_rated, (0, 0), 0)
        }
    };
    let taille = match statut {
        BattlefieldStatus::WaitQueue { arena_type, .. }
        | BattlefieldStatus::WaitJoin { arena_type, .. }
        | BattlefieldStatus::InProgress { arena_type, .. } => *arena_type as u32,
        BattlefieldStatus::None { .. } => 0,
    };
    (
        slot,
        Some(BattlefieldStatusLua {
            queue_slot: slot,
            status: etat.to_string(),
            map_name: String::new(),
            instance_id: instance,
            min_level: niveaux.0 as u32,
            max_level: niveaux.1 as u32,
            team_size: taille,
            is_registered_match: rated,
            time_waited_ms: attente.1,
            avg_wait_time_ms: attente.0,
            time_to_remove_ms: restant,
            bg_type_id: type_bg,
        }),
    )
}

fn echange(st: &mut LuaGameState, m: &TradeStatusMessage, nom: &dyn Fn(u64) -> String) -> Vec<&'static str> {
    match m.status {
        TradeStatusType::BeginTrade => {
            // Quelqu'un propose un echange : le client montre une fenetre de
            // confirmation (`TRADE_REQUEST`), l'accord part par `BeginTrade`.
            if let Some(g) = m.partner_guid {
                st.trade.partner_guid = Some(g);
                st.trade.partner_name = nom(g);
            }
            vec!["TRADE_REQUEST"]
        }
        TradeStatusType::OpenWindow => {
            let partenaire = (st.trade.partner_guid, st.trade.partner_name.clone());
            st.trade = Default::default();
            st.trade.partner_guid = partenaire.0;
            st.trade.partner_name = partenaire.1;
            st.trade.is_open = true;
            vec!["TRADE_SHOW"]
        }
        TradeStatusType::TradeAccept => {
            st.trade.target_accepted = true;
            vec!["TRADE_ACCEPT_UPDATE"]
        }
        TradeStatusType::Unaccepted => {
            st.trade.player_accepted = false;
            st.trade.target_accepted = false;
            vec!["TRADE_ACCEPT_UPDATE"]
        }
        TradeStatusType::TradeCanceled | TradeStatusType::CloseWindow | TradeStatusType::TradeComplete => {
            st.trade = Default::default();
            vec!["TRADE_CLOSED"]
        }
        _ => vec![],
    }
}

/// Objets et joueurs que la liste d'un evenement cite sans que le cache les connaisse :
/// `(entrees d'objet, GUID de joueur)`.
fn noms_manquants(e: &EvenementFamille, cache: &crate::net_entities::NameCache) -> (Vec<u32>, Vec<u64>) {
    let (mut objets, mut joueurs) = (Vec::new(), Vec::new());
    if let EvenementFamille::HotelListe(_, res) = e {
        for i in &res.items {
            if !cache.items.contains_key(&i.item_entry) && !objets.contains(&i.item_entry) {
                objets.push(i.item_entry);
            }
            for g in [i.owner_guid, i.bidder_guid] {
                if g != 0 && !cache.players.contains_key(&g) && !joueurs.contains(&g) {
                    joueurs.push(g);
                }
            }
        }
    }
    if let EvenementFamille::Pvp(quest3d_net::world::pvp::EvenementPvp::DuelDemande { adversaire, .. }) = e {
        if !cache.players.contains_key(adversaire) {
            joueurs.push(*adversaire);
        }
    }
    if let EvenementFamille::Echange(TradeStatusMessage { status: TradeStatusType::BeginTrade, partner_guid: Some(g) }) = e {
        if !cache.players.contains_key(g) {
            joueurs.push(*g);
        }
    }
    (objets, joueurs)
}

/// Les intentions posees par le Lua, rendues en commandes reseau. La cible
/// courante sert aux actions qui en ont besoin (inspection).
pub fn intentions(
    st: &mut LuaGameState,
    cible: Option<u64>,
    case_reseau: &dyn Fn(u32, u32) -> Option<(u8, u8)>,
    guid_de_la_case: &dyn Fn(u32, u32) -> u64,
) -> Vec<WorldCommand> {
    let mut sortie = Vec::new();

    // Maitre de vol
    if let Some((npc_guid, dest)) = st.pending_take_taxi.take() {
        // TSK-1130 : plusieurs sauts -> `CMSG_ACTIVATETAXIEXPRESS` avec tout le chemin (le serveur ignore un
        // `CMSG_ACTIVATETAXI` sans trajet direct) ; un seul saut -> `CMSG_ACTIVATETAXI`.
        let chemin = st.taxi_nodes.iter().find(|n| n.id == dest).map(|n| n.chemin.clone()).unwrap_or_default();
        if chemin.len() > 2 {
            sortie.push(WorldCommand::ActivateTaxiExpress { npc_guid, path_nodes: chemin });
        } else {
            let source = st.current_taxi_node_id.unwrap_or(0);
            sortie.push(WorldCommand::ActivateTaxi { npc_guid, source_node: source, dest_node: dest });
        }
    }

    // Hotel des ventes
    if let Some(guid) = st.current_auctioneer_guid {
        if let Some((_, auction_id, price)) = st.pending_auction_bid.take() {
            sortie.push(WorldCommand::AuctionPlaceBid { auctioneer_guid: guid, auction_id, price });
        }
        if let Some((_, auction_id)) = st.pending_auction_cancel.take() {
            sortie.push(WorldCommand::AuctionRemoveItem { auctioneer_guid: guid, auction_id });
        }
        if let Some(q) = st.pending_auction_query.take() {
            sortie.push(WorldCommand::AuctionListItems {
                auctioneer_guid: guid,
                list_from: q.page * 50,
                name: q.name,
                min_level: q.min_level,
                max_level: q.max_level,
                slot_id: q.inv_type,
                category: q.class_filter,
                sub_category: q.subclass_filter,
                quality: q.quality_index.max(0) as u32,
                usable: q.is_usable as u8,
                get_all: q.get_all as u8,
                sorts: st
                    .auction_sorts
                    .get("list")
                    .map(|c| c.iter().filter_map(|(col, inv)| Some((quest3d_lua::api::auction::critere_serveur(col)?, *inv))).collect())
                    .unwrap_or_default(),
                filtres: q.filtres_cata,
            });
        }
        if std::mem::take(&mut st.pending_auction_query_owner) {
            // TSK-838 : la page demandee (50 lots), et les encheres perdues par surenchere.
            sortie.push(WorldCommand::AuctionListOwnerItems { auctioneer_guid: guid, list_from: st.auction_page_owner * 50 });
        }
        if std::mem::take(&mut st.pending_auction_query_bidder) {
            sortie.push(WorldCommand::AuctionListBidderItems {
                auctioneer_guid: guid,
                list_from: st.auction_page_bidder * 50,
                outbidded: st.auction_surencheres.clone(),
            });
        }
    }
    // Une mise en vente = une commande par pile ; l'objet est identifie par son GUID complet (celui de la case).
    if let Some(v) = st.pending_auction_sell.take() {
        let item_guid = guid_de_la_case(v.sac, v.emplacement);
        if item_guid != 0 {
            for _ in 0..v.piles {
                sortie.push(WorldCommand::AuctionSellItem {
                    auctioneer_guid: v.hotel,
                    item_guid,
                    count: v.pile,
                    bid: v.mise,
                    buyout: v.rachat,
                    etime: v.minutes,
                });
            }
        }
    }

    // JcJ. `JoinBattlefield` range l'index choisi dans la liste ; le paquet
    // veut le type de champ de bataille, lu dans `battleground_types`.
    if let Some((index, en_groupe)) = st.pending_battlemaster_join.take() {
        let choisi = if index > 0 { index } else { st.selected_battleground };
        let type_bg = st
            .battleground_types
            .get((choisi as usize).saturating_sub(1))
            .map(|b| b.id)
            .unwrap_or(choisi);
        sortie.push(WorldCommand::BattlemasterJoin { guid: 0, bg_type_id: type_bg, instance_id: 0, join_as_group: en_groupe });
    }
    // TSK-999 : sortie d'un champ en cours (`CMSG_LEAVE_BATTLEFIELD`, par le type de la file).
    if let Some(slot) = st.pending_leave_battlefield.take() {
        let type_bg = st.battlefield_status.get(slot.saturating_sub(1) as usize).and_then(|s| s.as_ref()).map(|s| s.bg_type_id).unwrap_or(0);
        sortie.push(WorldCommand::LeaveBattlefield { type_bg });
    }
    if let Some((slot, _, action)) = st.pending_battlefield_port.take() {
        // Le type vient de la file concernee, pas de l'intention (qui porte 0).
        let type_bg = st
            .battlefield_status
            .get(slot.saturating_sub(1) as usize)
            .and_then(|s| s.as_ref())
            .map(|s| s.bg_type_id)
            .unwrap_or(0);
        sortie.push(WorldCommand::BattlefieldPort { arena_type: 0, bg_type_id: type_bg, action });
    }

    // TSK-941 : vehicules.
    for i in std::mem::take(&mut st.intentions_vehicule) {
        use quest3d_lua::state::IntentionVehicule as I;
        use quest3d_net::world::vehicule::OrdreVehicule as O;
        let vehicule = st.vehicule.map(|(g, _)| g).unwrap_or(0);
        sortie.push(WorldCommand::Vehicule(match i {
            I::Sortir => O::Sortir { pilote: st.vehicule_pilote.then_some(vehicule) },
            I::SiegePrecedent => O::SiegePrecedent,
            I::SiegeSuivant => O::SiegeSuivant,
            I::ChangerDeSiege(siege) => O::ChangerDeSiege { vehicule, siege, pilote: st.vehicule_pilote },
            I::Ejecter(guid) => O::Ejecter(guid),
        }));
    }

    // TSK-1000 : requetes et signalements restants.
    if std::mem::take(&mut st.cadavre_a_situer) {
        sortie.push(WorldCommand::CorpseMapPositionQuery);
    }
    let guid_du_nom = |st: &LuaGameState, nom: &str| -> u64 {
        st.groupe.iter().find(|u| u.name.eq_ignore_ascii_case(nom)).map(|u| u.guid)
            .or_else(|| st.amis.iter().find(|a| a.nom.eq_ignore_ascii_case(nom)).map(|a| a.guid))
            .or_else(|| st.canaux.iter().flat_map(|c| c.membres.iter()).find(|(_, n, _)| n.eq_ignore_ascii_case(nom)).map(|(g, _, _)| *g))
            .unwrap_or(0)
    };
    for i in std::mem::take(&mut st.intentions_requete) {
        use quest3d_lua::state::IntentionRequete as I;
        use quest3d_net::world::requetes::Plainte;
        let commande = match i {
            I::PlainteDeChat { auteur, genre, secondes, texte } => WorldCommand::Complain(Plainte::Chat { auteur, langue: 0, genre, canal: 0, secondes, texte }),
            I::PlainteDeCourrier { expediteur, courrier } => WorldCommand::Complain(Plainte::Courrier { expediteur: guid_du_nom(st, &expediteur), courrier }),
            I::SignalerAbsent(guid) => WorldCommand::ReportPvpAfk(guid),
            I::AfficherCanal(canal) => WorldCommand::CanalNomme { opcode: opcodes::CMSG_CHANNEL_DISPLAY_LIST, canal },
            I::SurveillerCanal(canal) => WorldCommand::CanalNomme { opcode: opcodes::CMSG_SET_CHANNEL_WATCH, canal },
            I::CesserDeSurveiller(canal) => WorldCommand::CanalNomme { opcode: opcodes::CMSG_CLEAR_CHANNEL_WATCH, canal },
            I::RefuserInvitationDeCanal(canal) => WorldCommand::CanalNomme { opcode: opcodes::CMSG_DECLINE_CHANNEL_INVITE, canal },
            I::InvitesDeGuilde { niveau_min, niveau_max, rang_min } => WorldCommand::CalendarGuildFilter { niveau_min, niveau_max, rang_min },
            I::InvitesDEquipe(equipe) => WorldCommand::CalendarArenaTeam(equipe),
            I::PlainteDeCalendrier { evenement, guid } => WorldCommand::CalendarComplain { evenement, guid },
            I::ProlongerSauvegarde { carte, difficulte, prolonger } => WorldCommand::SetSavedInstanceExtend { carte, difficulte, prolonger },
            I::Bogue { suggestion, texte } => WorldCommand::Bug { suggestion, texte, categorie: String::new() },
            I::ModeDeReference(actif) => WorldCommand::SetTaxiBenchmarkMode(actif),
            I::AnnulerDeconnexion => WorldCommand::LogoutCancel,
            I::PierreEtResurrection => WorldCommand::HearthAndResurrect,
            I::Desapprendre(competence) => WorldCommand::UnlearnSkill(competence),
            I::RetardSignale(genre) => {
                let (x, y) = st.position_joueur_monde.unwrap_or((0.0, 0.0));
                WorldCommand::GmReportLag { genre, carte: st.map_id_joueur, position: (x, y, 0.0) }
            }
            I::AutoResurrection => WorldCommand::SelfRes,
            I::AnnulerEnchantementTemporaire(emplacement) => WorldCommand::CancelTempEnchantment(emplacement),
            I::RetirerGlyphe(emplacement) => WorldCommand::RemoveGlyph(emplacement),
            I::RenvoyerLaMascotte => {
                if st.mascotte_guid == 0 {
                    continue;
                }
                WorldCommand::DismissCritter(st.mascotte_guid)
            }
        };
        sortie.push(commande);
    }

    // TSK-940 : scores, minuteur, gardien de zone.
    for i in std::mem::take(&mut st.intentions_pvp) {
        use quest3d_lua::state::IntentionPvp as I;
        use quest3d_net::world::pvp::OrdrePvp as O;
        let ordre = match i {
            // TSK-999 : etat des files, hors des ordres JcJ.
            I::StatistiquesDeFile => {
                sortie.push(WorldCommand::PvpQueueStatsRequest);
                continue;
            }
            I::DemanderScores => O::DemanderScores,
            I::DemanderMinuteurUi => O::DemanderMinuteurUi,
            I::SoigneurDemander(g) => O::SoigneurDemander(g),
            I::SoigneurRejoindre(g) => O::SoigneurRejoindre(g),
            // TSK-954 : le duel se repond par le guid de l'arbitre ; sans duel propose, rien.
            I::AccepterDuel => match st.duel {
                Some((arbitre, _)) => O::AccepterDuel(arbitre),
                None => continue,
            },
            I::RefuserDuel => match st.duel.take() {
                Some((arbitre, _)) => O::RefuserDuel(arbitre),
                None => continue,
            },
            I::AreneDemanderEquipe(id) => O::AreneDemanderEquipe(id),
            I::AreneDemanderEffectif(id) => O::AreneDemanderEffectif(id),
            I::AreneInviter { id, nom } => O::AreneInviter { id, nom },
            I::AreneAccepter => O::AreneAccepter,
            I::AreneRefuser => O::AreneRefuser,
            I::AreneQuitter(id) => O::AreneQuitter(id),
            I::AreneExclure { id, nom } => O::AreneExclure { id, nom },
            I::AreneDissoudre(id) => O::AreneDissoudre(id),
            I::AreneChef { id, nom } => O::AreneChef { id, nom },
            I::RejoindreArene { emplacement, en_groupe, cotee } => match st.maitre_d_arene {
                Some(maitre) => O::RejoindreArene { maitre, emplacement, en_groupe, cotee },
                None => continue,
            },
            I::JougReponseFile(accepte) => O::JougReponseFile { bataille: st.joug.bataille, accepte },
            I::JougReponseEntree(accepte) => O::JougReponseEntree { bataille: st.joug.bataille, accepte },
            I::JougDemanderFile => O::JougDemanderFile(st.joug.bataille.max(1)),
            I::JougSortir => O::JougSortir(st.joug.bataille.max(1)),
            I::ListeDesChamps(type_bg) => O::ListeDesChamps(type_bg),
            I::SaluerLeMaitreDeGuerre(guid) => O::SaluerLeMaitreDeGuerre(guid),
        };
        sortie.push(WorldCommand::Pvp(ordre));
    }

    // TSK-955 : services.
    let maintenant = quest3d_plateforme::time::SystemTime::now().duration_since(quest3d_plateforme::time::UNIX_EPOCH).map(|d| d.as_secs() as u32).unwrap_or(0);
    for i in std::mem::take(&mut st.intentions_service) {
        use quest3d_lua::state::IntentionService as I;
        use quest3d_net::world::services::{JeuDEquipement, OrdreService as O};
        let ordre = match i {
            I::SertirGemmes { objet, gemmes } => O::SertirGemmes { objet, gemmes },
            I::EnregistrerJeu(j) => O::EnregistrerJeuDEquipement(JeuDEquipement { guid: j.guid, index: j.index, nom: j.nom, icone: j.icone, objets: j.objets }),
            I::UtiliserJeu(j) => {
                st.dernier_jeu_utilise = (false, j.nom.clone());
                let objets = (0..19)
                    .map(|k| {
                        let guid = j.objets[k];
                        if guid <= 1 {
                            return (guid, 0xFF, 0xFF);
                        }
                        if st.guids_equipes[k] == guid {
                            return (guid, 0xFF, k as u8);
                        }
                        match st.guids_de_sac.iter().find(|(_, g)| **g == guid).map(|(p, _)| *p) {
                            Some((0, case)) => (guid, 0xFF, 23 + case.saturating_sub(1) as u8),
                            Some((sac, case)) => (guid, 19 + sac.saturating_sub(1) as u8, case.saturating_sub(1) as u8),
                            None => (guid, 0xFF, 0xFF),
                        }
                    })
                    .collect();
                O::UtiliserJeuDEquipement(objets)
            }
            I::SupprimerJeu(guid) => O::SupprimerJeuDEquipement(guid),
            I::Coiffer { coiffure, couleur, pilosite, peau } => O::Coiffer { coiffure, couleur, pilosite, peau },
            I::Posture(etat) => O::Posture(etat),
            I::BasculerHeaume => O::BasculerHeaume,
            I::BasculerCape => O::BasculerCape,
            I::Fourreau(etat) => O::Fourreau(etat),
            I::Reparer { objet, banque_de_guilde } => O::Reparer { marchand: st.marchand_guid, objet, banque_de_guilde },
            I::BasculerJcJ(v) => O::BasculerJcJ(v),
            I::EnregistrerMacros => {
                st.macros_a_ecrire = true;
                sortie.push(WorldCommand::Service(O::EnvoyerDonneesDeCompte { genre: 4, heure: maintenant, texte: quest3d_lua::api::services::texte_des_macros(&st.macros_de_compte) }));
                O::EnvoyerDonneesDeCompte { genre: 5, heure: maintenant, texte: quest3d_lua::api::services::texte_des_macros(&st.macros_de_personnage) }
            }
            I::DemanderDonneesDeCompte(genre) => O::DemanderDonneesDeCompte(genre),
            I::DemanderProchainCourrier => O::DemanderProchainCourrier,
        };
        sortie.push(WorldCommand::Service(ordre));
    }

    // Echange
    if let Some(guid) = st.pending_initiate_trade.take() {
        sortie.push(WorldCommand::InitiateTrade(guid));
    }
    if std::mem::take(&mut st.pending_begin_trade) {
        sortie.push(WorldCommand::BeginTrade);
    }
    if std::mem::take(&mut st.pending_accept_trade) {
        sortie.push(WorldCommand::AcceptTrade);
    }
    if std::mem::take(&mut st.pending_unaccept_trade) {
        sortie.push(WorldCommand::UnacceptTrade);
    }
    if std::mem::take(&mut st.pending_cancel_trade) {
        sortie.push(WorldCommand::CancelTrade);
    }
    if let Some((case, sac, emplacement)) = st.pending_set_trade_item.take() {
        if let Some((bag, slot)) = case_reseau(sac as u32, emplacement as u32) {
            sortie.push(WorldCommand::SetTradeItem { trade_slot: case, bag, slot });
        }
    }
    if let Some(case) = st.pending_clear_trade_item.take() {
        sortie.push(WorldCommand::ClearTradeItem(case));
    }
    if let Some(or) = st.pending_set_trade_gold.take() {
        sortie.push(WorldCommand::SetTradeGold(or));
    }

    // Inspection : l'unite demandee est la cible (seul cas du FrameXML).
    if st.pending_inspect.take().is_some() {
        if let Some(guid) = cible {
            st.inspect.guid = Some(guid);
            sortie.push(WorldCommand::Inspect(guid));
        }
    }
    if std::mem::take(&mut st.pending_request_inspect_honor) {
        if let Some(guid) = st.inspect.guid.or(cible) {
            st.inspect.guid = Some(guid);
            sortie.push(WorldCommand::InspectHonorStats(guid));
            sortie.push(WorldCommand::InspectArenaTeams(guid));
        }
    }
    if std::mem::take(&mut st.pending_clear_inspect) {
        st.inspect = Default::default();
    }
    sortie
}

fn nom_de_commande(c: &WorldCommand) -> String {
    match c {
        WorldCommand::BattlemasterJoin { bg_type_id, join_as_group, .. } => format!("BattlemasterJoin type={bg_type_id} groupe={join_as_group}"),
        WorldCommand::BattlefieldPort { bg_type_id, action, .. } => format!("BattlefieldPort type={bg_type_id} action={action}"),
        WorldCommand::InitiateTrade(g) => format!("InitiateTrade 0x{g:X}"),
        WorldCommand::Inspect(g) => format!("Inspect 0x{g:X}"),
        WorldCommand::ActivateTaxi { dest_node, .. } => format!("ActivateTaxi -> {dest_node}"),
        WorldCommand::AuctionListItems { name, .. } => format!("AuctionListItems {name:?}"),
        _ => "autre".into(),
    }
}

/// Le systeme : intentions vers le reseau, evenements vers le Lua.
#[allow(clippy::too_many_arguments)]
pub fn sync_familles_reseau_system(
    mut evenements: ResMut<EvenementsDesFamilles>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    world_conn: Option<Res<crate::net_movement::WorldConnection>>,
    name_cache: Res<crate::net_entities::NameCache>,
    icon_cache: Res<crate::icon_cache::IconCache>,
    cible: Res<crate::combat_target::CurrentTarget>,
    player_stats: Res<crate::net_entities::PlayerStats>,
    avatar: Query<&Transform, With<crate::camera_follow::Avatar>>,
    distants: Query<(&crate::net_entities::RemoteEntity, &Transform)>,
    champs: Option<Res<ChampsDeBataille>>,
    ui_etats: Option<Res<InterfaceDesEtatsDuMonde>>,
    mut chat_log: Option<ResMut<crate::chat_ui::ChatLog>>,
    vehicules: Option<Res<crate::vehicules::TablesDeVehicules>>,
    mut liste_posee: Local<bool>,
    mut en_attente_de_noms: Local<Vec<(EvenementFamille, u32)>>,
    mut joueurs_demandes: Local<std::collections::HashSet<u64>>,
) {
    let Some(runtime) = lua_runtime else {
        evenements.0.clear();
        return;
    };
    let Ok(engine) = runtime.0.read() else { return };

    // La liste par defaut de `LuaGameState` est une fixture ecrite a la main
    // (noms et descriptions inventes) : celle du client la remplace, une fois.
    if !*liste_posee {
        if let Some(champs) = champs.as_ref().filter(|c| !c.0.is_empty()) {
            engine.state.write().battleground_types = champs.0.clone();
            *liste_posee = true;
        }
        // TSK-940 : l'interface des etats du monde, une fois.
        if let Some(ui) = ui_etats.as_ref().filter(|u| !u.0.is_empty()) {
            let mut st = engine.state.write();
            if st.ui_etats_du_monde.is_empty() {
                st.ui_etats_du_monde = ui.0.clone();
            }
        }
    }
    // TSK-940 : messages systeme du champ de bataille.
    {
        let messages = std::mem::take(&mut engine.state.write().messages_de_champ);
        if let Some(chat) = chat_log.as_deref_mut() {
            for m in messages {
                chat.push_system(&m);
            }
        }
    }

    // TSK-838 : `CloseAuctionHouse()` ferme la fenetre comme le client.
    if std::mem::take(&mut engine.state.write().hotel_a_fermer) {
        let _ = engine.lua.load("if AuctionFrame and AuctionFrame:IsShown() then HideUIPanel(AuctionFrame) end").exec();
        let _ = engine.fire_event("AUCTION_HOUSE_CLOSED", &[]);
    }
    // L'hotel se ferme quand on s'eloigne du commissaire-priseur (le client d'origine envoie `AUCTION_HOUSE_CLOSED`).
    let hotel = engine.state.read().current_auctioneer_guid;
    if let (Some(guid), Ok(moi)) = (hotel, avatar.single()) {
        let loin = distants.iter().find(|(r, _)| r.guid == guid).is_some_and(|(_, t)| t.translation.distance(moi.translation) > 20.0);
        if loin {
            engine.state.write().current_auctioneer_guid = None;
            let _ = engine.lua.load("if AuctionFrame and AuctionFrame:IsShown() then HideUIPanel(AuctionFrame) end").exec();
            let _ = engine.fire_event("AUCTION_HOUSE_CLOSED", &[]);
            info!("[familles_reseau] hotel des ventes ferme : trop loin du commissaire-priseur");
        }
    }

    // TSK-954 : loin du maitre d'arene, `JoinBattlefield` redevient une inscription de champ de bataille.
    let maitre = engine.state.read().maitre_d_arene;
    if let (Some(guid), Ok(moi)) = (maitre, avatar.single()) {
        let loin = distants.iter().find(|(r, _)| r.guid == guid).is_some_and(|(_, t)| t.translation.distance(moi.translation) > 20.0);
        if loin {
            engine.state.write().maitre_d_arene = None;
        }
    }

    let commandes = {
        let mut st = engine.state.write();
        // Copies pour l'ecran de vente : prix marchand et taille de pile, connus du seul cache de noms.
        if st.item_prix_vente.len() != name_cache.item_sell_price.len() {
            st.item_prix_vente = name_cache.item_sell_price.clone();
        }
        if st.item_pile.len() != name_cache.item_stackable.len() {
            st.item_pile = name_cache.item_stackable.clone();
        }
        intentions(
            &mut st,
            cible.0,
            &|b, s| crate::gui_host::lua_bag_slot_to_network(b, s),
            &|b, s| crate::gui_bridge::guid_de_la_case(&player_stats, &name_cache, b, s),
        )
    };
    // TSK-664 : la case du joueur (remplie par `ClickTradeButton`) se redessine, comme dans le client.
    for c in &commandes {
        if let WorldCommand::SetTradeItem { trade_slot, .. } = c {
            let args = LuaMultiValue::from_vec(vec![LuaValue::Integer(*trade_slot as quest3d_lua::mlua::Integer + 1)]);
            if let Err(e) = engine.fire_event_with_values("TRADE_PLAYER_ITEM_CHANGED", args) {
                warn!("[familles_reseau] TRADE_PLAYER_ITEM_CHANGED en echec : {e}");
            }
        }
    }
    if !commandes.is_empty() {
        if let Some(conn) = world_conn.as_ref() {
            for c in commandes {
                info!("[familles_reseau] commande envoyee : {}", nom_de_commande(&c));
                conn.send(c);
            }
        }
    }

    // Une liste de ventes dont des objets ou des vendeurs ne sont pas encore nommes attend leurs reponses
    // (une centaine d'images au plus) : sans cela le FrameXML affiche « Objet N » et des GUID.
    let mut a_traiter: Vec<EvenementFamille> = Vec::new();
    let mut nouveaux: Vec<EvenementFamille> = std::mem::take(&mut evenements.0);
    // Les evenements deja en attente reviennent d'abord, sans doublon avec les nouveaux de meme liste.
    let attendus: Vec<(EvenementFamille, u32)> = std::mem::take(&mut *en_attente_de_noms);
    for (e, essais) in attendus {
        if let EvenementFamille::HotelListe(l, _) = &e {
            if nouveaux.iter().any(|n| matches!(n, EvenementFamille::HotelListe(l2, _) if l2 == l)) {
                continue;
            }
        }
        let manque = noms_manquants(&e, &name_cache);
        if manque.0.is_empty() && manque.1.is_empty() || essais == 0 {
            a_traiter.push(e);
        } else {
            en_attente_de_noms.push((e, essais - 1));
        }
    }
    for e in nouveaux.drain(..) {
        let mut manque = noms_manquants(&e, &name_cache);
        // Un joueur deja demande et toujours inconnu n'existe plus (personnage supprime) : on ne l'attend pas
        // et on ne le redemande pas, il s'affiche « Unknown » comme dans le client.
        manque.1.retain(|g| joueurs_demandes.insert(*g));
        let a_demander = manque.1.clone();
        if manque.0.is_empty() && manque.1.is_empty() {
            a_traiter.push(e);
            continue;
        }
        if let Some(conn) = world_conn.as_ref() {
            for entree in &manque.0 {
                conn.send(WorldCommand::QueryItem { entry: *entree, guid: 0 });
            }
            for guid in &a_demander {
                conn.send(WorldCommand::QueryPlayerName(*guid));
            }
        }
        en_attente_de_noms.push((e, 120));
    }
    if a_traiter.is_empty() && en_attente_de_noms.is_empty() {
        return;
    }
    let objet = |entree: u32| {
        name_cache.items.get(&entree).map(|i| {
            let icone = icon_cache
                .get_item_icon_name(i.display_id)
                .map(|n| format!("Interface\\Icons\\{n}"))
                .unwrap_or_else(|| "Interface\\Icons\\INV_Misc_QuestionMark".into());
            (i.name.clone(), icone, i.quality as u32)
        })
    };
    let nom = |guid: u64| name_cache.players.get(&guid).cloned().unwrap_or_else(|| "Unknown".to_string());
    for evenement in a_traiter {
        // TSK-700 : `blockTrades` : la proposition est refusee sans fenetre.
        if let EvenementFamille::Echange(TradeStatusMessage { status: TradeStatusType::BeginTrade, .. }) = &evenement {
            let refus = crate::cvars_moteur::refus_d_echange(crate::cvars_moteur::cvar_vraie(&engine.lua, "blockTrades"));
            if !refus.is_empty() {
                info!("[familles_reseau] blockTrades : proposition d'echange refusee");
                if let Some(conn) = world_conn.as_ref() {
                    for c in refus {
                        conn.send(c);
                    }
                }
                continue;
            }
        }
        // TSK-941 : les sieges et l'indicateur du vehicule (DBC du client) avant l'evenement.
        if let EvenementFamille::Vehicule(quest3d_net::world::vehicule::EvenementVehicule::Donnees { id, .. }) = &evenement {
            if *id != 0 {
                let (sieges, indicateur) = vehicules.as_ref().map(|t| t.sieges_de(*id)).unwrap_or_default();
                let mut st = engine.state.write();
                st.vehicule_sieges = sieges;
                st.vehicule_indicateur = indicateur;
                // Pilote ou non : `SMSG_CLIENT_CONTROL_UPDATE` pour le GUID du vehicule le dit (TSK-943).
            }
        }
        let a_tirer = {
            let mut st = engine.state.write();
            appliquer(&mut st, &evenement, &objet, &nom)
        };
        // TSK-955 : les entrees d'objet des jeux d'equipement, d'apres les exemplaires connus.
        if matches!(evenement, EvenementFamille::Service(quest3d_net::world::services::EvenementService::JeuxDEquipement(..))) {
            let mut st = engine.state.write();
            for jeu in st.jeux_d_equipement.iter_mut() {
                for k in 0..19 {
                    let guid = jeu.objets[k];
                    if guid > 1 {
                        jeu.entrees[k] = name_cache.item_guid_to_entry.get(&guid).or_else(|| name_cache.item_guid_to_entry.get(&(guid & 0xFFFF_FFFF))).copied().unwrap_or(0);
                    }
                }
            }
        }
        // Niveau requis des objets d'une liste : il vient de la reponse d'objet, deja arrivee (la liste l'a attendue).
        if matches!(evenement, EvenementFamille::HotelListe(..)) {
            let mut st = engine.state.write();
            let st = &mut *st;
            for (liste, tri) in [("list", &mut st.auction_items), ("owner", &mut st.auction_owner_items), ("bidder", &mut st.auction_bidder_items)] {
                for ligne in tri.iter_mut() {
                    ligne.level = name_cache.items.get(&ligne.item_id).and_then(|i| i.required_level).unwrap_or(0);
                }
                // Le tri par niveau a besoin de ces niveaux : il est rejoue maintenant.
                let criteres = st.auction_sorts.get(liste).cloned().unwrap_or_default();
                quest3d_lua::api::auction::trier_ventes(tri, &criteres);
            }
        }
        for nom_evt in a_tirer {
            // TSK-664 : une case par evenement (`TradeFrame_UpdatePlayerItem(arg1)` du FrameXML) ; le
            // paquet etendu porte les 7 cases.
            if matches!(nom_evt, "TRADE_PLAYER_ITEM_CHANGED" | "TRADE_TARGET_ITEM_CHANGED") {
                for case in 1..=7 as quest3d_lua::mlua::Integer {
                    if let Err(e) = engine.fire_event_with_values(nom_evt, LuaMultiValue::from_vec(vec![LuaValue::Integer(case)])) {
                        warn!("[familles_reseau] {nom_evt} en echec : {e}");
                    }
                }
                continue;
            }
            let args = match (&evenement, nom_evt) {
                // TSK-941 : unite, puis pour l'entree : cadre de vehicule, siege pilote, indicateur.
                (EvenementFamille::Vehicule(_), "UNIT_ENTERED_VEHICLE") => {
                    let s = engine.state.read();
                    LuaMultiValue::from_vec(vec![
                        LuaValue::String(engine.lua.create_string("player").unwrap()),
                        LuaValue::Boolean(true),
                        LuaValue::Boolean(s.vehicule_pilote),
                        LuaValue::Integer(s.vehicule_indicateur.0 as quest3d_lua::mlua::Integer),
                    ])
                }
                // TSK-821 : texte localise du client, repli anglais si la chaine globale manque.
                (EvenementFamille::Joueur(quest3d_net::world::joueur::EvenementJoueur::CadavreHorsDInstance), "UI_ERROR_MESSAGE") => {
                    let texte = engine
                        .lua
                        .globals()
                        .get::<Option<String>>("ERR_CORPSE_IS_NOT_IN_INSTANCE")
                        .ok()
                        .flatten()
                        .unwrap_or_else(|| "Your corpse is not in that instance".into());
                    LuaMultiValue::from_vec(vec![LuaValue::String(engine.lua.create_string(&texte).unwrap())])
                }
                (EvenementFamille::Vehicule(_), "UNIT_ENTERING_VEHICLE" | "UNIT_EXITING_VEHICLE" | "UNIT_EXITED_VEHICLE") => {
                    LuaMultiValue::from_vec(vec![LuaValue::String(engine.lua.create_string("player").unwrap())])
                }
                // TSK-952 : runes (indice, utilisable), combo et menace (jeton de l'unite).
                (EvenementFamille::Classe(_), "RUNE_POWER_UPDATE" | "RUNE_TYPE_UPDATE") => {
                    let mut s = engine.state.write();
                    let (index, prete) = if s.runes_a_annoncer.is_empty() { (0, true) } else { s.runes_a_annoncer.remove(0) };
                    if nom_evt == "RUNE_TYPE_UPDATE" {
                        LuaMultiValue::from_vec(vec![LuaValue::Integer(index as quest3d_lua::mlua::Integer + 1)])
                    } else {
                        LuaMultiValue::from_vec(vec![LuaValue::Integer(index as quest3d_lua::mlua::Integer + 1), LuaValue::Boolean(prete)])
                    }
                }
                (EvenementFamille::Classe(_), "UNIT_COMBO_POINTS" | "UNIT_THREAT_SITUATION_UPDATE") => {
                    LuaMultiValue::from_vec(vec![LuaValue::String(engine.lua.create_string("player").unwrap())])
                }
                (EvenementFamille::Classe(quest3d_net::world::classes::EvenementDeClasse::Menace { unite, .. } | quest3d_net::world::classes::EvenementDeClasse::MenaceEffacee(unite) | quest3d_net::world::classes::EvenementDeClasse::MenaceRetiree { unite, .. }), "UNIT_THREAT_LIST_UPDATE") => {
                    let s = engine.state.read();
                    let jeton = if s.target.as_ref().is_some_and(|t| t.guid == *unite) {
                        "target".to_string()
                    } else if s.focus.as_ref().is_some_and(|t| t.guid == *unite) {
                        "focus".to_string()
                    } else if let Some(i) = s.rencontre.iter().position(|(g, _)| g == unite) {
                        format!("boss{}", i + 1)
                    } else {
                        "none".to_string()
                    };
                    LuaMultiValue::from_vec(vec![LuaValue::String(engine.lua.create_string(&jeton).unwrap())])
                }
                // TSK-1052 : `InspectPaperDollItemSlotButton_OnEvent` ne met une case a jour que si
                // `arg1 == InspectFrame.unit` ; sans argument, les cases restaient vides.
                (EvenementFamille::InspectionTalents(_), "UNIT_INVENTORY_CHANGED") => {
                    let unite = unite_inspectee(&engine.lua);
                    LuaMultiValue::from_vec(vec![LuaValue::String(engine.lua.create_string(&unite).unwrap())])
                }
                // TSK-955 : EQUIPMENT_SWAP_FINISHED(reussi, nom du jeu).
                (EvenementFamille::Service(_), "EQUIPMENT_SWAP_FINISHED") => {
                    let s = engine.state.read();
                    LuaMultiValue::from_vec(vec![LuaValue::Boolean(s.dernier_jeu_utilise.0), LuaValue::String(engine.lua.create_string(&s.dernier_jeu_utilise.1).unwrap())])
                }
                // TSK-954 : duel (nom du defieur), invitation d'arene (invitant, equipe), Joug-d'hiver.
                (EvenementFamille::Pvp(quest3d_net::world::pvp::EvenementPvp::DuelDemande { adversaire, .. }), "DUEL_REQUESTED") => {
                    LuaMultiValue::from_vec(vec![LuaValue::String(engine.lua.create_string(nom(*adversaire)).unwrap())])
                }
                (EvenementFamille::Pvp(quest3d_net::world::pvp::EvenementPvp::AreneInvitation { invitant, equipe }), "ARENA_TEAM_INVITE_REQUEST") => {
                    LuaMultiValue::from_vec(vec![
                        LuaValue::String(engine.lua.create_string(invitant).unwrap()),
                        LuaValue::String(engine.lua.create_string(equipe).unwrap()),
                    ])
                }
                (EvenementFamille::Pvp(quest3d_net::world::pvp::EvenementPvp::JougInvitationFile { bataille, echauffement }), _) => {
                    LuaMultiValue::from_vec(vec![LuaValue::Integer(*bataille as quest3d_lua::mlua::Integer), LuaValue::Boolean(*echauffement)])
                }
                // battleID, accepted, warmup, inArea, loggingIn (`BattlefieldFrame.lua`).
                (EvenementFamille::Pvp(quest3d_net::world::pvp::EvenementPvp::JougReponseFile { bataille, accepte, connexion, echauffement, .. }), _) => {
                    LuaMultiValue::from_vec(vec![
                        LuaValue::Integer(*bataille as quest3d_lua::mlua::Integer),
                        LuaValue::Boolean(*accepte),
                        LuaValue::Boolean(*echauffement),
                        LuaValue::Boolean(false),
                        LuaValue::Boolean(*connexion),
                    ])
                }
                (EvenementFamille::Pvp(quest3d_net::world::pvp::EvenementPvp::JougInvitationEntree { bataille, .. } | quest3d_net::world::pvp::EvenementPvp::JougEntre { bataille, .. }), _) => {
                    LuaMultiValue::from_vec(vec![LuaValue::Integer(*bataille as quest3d_lua::mlua::Integer)])
                }
                (EvenementFamille::Pvp(quest3d_net::world::pvp::EvenementPvp::JougEjectionImminente { bataille, distant }), _) => {
                    LuaMultiValue::from_vec(vec![LuaValue::Integer(*bataille as quest3d_lua::mlua::Integer), LuaValue::Boolean(*distant)])
                }
                // battleID, playerExited, relocated, battleActive, lowLevel.
                (EvenementFamille::Pvp(quest3d_net::world::pvp::EvenementPvp::JougEjecte { bataille, raison, relocalise }), _) => {
                    LuaMultiValue::from_vec(vec![
                        LuaValue::Integer(*bataille as quest3d_lua::mlua::Integer),
                        LuaValue::Boolean(*raison == 1),
                        LuaValue::Boolean(*relocalise),
                        LuaValue::Boolean(true),
                        LuaValue::Boolean(*raison == 2),
                    ])
                }
                // TSK-950 : arguments de `ChatFrame_MessageEventHandler` pour les canaux.
                (EvenementFamille::Canal(e), nom_evt) => {
                    let s = engine.state.read();
                    arguments_de_canal(&engine.lua, &s, e, nom_evt, &nom)
                }
                // TSK-942 : 1 quand l'esprit est deja libere (le cadavre ne peut plus etre repris).
                (EvenementFamille::Ambiance(quest3d_net::world::ambiance::EvenementAmbiance::Depouille(libere)), "PLAYER_SKINNED") => {
                    LuaMultiValue::from_vec(vec![LuaValue::Integer(*libere as quest3d_lua::mlua::Integer)])
                }
                // TSK-1000 : roles choisis (nom, tank, soigneur, degats) et outil donjon ouvert sur un donjon.
                (EvenementFamille::Requete(quest3d_net::world::requetes::EvenementRequete::RoleChoisi { guid, roles, .. }), "LFG_ROLE_CHECK_ROLE_CHOSEN") => {
                    LuaMultiValue::from_vec(vec![
                        LuaValue::String(engine.lua.create_string(nom(*guid)).unwrap()),
                        LuaValue::Boolean(roles & 2 != 0),
                        LuaValue::Boolean(roles & 4 != 0),
                        LuaValue::Boolean(roles & 8 != 0),
                    ])
                }
                (EvenementFamille::Requete(quest3d_net::world::requetes::EvenementRequete::OuvrirOutilDonjon(donjon)), "LFG_OPEN_FROM_GOSSIP") => {
                    LuaMultiValue::from_vec(vec![LuaValue::Integer(*donjon as quest3d_lua::mlua::Integer)])
                }
                // TSK-679 : START (nom, valeur, max, echelle, pause, libelle) ; STOP (nom) ; PAUSE (pause) :
                // `MirrorTimerFrame_OnEvent` compare `arg1` au nom avant de lire la pause, et sa
                // jauge suit `GetMirrorTimerProgress`, figee pendant la pause.
                (EvenementFamille::Minuterie(m), _) => {
                    use quest3d_net::world::mirror_timer::MirrorTimerEvent as M;
                    let s = engine.state.read();
                    match *m {
                        M::Start { timer, .. } => quest3d_lua::api::minuteries::arguments_de_depart(&engine.lua, &s, timer).unwrap_or_default(),
                        M::Pause { paused, .. } => LuaMultiValue::from_vec(vec![LuaValue::Integer(paused as quest3d_lua::mlua::Integer)]),
                        M::Stop { timer } => {
                            let nom_minuterie = quest3d_lua::api::minuteries::NOMS.get(timer as usize).copied().unwrap_or("UNKNOWN");
                            LuaMultiValue::from_vec(vec![LuaValue::String(engine.lua.create_string(nom_minuterie).unwrap())])
                        }
                    }
                }
                (EvenementFamille::Echange(_), "TRADE_REQUEST") => {
                    let partenaire = engine.state.read().trade.partner_name.clone();
                    LuaMultiValue::from_vec(vec![LuaValue::String(engine.lua.create_string(&partenaire).unwrap())])
                }
                (_, "TRADE_ACCEPT_UPDATE") => {
                    let s = engine.state.read();
                    LuaMultiValue::from_vec(vec![
                        LuaValue::Integer(s.trade.player_accepted as quest3d_lua::mlua::Integer),
                        LuaValue::Integer(s.trade.target_accepted as quest3d_lua::mlua::Integer),
                    ])
                }
                _ => LuaMultiValue::new(),
            };
            if let Err(e) = engine.fire_event_with_values(nom_evt, args) {
                warn!("[familles_reseau] {nom_evt} en echec : {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sans_objet(_: u32) -> Option<(String, String, u32)> {
        None
    }
    fn nom(_: u64) -> String {
        "Locki".into()
    }

    /// TSK-1000 : verrou de raid ajoute puis retire, invitations de masse ajoutees a l'evenement
    /// ouvert, or retirable, deconnexion annulee ; les intentions partent en commandes.
    #[test]
    fn les_requetes_restantes_s_appliquent_et_partent() {
        use quest3d_lua::state::{EvenementOuvertLua, IntentionRequete as I};
        use quest3d_net::world::requetes::EvenementRequete as R;
        let mut st = LuaGameState {
            current_time: 10.0,
            ..Default::default()
        };
        assert_eq!(appliquer(&mut st, &EvenementFamille::Requete(R::Verrou { ajoute: true, carte: 533, difficulte: 1, secondes: 3600, instance: 77 }), &sans_objet, &nom), vec!["UPDATE_INSTANCE_INFO"]);
        assert_eq!((st.verrous_de_raid.len(), st.verrous_de_raid[0].carte, st.verrous_de_raid[0].fin), (1, 533, 3610.0));
        appliquer(&mut st, &EvenementFamille::Requete(R::VerrouMisAJour { carte: 533, difficulte: 1, ancien: 3600, nouveau: 7200 }), &sans_objet, &nom);
        assert!(st.verrous_de_raid[0].etendu && st.verrous_de_raid[0].fin == 7210.0);
        appliquer(&mut st, &EvenementFamille::Requete(R::Verrou { ajoute: false, carte: 533, difficulte: 1, secondes: 0, instance: 77 }), &sans_objet, &nom);
        assert!(st.verrous_de_raid.is_empty());
        assert!(appliquer(&mut st, &EvenementFamille::Requete(R::InvitesDeMasse { guilde: true, guids: vec![5] }), &sans_objet, &nom).is_empty(), "sans evenement ouvert, rien");
        st.calendrier.ouvert = Some(EvenementOuvertLua::default());
        assert_eq!(appliquer(&mut st, &EvenementFamille::Requete(R::InvitesDeMasse { guilde: true, guids: vec![5, 6] }), &sans_objet, &nom), vec!["CALENDAR_UPDATE_EVENT"]);
        let invites = &st.calendrier.ouvert.as_ref().unwrap().invitations;
        assert_eq!((invites.len(), invites[0].nom.as_str(), invites[0].de_guilde), (2, "Locki", true));
        assert_eq!(appliquer(&mut st, &EvenementFamille::Requete(R::RetraitRestant(-1)), &sans_objet, &nom), vec!["GUILDBANK_UPDATE_WITHDRAWMONEY"]);
        assert_eq!(st.retrait_restant_guilde, -1);
        st.pending_logout = true;
        assert_eq!(appliquer(&mut st, &EvenementFamille::Requete(R::DeconnexionAnnulee), &sans_objet, &nom), vec!["LOGOUT_CANCEL"]);
        assert!(!st.pending_logout);

        st.cadavre_a_situer = true;
        st.intentions_requete = vec![I::SignalerAbsent(9), I::AfficherCanal("General".into()), I::AnnulerDeconnexion, I::Bogue { suggestion: true, texte: "plus de bleu".into() }];
        let commandes = intentions(&mut st, None, &|_, _| None, &|_, _| 0);
        assert!(matches!(commandes.as_slice(), [WorldCommand::CorpseMapPositionQuery, WorldCommand::ReportPvpAfk(9), WorldCommand::CanalNomme { opcode: opcodes::CMSG_CHANNEL_DISPLAY_LIST, .. }, WorldCommand::LogoutCancel, WorldCommand::Bug { suggestion: true, .. }]));
        assert!(!st.cadavre_a_situer);
        // TSK-1001 : la mascotte n'est renvoyee que si elle est connue ; les autres gestes partent.
        st.intentions_requete = vec![I::RenvoyerLaMascotte, I::AutoResurrection, I::RetirerGlyphe(1), I::AnnulerEnchantementTemporaire(15)];
        let commandes = intentions(&mut st, None, &|_, _| None, &|_, _| 0);
        assert!(matches!(commandes.as_slice(), [WorldCommand::SelfRes, WorldCommand::RemoveGlyph(1), WorldCommand::CancelTempEnchantment(15)]));
        st.mascotte_guid = 0xF130_0000_0000_0042;
        st.intentions_requete = vec![I::RenvoyerLaMascotte];
        assert!(matches!(intentions(&mut st, None, &|_, _| None, &|_, _| 0).as_slice(), [WorldCommand::DismissCritter(0xF130_0000_0000_0042)]));
    }

    /// TSK-1130 : la carte des vols liste le point courant et les points connus de la meme carte, places sur le continent.
    #[test]
    fn tsk1130_la_carte_des_vols_vient_des_tables_du_client() {
        use quest3d_lua::state::{CarteLua, NoeudDeVol};
        let mut st = LuaGameState {
            cartes: vec![CarteLua { map_id: 571, aire: 0, gauche: 1000.0, droite: 0.0, haut: 1000.0, bas: 0.0, ..Default::default() }],
            ..Default::default()
        };
        st.player.race_id = 1;
        let n = |id, carte, x, y, nom: &str| NoeudDeVol { id, carte, x, y, nom: nom.into(), monture_horde: 0, monture_alliance: 1 };
        let mut horde = n(246, 571, 600.0, 600.0, "Horde");
        horde.monture_alliance = 0;
        st.noeuds_de_vol = vec![n(310, 571, 500.0, 500.0, "Dalaran"), n(244, 571, 750.0, 250.0, "Wintergarde"), n(245, 571, 100.0, 100.0, "Inconnu"), n(2, 0, 1.0, 1.0, "Ailleurs"), horde];
        st.prix_des_trajets.insert((310, 244), 1200);
        let mut masque = [0u32; quest3d_net::world::taxi::WOTLK_TAXI_MASK_SIZE];
        for id in [244u32, 246] {
            masque[(id as usize - 1) / 32] |= 1 << ((id - 1) % 32);
        }
        let d = quest3d_net::world::taxi::ShowTaxiNodesData { window_info: 1, npc_guid: 7, nearest_node: 310, node_mask: masque };
        assert_eq!(appliquer(&mut st, &EvenementFamille::Vols(d), &sans_objet, &nom), vec!["TAXIMAP_OPENED"]);
        let l: Vec<_> = st.taxi_nodes.iter().map(|t| (t.name.as_str(), t.node_type.as_str(), t.cost, t.x, t.y, t.routes.len())).collect();
        // TSK-1187 : y depuis le bas de la carte (x monde 750 sur 0..1000 -> 0,75).
        assert_eq!(l, vec![("Dalaran", "CURRENT", 0, 0.5, 0.5, 0), ("Wintergarde", "REACHABLE", 1200, 0.75, 0.75, 1)]);
        assert_eq!(st.taxi_nodes[1].routes[0], (0.5, 0.5, 0.75, 0.75), "segment du point courant vers Wintergarde");
        assert_eq!(st.taxi_nodes[1].chemin, vec![310, 244]);
        st.pending_take_taxi = Some((7, 244));
        let c = intentions(&mut st, None, &|_, _| None, &|_, _| 0);
        assert!(matches!(c.as_slice(), [WorldCommand::ActivateTaxi { dest_node: 244, .. }]), "un saut : vol direct");
        st.taxi_nodes[1].chemin = vec![310, 250, 244];
        st.pending_take_taxi = Some((7, 244));
        let c = intentions(&mut st, None, &|_, _| None, &|_, _| 0);
        assert!(matches!(c.as_slice(), [WorldCommand::ActivateTaxiExpress { path_nodes, .. }] if path_nodes == &vec![310, 250, 244]), "plusieurs sauts : express");
    }

    /// TSK-1187 : un refus de vol s'affiche (forme de felin : code 9) ; un accord ferme la carte.
    #[test]
    fn tsk1187_un_refus_de_vol_s_affiche() {
        let mut st = LuaGameState::default();
        assert!(appliquer(&mut st, &EvenementFamille::VolReponse(9), &sans_objet, &nom).is_empty());
        assert_eq!(st.messages_de_champ.last().map(String::as_str), Some("You can't take a taxi while shapeshifted!"));
        assert_eq!(appliquer(&mut st, &EvenementFamille::VolReponse(0), &sans_objet, &nom), vec!["TAXIMAP_CLOSED"]);
        assert_eq!(st.messages_de_champ.len(), 1);
    }

    /// TSK-1187 (diagnostic sur les tables du client) : chez Vesprystus (Rut'theran), un elfe de la
    /// nuit qui connait Auberdine doit la voir atteignable. `--nocapture` liste les points proposes.
    #[test]
    fn tsk1187_rut_theran_propose_auberdine() {
        let cache = crate::m2_loader::M2ModelCache::new();
        let Some(mpq) = cache.mpq_set.clone() else { return };
        let donnees = crate::minimap_lua::DonneesDeMinicarte::load(mpq.clone());
        let mut st = LuaGameState {
            cartes: donnees.cartes_du_monde(),
            ..Default::default()
        };
        (st.noeuds_de_vol, st.prix_des_trajets) = crate::minimap_lua::lire_les_vols(&mpq);
        st.player.race_id = 4;
        let id = |nom: &str| st.noeuds_de_vol.iter().find(|n| n.nom.contains(nom)).map(|n| n.id).unwrap_or_else(|| panic!("{nom} absent de TaxiNodes"));
        let (rut, auberdine) = (id("Rut'theran"), id("Auberdine"));
        let mut masque = [0u32; quest3d_net::world::taxi::WOTLK_TAXI_MASK_SIZE];
        for n in [rut, auberdine] {
            masque[(n as usize - 1) / 32] |= 1 << ((n - 1) % 32);
        }
        let d = quest3d_net::world::taxi::ShowTaxiNodesData { window_info: 1, npc_guid: 7, nearest_node: rut, node_mask: masque };
        let noeuds = noeuds_de_la_carte(&st, &d);
        println!("[TSK-1187] rut={rut} auberdine={auberdine} trajet={:?} -> {:?}", st.prix_des_trajets.get(&(rut, auberdine)), noeuds.iter().map(|t| (t.name.as_str(), t.node_type.as_str(), t.x, t.y)).collect::<Vec<_>>());
        assert!(noeuds.iter().any(|t| t.id == auberdine && t.node_type == "REACHABLE"), "Auberdine doit etre atteignable");
        // Teldrassil est au nord-ouest de Kalimdor : Rut'theran dans le haut de la carte, Auberdine plus bas.
        let y = |i| noeuds.iter().find(|t| t.id == i).unwrap().y;
        assert!(y(rut) > 0.75 && y(rut) > y(auberdine), "Rut'theran {} au-dessus d'Auberdine {}", y(rut), y(auberdine));
    }

    /// TSK-1181 : lier la pierre de foyer nomme l'aire, comme le client.
    #[test]
    fn tsk1181_la_liaison_nomme_l_aire() {
        let mut st = LuaGameState::default();
        st.noms_des_aires.insert(87, "Goldshire".into());
        appliquer(&mut st, &EvenementFamille::Joueur(quest3d_net::world::joueur::EvenementJoueur::Lie { guid: 1, aire: 87 }), &sans_objet, &nom);
        assert_eq!(st.messages_de_champ.last().map(String::as_str), Some("Goldshire is now your home."));
    }

    /// TSK-821 : `SMSG_CORPSE_NOT_IN_INSTANCE` devient le message d'erreur rouge du client.
    #[test]
    fn tsk821_le_cadavre_hors_d_instance_s_affiche_en_erreur() {
        let mut st = LuaGameState::default();
        let e = EvenementFamille::Joueur(quest3d_net::world::joueur::EvenementJoueur::CadavreHorsDInstance);
        assert_eq!(appliquer(&mut st, &e, &sans_objet, &nom), vec!["UI_ERROR_MESSAGE"]);
    }

    /// TSK-1000 : SMSG_NEW_TAXI_PATH annonce le nouveau chemin.
    #[test]
    fn tsk1000_le_nouveau_chemin_de_vol_s_annonce() {
        let mut st = LuaGameState::default();
        appliquer(&mut st, &EvenementFamille::Joueur(quest3d_net::world::joueur::EvenementJoueur::NouveauCheminDeTaxi), &sans_objet, &nom);
        assert_eq!(st.messages_de_champ.last().map(String::as_str), Some("New flight path discovered!"));
    }

    /// TSK-995 : les evenements du joueur posent leur etat, leur message et leurs evenements FrameXML.
    #[test]
    fn tsk995_les_evenements_du_joueur_s_appliquent() {
        use quest3d_net::world::joueur::{EvenementJoueur as J, MONTURE_EN_COMBAT, MONTURE_OK};
        let mut st = LuaGameState {
            current_time: 100.0,
            ..Default::default()
        };
        assert_eq!(appliquer(&mut st, &EvenementFamille::Joueur(J::LieuDeLiberation { carte: 0, x: 1.0, y: 2.0, z: 3.0 }), &sans_objet, &nom), vec!["PLAYER_DEAD"]);
        assert_eq!(st.lieu_de_liberation, Some((1.0, 2.0)));
        appliquer(&mut st, &EvenementFamille::Joueur(J::DelaiDeRecuperation(30_000)), &sans_objet, &nom);
        assert!((st.fin_de_recuperation_du_cadavre - 130.0).abs() < 1e-6);
        assert_eq!(appliquer(&mut st, &EvenementFamille::Joueur(J::Cadavre(Some((0, 5.0, 6.0, 7.0, 0)))), &sans_objet, &nom), vec!["CORPSE_POSITION_UPDATE"]);
        assert_eq!(st.position_du_cadavre, Some((5.0, 6.0)));
        st.noms_des_aires.insert(12, "Elwynn Forest".into());
        assert_eq!(appliquer(&mut st, &EvenementFamille::Joueur(J::Exploration { aire: 12, xp: 45 }), &sans_objet, &nom), vec!["ZONE_CHANGED_NEW_AREA"]);
        assert_eq!(st.messages_de_champ.last().map(String::as_str), Some("Discovered Elwynn Forest: 45 experience gained"));
        appliquer(&mut st, &EvenementFamille::Joueur(J::Exploration { aire: 12, xp: 0 }), &sans_objet, &nom);
        assert_eq!(st.messages_de_champ.last().map(String::as_str), Some("Discovered: Elwynn Forest"));
        assert!(appliquer(&mut st, &EvenementFamille::Joueur(J::ResultatDeMonture(MONTURE_OK)), &sans_objet, &nom).is_empty());
        appliquer(&mut st, &EvenementFamille::Joueur(J::ResultatDeMonture(MONTURE_EN_COMBAT)), &sans_objet, &nom);
        assert_eq!(st.messages_de_champ.last().map(String::as_str), Some("Impossible de monter en combat."));
        assert_eq!(appliquer(&mut st, &EvenementFamille::Joueur(J::GainDXp(false)), &sans_objet, &nom), vec!["ENABLE_XP_GAIN", "PLAYER_XP_UPDATE"]);
        assert!(!st.gain_d_xp_actif);
        assert_eq!(appliquer(&mut st, &EvenementFamille::Joueur(J::NiveauOffert(9)), &sans_objet, &nom), vec!["LEVEL_GRANT_PROPOSED"]);
        assert_eq!(st.niveau_offert_par, Some(9));
        assert_eq!(appliquer(&mut st, &EvenementFamille::Joueur(J::PointDInteret { drapeaux: 0, x: 1.0, y: 2.0, icone: 7, donnee: 0, nom: "Forge".into() }), &sans_objet, &nom), vec!["WORLD_MAP_UPDATE"]);
        assert_eq!(st.poi_de_dialogue.as_ref().map(|p| p.3.as_str()), Some("Forge"));
        assert_eq!(appliquer(&mut st, &EvenementFamille::Joueur(J::CombatAnnule), &sans_objet, &nom), vec!["PLAYER_REGEN_ENABLED"]);
    }

    /// TSK-838 : « mes ventes » et « mes encheres » partent a leur page, et la liste des encheres surencheries
    /// accompagne la demande des encheres (`CMSG_AUCTION_LIST_BIDDER_ITEMS`).
    #[test]
    fn tsk838_mes_ventes_et_encheres_a_leur_page_avec_les_surencheres() {
        let mut st = LuaGameState {
            current_auctioneer_guid: Some(77),
            pending_auction_query_owner: true,
            pending_auction_query_bidder: true,
            auction_page_owner: 1,
            auction_page_bidder: 2,
            auction_surencheres: vec![41, 42],
            ..Default::default()
        };
        let c = intentions(&mut st, None, &|_, _| None, &|_, _| 0);
        assert!(c.iter().any(|c| matches!(c, WorldCommand::AuctionListOwnerItems { auctioneer_guid: 77, list_from: 50 })));
        assert!(c.iter().any(|c| matches!(c, WorldCommand::AuctionListBidderItems { auctioneer_guid: 77, list_from: 100, outbidded } if outbidded == &vec![41, 42])));
    }

    /// TSK-661 : la page de la recherche devient un decalage de 50 (le serveur pagine par 50), avec le tri
    /// et les filtres du FrameXML ; la liste ne remplace pas le decompte total de resultats.
    #[test]
    fn la_pagination_de_l_hotel_part_par_cinquante() {
        let mut st = LuaGameState {
            current_auctioneer_guid: Some(77),
            ..Default::default()
        };
        st.auction_sorts.insert("list".into(), vec![("name".into(), true), ("quality".into(), false)]);
        st.pending_auction_query = Some(quest3d_lua::state::AuctionQueryRequestLua { page: 2, class_filter: 2, ..Default::default() });
        let c = intentions(&mut st, None, &|_, _| None, &|_, _| 0);
        match &c[0] {
            WorldCommand::AuctionListItems { list_from, category, sorts, .. } => {
                assert_eq!((*list_from, *category), (100, 2));
                assert_eq!(sorts, &vec![(5, true), (1, false)]);
            }
            autre => panic!("commande inattendue : {}", nom_de_commande(autre)),
        }
        // 120 resultats au total sur trois pages : le FrameXML en tire le nombre de pages.
        let liste = AuctionListResult { items: vec![], total_count: 120, search_delay_ms: 300 };
        appliquer(&mut st, &EvenementFamille::HotelListe(ListeDesVentes::Recherche, liste), &sans_objet, &nom);
        assert_eq!(st.auction_total_count, 120);
    }

    /// Un vendeur dont la ligne n'a pas de nom connu se lit « Unknown » ; seule l'enchere du joueur est « Your bid ».
    #[test]
    fn la_ligne_dit_si_l_enchere_est_celle_du_joueur() {
        let mut st = LuaGameState::default();
        st.player.guid = 5;
        let l = |bidder| quest3d_net::world::auction::AuctionItem { auction_id: 1, item_entry: 117, bidder_guid: bidder, owner_guid: 9, ..Default::default() };
        let r = AuctionListResult { items: vec![l(5), l(8), l(0)], total_count: 3, search_delay_ms: 300 };
        appliquer(&mut st, &EvenementFamille::HotelListe(ListeDesVentes::Recherche, r), &sans_objet, &nom);
        let moi: Vec<bool> = st.auction_items.iter().map(|i| i.high_bidder_is_me).collect();
        assert_eq!(moi, vec![true, false, false]);
    }

    /// Le cycle d'un echange cote interface : demande, ouverture, objets,
    /// acceptation, fermeture. Chaque etape doit tirer l'evenement que le
    /// `TradeFrame` du FrameXML ecoute.
    #[test]
    fn un_echange_suit_les_statuts_du_serveur() {
        let mut st = LuaGameState::default();
        let statut = |s| EvenementFamille::Echange(TradeStatusMessage { status: s, partner_guid: Some(9) });

        assert_eq!(appliquer(&mut st, &statut(TradeStatusType::BeginTrade), &sans_objet, &nom), vec!["TRADE_REQUEST"]);
        assert_eq!(st.trade.partner_name, "Locki");
        assert_eq!(appliquer(&mut st, &statut(TradeStatusType::OpenWindow), &sans_objet, &nom), vec!["TRADE_SHOW"]);
        assert!(st.trade.is_open);
        assert_eq!(st.trade.partner_name, "Locki", "le nom du partenaire survit a l'ouverture");

        let detail = EvenementFamille::EchangeDetail(TradeStatusExtended {
            is_partner: true,
            trade_id: 1,
            items: vec![TradeItem { trade_slot: 0, item_entry: 2589, stack_count: 5, ..Default::default() }],
            copper: 150,
            spell_id: 0,
        });
        let evts = appliquer(&mut st, &detail, &sans_objet, &nom);
        assert!(evts.contains(&"TRADE_TARGET_ITEM_CHANGED"));
        assert_eq!(st.trade.target_items[0].as_ref().map(|i| i.num_items), Some(5));
        assert_eq!(st.trade.target_money, 150);

        appliquer(&mut st, &statut(TradeStatusType::TradeAccept), &sans_objet, &nom);
        assert!(st.trade.target_accepted);
        assert_eq!(appliquer(&mut st, &statut(TradeStatusType::TradeCanceled), &sans_objet, &nom), vec!["TRADE_CLOSED"]);
        assert!(!st.trade.is_open);
    }

    /// Les intentions posees par l'API Lua partent en commandes reseau, et
    /// sont consommees (une seule fois).
    #[test]
    fn les_intentions_deviennent_des_commandes() {
        let mut st = LuaGameState {
            pending_initiate_trade: Some(42),
            pending_set_trade_gold: Some(100),
            pending_inspect: Some("target".into()),
            pending_battlemaster_join: Some((0, false)),
            selected_battleground: 2,
            ..Default::default()
        };

        let c = intentions(&mut st, Some(7), &|_, _| None, &|_, _| 0);
        assert!(c.iter().any(|c| matches!(c, WorldCommand::InitiateTrade(42))));
        assert!(c.iter().any(|c| matches!(c, WorldCommand::SetTradeGold(100))));
        assert!(c.iter().any(|c| matches!(c, WorldCommand::Inspect(7))));
        assert!(c.iter().any(|c| matches!(c, WorldCommand::BattlemasterJoin { bg_type_id: 2, .. })));
        assert!(intentions(&mut st, Some(7), &|_, _| None, &|_, _| 0).is_empty(), "consommees une seule fois");
    }

    /// TSK-664 : `CancelTradeAccept` envoie `CMSG_UNACCEPT_TRADE` ; acceptation et annulation sont distinctes.
    #[test]
    fn annuler_l_acceptation_d_un_echange_part_vers_le_serveur() {
        let mut st = LuaGameState {
            pending_unaccept_trade: true,
            ..Default::default()
        };
        let c = intentions(&mut st, None, &|_, _| None, &|_, _| 0);
        assert!(c.iter().any(|c| matches!(c, WorldCommand::UnacceptTrade)));
        assert!(!c.iter().any(|c| matches!(c, WorldCommand::AcceptTrade)));
        assert!(intentions(&mut st, None, &|_, _| None, &|_, _| 0).is_empty());
    }

    /// La liste vient du client monte ; sans lui, le test ne mesure rien.
    #[test]
    fn les_champs_de_bataille_se_lisent_dans_le_client() {
        let Some(dir) = crate::world_source::resolve_mpq_client_dir() else {
            eprintln!("aucun client monte : test neutre");
            return;
        };
        let sans: [std::path::PathBuf; 0] = [];
        let mpq = quest3d_mpq::MpqSet::open(&dir, &sans).expect("MPQ");
        let champs = ChampsDeBataille::load(&mpq);
        assert!(champs.0[0].is_random, "l'aleatoire vient en tete");
        let goulet = champs.0.iter().find(|b| b.id == 2).expect("Goulet des Chanteguerres (id 2)");
        assert_eq!(goulet.name, "Warsong Gulch");
        assert_eq!((goulet.min_level, goulet.max_level), (10, 80));
        assert!(champs.0.iter().all(|b| !b.name.contains("Arena")), "les arenes ne sont pas des champs de bataille");
    }

    #[test]
    fn une_file_jcj_en_attente_devient_queued() {
        let (slot, lua) = champ_de_bataille(&BattlefieldStatus::WaitQueue {
            queue_slot: 0, arena_type: 0, bg_type_id: 2, min_level: 10, max_level: 19,
            instance_id: 0, is_rated: false, avg_wait_time_ms: 60000, time_in_queue_ms: 1000,
        });
        assert_eq!(slot, 0);
        assert_eq!(lua.unwrap().status, "queued");
    }

    /// TSK-1052 : l'argument de `UNIT_INVENTORY_CHANGED` est l'unite de la fenetre d'inspection,
    /// et avec lui le FrameXML pose l'icone de l'objet inspecte dans sa case.
    #[test]
    fn tsk1052_les_cases_d_inspection_se_remplissent() {
        assert_eq!(unite_inspectee(&quest3d_lua::LuaEngine::new().unwrap().lua), "target");
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = quest3d_lua::LuaEngine::new().unwrap();
        crate::gui_host::init_inspect_lua(&engine, "wotlk-stock").expect("famille Inspect");
        engine.lua.load("InspectFrame.unit = 'target'").exec().unwrap();
        assert_eq!(unite_inspectee(&engine.lua), "target");
        engine.state.write().inspect.equipment[15] = Some(quest3d_lua::state::ItemData {
            id: 12282, name: "Worn Greatsword".into(), icon: "Interface\\Icons\\INV_Sword_04".into(), quality: 1, count: 1, ..Default::default()
        });
        let icone = || engine.lua.load("return InspectMainHandSlotIconTexture:GetTexture()").eval::<Option<String>>().unwrap();
        engine.fire_event("UNIT_INVENTORY_CHANGED", &[]).unwrap();
        assert_ne!(icone().as_deref(), Some("Interface\\Icons\\INV_Sword_04"), "sans argument : la case ignore l'evenement");
        engine.fire_event("UNIT_INVENTORY_CHANGED", &[&unite_inspectee(&engine.lua)]).unwrap();
        assert_eq!(icone().as_deref(), Some("Interface\\Icons\\INV_Sword_04"));
    }

    /// TSK-663 : une reponse d'inspection pour un autre joueur que celui de la fenetre ne la modifie pas.
    #[test]
    fn une_reponse_d_inspection_perimee_est_ignoree() {
        use quest3d_net::world::inspect::{InspectArenaTeamStats, InspectHonorStats};
        let honneur = |guid| InspectHonorStats { guid, honor_points: 0, kills_today: 7, today_honor: 1, yesterday_honor: 2, lifetime_kills: 99 };
        let arene = |guid| InspectArenaTeamStats { player_guid: guid, slot: 0, team_id: 1, rating: 1800, season_games: 10, season_wins: 6, member_season_games: 8, personal_rating: 1750 };
        let mut st = LuaGameState::default();
        st.inspect.guid = Some(10);
        // Reponses pour l'ancien joueur (5) : rien ne change.
        assert!(appliquer(&mut st, &EvenementFamille::InspectionHonneur(honneur(5)), &|_| None, &|_| String::new()).is_empty());
        assert!(!st.inspect.has_honor_data);
        assert!(appliquer(&mut st, &EvenementFamille::InspectionArene(arene(5)), &|_| None, &|_| String::new()).is_empty());
        assert!(st.inspect.arena_teams[0].is_none());
        // Reponses pour le joueur inspecte (10) : appliquees.
        assert!(!appliquer(&mut st, &EvenementFamille::InspectionHonneur(honneur(10)), &|_| None, &|_| String::new()).is_empty());
        assert_eq!(st.inspect.honor.lifetime_hk, 99);
        appliquer(&mut st, &EvenementFamille::InspectionArene(arene(10)), &|_| None, &|_| String::new());
        assert_eq!(st.inspect.arena_teams[0].as_ref().map(|e| e.team_rating), Some(1800));
        // Fenetre fermee (guid vide) : plus rien n'est accepte.
        st.inspect = Default::default();
        assert!(appliquer(&mut st, &EvenementFamille::InspectionHonneur(honneur(10)), &|_| None, &|_| String::new()).is_empty());
    }

    /// TSK-679 : `SMSG_START_MIRROR_TIMER` du souffle ouvre `MirrorTimer1` du FrameXML (libelle, jauge),
    /// `SMSG_STOP_MIRROR_TIMER` la ferme.
    #[test]
    fn tsk679_la_minuterie_du_serveur_ouvre_mirror_timer1() {
        use quest3d_net::world::mirror_timer::MirrorTimerEvent as M;
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = quest3d_lua::LuaEngine::new().unwrap();
        crate::gui_host::init_ui_family(&engine, crate::gui_host::UiFamily::CastingBar, "wotlk-stock").unwrap();
        let tirer = |m: M| {
            let ev = EvenementFamille::Minuterie(m);
            let noms = appliquer(&mut engine.state.write(), &ev, &sans_objet, &nom);
            for n in noms {
                let args = {
                    let s = engine.state.read();
                    match m {
                        M::Start { timer, .. } => quest3d_lua::api::minuteries::arguments_de_depart(&engine.lua, &s, timer).unwrap(),
                        M::Stop { timer } => LuaMultiValue::from_vec(vec![LuaValue::String(engine.lua.create_string(quest3d_lua::api::minuteries::NOMS[timer as usize]).unwrap())]),
                        M::Pause { paused, .. } => LuaMultiValue::from_vec(vec![LuaValue::Integer(paused as i64)]),
                    }
                };
                engine.fire_event_with_values(n, args).unwrap();
            }
        };
        tirer(M::Start { timer: 1, value: 90_000, max: 180_000, scale: -1, paused: false, spell_id: 0 });
        let (montre, minuterie, texte, valeur, max): (bool, String, String, f64, f64) = engine
            .lua
            .load("local _, m = MirrorTimer1StatusBar:GetMinMaxValues() return MirrorTimer1:IsShown(), MirrorTimer1.timer, MirrorTimer1Text:GetText(), MirrorTimer1StatusBar:GetValue(), m")
            .eval()
            .unwrap();
        assert!(montre, "MirrorTimer1 reste cache");
        assert_eq!((minuterie.as_str(), valeur, max), ("BREATH", 90.0, 180.0));
        assert!(!texte.is_empty());
        let arene = crate::gui_host::build_widget_arena_from_lua(&engine.lua, &crate::gui_host::UiFamily::CastingBar.root_frames());
        assert!(arene.nodes.iter().any(|n| n.name == "MirrorTimer1" && n.visible), "MirrorTimer1 absent ou cache dans l'arene");
        tirer(M::Pause { timer: 1, paused: true });
        tirer(M::Stop { timer: 1 });
        let montre: bool = engine.lua.load("return MirrorTimer1:IsShown()").eval().unwrap();
        assert!(!montre, "MirrorTimer1 reste ouvert apres l'arret");
    }
}
