//! TSK-607 : scenarios de panne de session, de bout en bout contre le serveur local, vus par le
//! fil reseau du client (`quest3d_net::world::spawn`, le meme que le jeu) : coupure brutale du
//! socket puis reconnexion, abandon de la session par le client puis reconnexion, interruption
//! d'incantation, deplacement d'objet refuse, paquets d'inventaire tronques.
//!
//! Provenance : fixtures synthetiques (comptes, personnages crees a la volee, catalogue de sorts
//! d'un seul sort impose par `Config::sorts`), base `tests_data/acore/elwynn.sqlite` ; aucun
//! paquet capture sur un serveur officiel, aucun secret.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use quest3d_net::auth::handler::authenticate;
use quest3d_net::world::combat::CombatEvent;
use quest3d_net::world::update_object::{ObjectType, ObjectUpdate};
use quest3d_net::world::{CharCreateRequest, CharCreateResult, WorldCommand, WorldEvent, WorldHandle};
use quest3d_serveur::sorts::{CatalogueDesSorts, FicheDeSort};
use quest3d_serveur::{Config, Serveur};

const DELAI: Duration = Duration::from_secs(10);
/// Soins inferieurs : 2,5 s d'incantation (fiche de test, pas lue dans le client).
const SORT_INCANTE: u32 = 2050;

fn config(dossier: &Path) -> Config {
    let mut sorts = CatalogueDesSorts::default();
    sorts.sorts.insert(SORT_INCANTE, FicheDeSort { id: SORT_INCANTE, nom: "Soins inferieurs".into(), incantation_ms: 2500, soin: (46, 56), ..Default::default() });
    Config {
        port_auth: 0,
        port_monde: 0,
        comptes: vec![("Test".into(), "secret".into()), ("Second".into(), "secret".into())],
        fichier_des_personnages: dossier.join("personnages.json"),
        base: Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests_data/acore/elwynn.sqlite")),
        bots: 0,
        sorts: Some(sorts),
        ..Config::default()
    }
}

fn dossier_temporaire(nom: &str) -> PathBuf {
    let dossier = std::env::temp_dir().join(format!("quest3d-pannes-{nom}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dossier);
    dossier
}

/// Attend le premier evenement qui satisfait `f` ; tous les evenements lus (lui compris) vont dans `vus`.
fn attendre<T>(h: &WorldHandle, vus: &mut Vec<WorldEvent>, mut f: impl FnMut(&WorldEvent) -> Option<T>) -> T {
    let fin = Instant::now() + DELAI;
    loop {
        let reste = fin.saturating_duration_since(Instant::now());
        match h.events_rx.recv_timeout(reste) {
            Ok(e) => {
                let t = f(&e);
                vus.push(e);
                if let Some(t) = t {
                    return t;
                }
            }
            Err(e) => panic!("evenement attendu jamais recu ({e:?}) ; {} autres recus", vus.len()),
        }
    }
}

/// Connexion par le fil du client : liste, creation eventuelle, choix du personnage `nom`.
fn entrer(serveur: &Serveur, compte: &str, nom: &str, classe: Option<u8>) -> (WorldHandle, u64, Vec<WorldEvent>) {
    let auth = authenticate("127.0.0.1", serveur.port_auth(), compte, "SECRET").expect("authentification");
    let h = quest3d_net::world::spawn("127.0.0.1".into(), serveur.port_monde(), compte.into(), auth.session_key, 1);
    let mut vus = Vec::new();
    let mut liste = attendre(&h, &mut vus, |e| match e { WorldEvent::Characters(c) => Some(c.clone()), _ => None });
    if let Some(class) = classe {
        let demande = CharCreateRequest { name: nom.into(), race: 1, class, gender: 0, skin: 1, face: 2, hair_style: 3, hair_color: 4, facial_hair: 5 };
        h.commands_tx.send(WorldCommand::CreateCharacter(demande)).unwrap();
        let r = attendre(&h, &mut vus, |e| match e { WorldEvent::CharCreateResult(r) => Some(*r), _ => None });
        assert_eq!(r, CharCreateResult::Success);
        liste = attendre(&h, &mut vus, |e| match e { WorldEvent::Characters(c) => Some(c.clone()), _ => None });
    }
    let guid = liste.iter().find(|c| c.name.eq_ignore_ascii_case(nom)).expect("personnage").guid;
    h.commands_tx.send(WorldCommand::SelectCharacter(guid)).unwrap();
    let connecte = attendre(&h, &mut vus, |e| match e {
        WorldEvent::Connected { player_guid, .. } => Some(Ok(*player_guid)),
        WorldEvent::ConnectFailed(m) => Some(Err(m.clone())),
        _ => None,
    });
    assert_eq!(connecte, Ok(guid), "entree en jeu de {nom}");
    (h, guid, vus)
}

/// Barriere : un ping et son pong ; rend tout ce qui est arrive avant.
fn jusqu_au_pong(h: &WorldHandle, compteur: u32) -> Vec<WorldEvent> {
    h.commands_tx.send(WorldCommand::Ping { counter: compteur }).unwrap();
    let mut vus = Vec::new();
    attendre(h, &mut vus, |e| matches!(e, WorldEvent::Pong { counter, .. } if *counter == compteur).then_some(()));
    vus
}

/// Guids crees (`Create`) dans une suite d'evenements, avec leur nombre de creations.
fn creations(evenements: &[WorldEvent]) -> HashMap<u64, (ObjectType, usize)> {
    let mut vus: HashMap<u64, (ObjectType, usize)> = HashMap::new();
    for e in evenements {
        if let WorldEvent::Object(u) = e {
            if let ObjectUpdate::Create { guid, object_type, .. } = u.as_ref() {
                vus.entry(*guid).or_insert((*object_type, 0)).1 += 1;
            }
        }
    }
    vus
}

/// Rassemble les evenements jusqu'a ce que le joueur et ses objets soient crees.
fn monde_initial(h: &WorldHandle, joueur: u64, mut vus: Vec<WorldEvent>) -> Vec<WorldEvent> {
    attendre(h, &mut vus, |e| matches!(e, WorldEvent::Object(u) if matches!(u.as_ref(), ObjectUpdate::Create { guid, .. } if *guid == joueur)).then_some(()));
    vus.extend(jusqu_au_pong(h, 900));
    vus
}

/// (a) Coupure brutale du socket en jeu : le fil du client signale exactement une deconnexion puis
/// se tait ; la reconnexion est acceptee et recree chaque objet une seule fois, a l'identique.
#[test]
fn tsk607_une_coupure_brutale_se_signale_une_fois_et_la_reconnexion_recree_le_meme_monde() {
    let dossier = dossier_temporaire("coupure");
    let serveur = Serveur::demarrer(config(&dossier)).expect("serveur");
    let (h, joueur, vus) = entrer(&serveur, "test", "coupe", Some(1));
    let mut avant = monde_initial(&h, joueur, vus);
    // Deux objets dans le sac : ils doivent revenir a la reconnexion.
    h.commands_tx.send(WorldCommand::SendChatMessage { chat_type: 1, language: 7, target: None, text: ".additem 2589 3".into() }).unwrap();
    h.commands_tx.send(WorldCommand::SendChatMessage { chat_type: 1, language: 7, target: None, text: ".additem 159 1".into() }).unwrap();
    avant.extend(jusqu_au_pong(&h, 901));
    let objets_avant: HashSet<u64> = creations(&avant).into_iter().filter(|(_, (t, _))| *t == ObjectType::Item).map(|(g, _)| g).collect();
    assert_eq!(objets_avant.len(), 2, "deux objets crees dans le sac : {:?}", creations(&avant));

    assert!(serveur.etat.couper_la_session(joueur), "session en jeu");
    let mut apres = Vec::new();
    let raison = attendre(&h, &mut apres, |e| match e { WorldEvent::Disconnected(m) => Some(m.clone()), _ => None });
    assert!(!raison.is_empty());
    // Plus rien apres la deconnexion : le fil lecteur s'arrete (canal ferme), pas de second signal.
    match h.events_rx.recv_timeout(Duration::from_secs(2)) {
        Err(RecvTimeoutError::Disconnected) => {}
        autre => panic!("evenement apres la deconnexion : {autre:?}"),
    }
    drop(h);

    // Le serveur a retire la session : la reconnexion du meme personnage est acceptee tout de suite.
    let fin = Instant::now() + DELAI;
    while serveur.etat.joueurs_en_ligne().contains(&joueur) {
        assert!(Instant::now() < fin, "la session coupee reste en ligne sur le serveur");
        std::thread::sleep(Duration::from_millis(20));
    }
    let (h2, joueur2, vus2) = entrer(&serveur, "test", "coupe", None);
    assert_eq!(joueur2, joueur);
    let reprise = monde_initial(&h2, joueur, vus2);
    let crees = creations(&reprise);
    let doublons: Vec<_> = crees.iter().filter(|(_, (_, n))| *n > 1).collect();
    assert!(doublons.is_empty(), "objets crees deux fois dans la meme session : {doublons:?}");
    let objets_apres: HashSet<u64> = crees.iter().filter(|(_, (t, _))| *t == ObjectType::Item).map(|(g, _)| *g).collect();
    assert_eq!(objets_apres, objets_avant, "les objets du sac reviennent aux memes GUID");
    assert_eq!(crees.get(&joueur).map(|c| c.1), Some(1), "le joueur est cree une fois");
}

/// (a bis) Le client abandonne sa session sans `CMSG_LOGOUT_REQUEST` (F12, « Deconnexion » du menu :
/// `WorldConnection.handle = None`) puis revient : le serveur doit voir la session se fermer, sinon il
/// refuse la reconnexion du compte (`CHAR_LOGIN_DUPLICATE_CHARACTER`).
#[test]
fn tsk607_un_handle_lache_ferme_la_session_et_la_reconnexion_est_acceptee() {
    let dossier = dossier_temporaire("abandon");
    let serveur = Serveur::demarrer(config(&dossier)).expect("serveur");
    let (h, joueur, vus) = entrer(&serveur, "test", "lache", Some(1));
    monde_initial(&h, joueur, vus);
    drop(h);
    let fin = Instant::now() + Duration::from_secs(5);
    while serveur.etat.joueurs_en_ligne().contains(&joueur) {
        assert!(Instant::now() < fin, "la session abandonnee par le client reste ouverte sur le serveur");
        std::thread::sleep(Duration::from_millis(20));
    }
    let (h2, joueur2, vus2) = entrer(&serveur, "test", "lache", None);
    assert_eq!(joueur2, joueur);
    let reprise = monde_initial(&h2, joueur, vus2);
    assert_eq!(creations(&reprise).get(&joueur).map(|c| c.1), Some(1));
}

fn echecs_de_sort(evenements: &[WorldEvent]) -> Vec<(u64, u32, u8, bool)> {
    evenements
        .iter()
        .filter_map(|e| match e {
            WorldEvent::Combat(c) => match c.as_ref() {
                CombatEvent::SpellFailure { caster_guid, spell_id, result, autres, .. } => Some((*caster_guid, *spell_id, *result, *autres)),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// (b) Interruption d'incantation : `CMSG_CANCEL_CAST` (deplacement, Echap) arrete le sort sur le
/// serveur, qui confirme par un seul `SMSG_SPELL_FAILURE` (INTERRUPTED, 40) ; le sort ne part pas.
/// Une annulation sans incantation ne produit rien.
#[test]
fn tsk607_l_annulation_d_une_incantation_est_confirmee_une_fois_et_le_sort_ne_part_pas() {
    let dossier = dossier_temporaire("incantation");
    let serveur = Serveur::demarrer(config(&dossier)).expect("serveur");
    let (h, joueur, vus) = entrer(&serveur, "test", "pretre", Some(5));
    monde_initial(&h, joueur, vus);

    h.commands_tx.send(WorldCommand::CastSpell { spell_id: SORT_INCANTE, target_guid: joueur }).unwrap();
    let mut vus = Vec::new();
    let duree = attendre(&h, &mut vus, |e| match e {
        WorldEvent::Combat(c) => match c.as_ref() {
            CombatEvent::SpellStart { caster_guid, spell_id, cast_time, .. } if *caster_guid == joueur && *spell_id == SORT_INCANTE => Some(*cast_time),
            _ => None,
        },
        _ => None,
    });
    assert_eq!(duree, 2500);
    h.commands_tx.send(WorldCommand::AnnulerIncantation(SORT_INCANTE)).unwrap();
    let suite = jusqu_au_pong(&h, 902);
    assert_eq!(echecs_de_sort(&suite), vec![(joueur, SORT_INCANTE, 40, false)]);
    // Le sort annule ne part pas, meme apres la fin prevue de l'incantation.
    std::thread::sleep(Duration::from_millis(2800));
    let plus_tard = jusqu_au_pong(&h, 903);
    let partis: Vec<_> = plus_tard
        .iter()
        .filter(|e| matches!(e, WorldEvent::Combat(c) if matches!(c.as_ref(), CombatEvent::SpellGo { spell_id, .. } | CombatEvent::SpellHeal { spell_id, .. } if *spell_id == SORT_INCANTE)))
        .collect();
    assert!(partis.is_empty(), "le sort annule est parti : {partis:?}");
    // Annuler sans incantation : aucun echec signale.
    h.commands_tx.send(WorldCommand::AnnulerIncantation(SORT_INCANTE)).unwrap();
    assert!(echecs_de_sort(&jusqu_au_pong(&h, 904)).is_empty());
}

fn echecs_d_inventaire(evenements: &[WorldEvent]) -> Vec<u8> {
    evenements.iter().filter_map(|e| match e { WorldEvent::InventoryChangeFailure { error_code, .. } => Some(*error_code), _ => None }).collect()
}

/// Cases du sac a dos (`PLAYER_FIELD_PACK_SLOT_1..`) changees pour le joueur dans ces evenements.
fn cases_du_sac(evenements: &[WorldEvent], joueur: u64) -> Vec<[Option<u64>; 16]> {
    evenements
        .iter()
        .filter_map(|e| match e {
            WorldEvent::Object(u) => match u.as_ref() {
                ObjectUpdate::Values { guid, fields } | ObjectUpdate::Create { guid, fields, .. } if *guid == joueur && fields.backpack_items.iter().any(Option::is_some) => {
                    Some(fields.backpack_items)
                }
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// (c) Inventaire : un deplacement vers un emplacement interdit est refuse (code 3,
/// `ITEM_DOESNT_GO_TO_SLOT`) sans que l'objet bouge ; un deplacement valide (case vide du sac) passe ;
/// un `CMSG_SWAP_ITEM` vers un sac inexistant est refuse ; un paquet tronque est refuse
/// (`SLOT_IS_EMPTY`/introuvable) sans couper la session.
#[test]
fn tsk607_un_deplacement_refuse_laisse_l_objet_et_renvoie_le_code_d_echec() {
    let dossier = dossier_temporaire("inventaire");
    let serveur = Serveur::demarrer(config(&dossier)).expect("serveur");
    let (h, joueur, vus) = entrer(&serveur, "test", "porteur", Some(1));
    monde_initial(&h, joueur, vus);
    h.commands_tx.send(WorldCommand::SendChatMessage { chat_type: 1, language: 7, target: None, text: ".additem 2589 3".into() }).unwrap();
    let ajout = jusqu_au_pong(&h, 910);
    let case0 = cases_du_sac(&ajout, joueur).last().and_then(|c| c[0]).expect("objet en case 23");

    // Sac a dos (23) vers la tete (0) : refuse, l'objet ne bouge pas.
    h.commands_tx.send(WorldCommand::SwapInvItem { depuis: 23, vers: 0 }).unwrap();
    let refus = jusqu_au_pong(&h, 911);
    assert_eq!(echecs_d_inventaire(&refus), vec![3]);
    assert!(cases_du_sac(&refus, joueur).is_empty(), "le refus ne deplace rien");

    // Sac a dos 23 vers 24 (vide) : accepte, l'objet passe en case 24.
    h.commands_tx.send(WorldCommand::SwapInvItem { depuis: 23, vers: 24 }).unwrap();
    let deplacement = jusqu_au_pong(&h, 912);
    assert!(echecs_d_inventaire(&deplacement).is_empty(), "deplacement valide refuse : {:?}", echecs_d_inventaire(&deplacement));
    let derniere = cases_du_sac(&deplacement, joueur).last().copied().unwrap_or([None; 16]);
    // Le serveur local numerote les objets du sac par case : l'objet deplace est recree au GUID de
    // sa nouvelle case, avec la meme entree ; la case 23 se vide.
    assert_eq!(derniere[0], Some(0), "la case 23 se vide");
    let arrivee = derniere[1].filter(|g| *g != 0).expect("un objet en case 24");
    assert_ne!(arrivee, case0);
    let entree = deplacement.iter().find_map(|e| match e {
        WorldEvent::Object(u) => match u.as_ref() {
            ObjectUpdate::Create { guid, fields, .. } if *guid == arrivee => fields.entry,
            _ => None,
        },
        _ => None,
    });
    assert_eq!(entree, Some(2589), "l'objet de la case 24 est le tissu de lin deplace");

    // `CMSG_SWAP_ITEM` hors du sac 255 : refuse (emplacement invalide).
    h.commands_tx.send(WorldCommand::SwapItem { dst_bag: 19, dst_slot: 0, src_bag: 255, src_slot: 24 }).unwrap();
    assert_eq!(echecs_d_inventaire(&jusqu_au_pong(&h, 913)), vec![3]);
    // Depuis une case vide : `SLOT_IS_EMPTY` (22).
    h.commands_tx.send(WorldCommand::SwapInvItem { depuis: 30, vers: 31 }).unwrap();
    assert_eq!(echecs_d_inventaire(&jusqu_au_pong(&h, 914)), vec![22]);
}

/// (c bis) Paquet d'inventaire tronque envoye au serveur : refus « objet introuvable », la session
/// continue (le pong revient).
#[test]
fn tsk607_un_paquet_d_inventaire_tronque_est_refuse_sans_couper_la_session() {
    use quest3d_net::world::opcodes;
    use quest3d_net::world::socket::{connect_and_enum, finish_login};
    let dossier = dossier_temporaire("tronque");
    let serveur = Serveur::demarrer(config(&dossier)).expect("serveur");
    let auth = authenticate("127.0.0.1", serveur.port_auth(), "test", "SECRET").expect("authentification");
    let mut en_attente = connect_and_enum("127.0.0.1", serveur.port_monde(), "test", &auth.session_key, 1).expect("monde");
    let demande = CharCreateRequest { name: "tronque".into(), race: 1, class: 1, gender: 0, skin: 1, face: 2, hair_style: 3, hair_color: 4, facial_hair: 5 };
    assert_eq!(en_attente.create_character(&demande).expect("creation"), CharCreateResult::Success);
    en_attente.refresh_char_enum().expect("liste");
    let guid = en_attente.characters[0].guid;
    let mut session = finish_login(en_attente, guid).expect("entree en jeu");
    session.send(opcodes::CMSG_SWAP_INV_ITEM, &[23]).unwrap();
    session.send(opcodes::CMSG_PING, &[7, 0, 0, 0, 0, 0, 0, 0]).unwrap();
    let mut codes = Vec::new();
    for _ in 0..400 {
        let p = session.recv().expect("la session reste ouverte");
        if p.opcode == opcodes::SMSG_INVENTORY_CHANGE_FAILURE {
            codes.push(p.data[0]);
        }
        if p.opcode == opcodes::SMSG_PONG {
            break;
        }
    }
    assert_eq!(codes, vec![quest3d_serveur::objets::INV_ERR_OBJET_INTROUVABLE]);
}
