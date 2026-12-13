//! TSK-984 : le client reseau de Quest3D (`quest3d-net`) se connecte au serveur local de bout en
//! bout : SRP6, liste des royaumes, poignee de main RC4, creation de personnage, entree en jeu,
//! bloc de creation du joueur, ping, mouvement memorise, deconnexion sauvegardee.

use std::path::{Path, PathBuf};

use quest3d_net::auth::handler::{authenticate, AuthError};
use quest3d_net::packet::Packet;
use quest3d_net::world::opcodes;
use quest3d_net::world::socket::{connect_and_enum, finish_login};
use quest3d_net::world::update_object::{parse_update_object, ObjectType, ObjectUpdate};
use quest3d_net::world::gossip::{build_gossip_hello, build_questgiver_accept_quest, build_questgiver_choose_reward, build_questgiver_complete_quest, build_questgiver_query_quest, build_questgiver_status_query, build_quest_query, parse_gossip_message, parse_quest_complete, parse_quest_details, parse_quest_offer_reward, parse_quest_query_response, parse_questgiver_status};
use quest3d_net::world::combat::{build_attack_swing, build_set_selection, parse_attacker_state_update, CombatEvent};
use quest3d_net::world::loot::{build_loot_money, build_loot_release, parse_loot_response};
use quest3d_net::world::suivi_de_quete::{parse_suivi_de_quete, EvenementDeQuete};
use quest3d_net::world::{CharCreateRequest, CharCreateResult};
use std::collections::HashMap;
use quest3d_serveur::{Config, Serveur};

fn config_de_test(dossier: &Path) -> Config {
    Config {
        port_auth: 0,
        port_monde: 0,
        comptes: vec![("Test".into(), "secret".into()), ("Second".into(), "secret".into()), ("Troisieme".into(), "secret".into())],
        fichier_des_personnages: dossier.join("personnages.json"),
        base: Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests_data/acore/elwynn.sqlite")),
        bots: 2,
        ..Config::default()
    }
}

fn dossier_temporaire(nom: &str) -> PathBuf {
    let dossier = std::env::temp_dir().join(format!("quest3d-serveur-{nom}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dossier);
    dossier
}

fn battement(session: &mut quest3d_net::world::socket::WorldSession, guid: u64, x: f32, y: f32, z: f32) {
    let mut mouvement = Packet::new(0);
    mouvement.write_packed_guid(guid);
    mouvement.write_u32(0);
    mouvement.write_u16(0);
    mouvement.write_u32(1000);
    mouvement.write_f32(x);
    mouvement.write_f32(y);
    mouvement.write_f32(z);
    mouvement.write_f32(2.0);
    mouvement.write_u32(0);
    session.send(opcodes::MSG_MOVE_HEARTBEAT, &mouvement.data).unwrap();
}

fn attendre(session: &mut quest3d_net::world::socket::WorldSession, opcode: u16) -> Packet {
    let mut vus: HashMap<u16, usize> = HashMap::new();
    for _ in 0..400 {
        let p = session.recv().expect("paquet");
        if p.opcode == opcode {
            return p;
        }
        *vus.entry(p.opcode).or_default() += 1;
    }
    panic!("opcode 0x{opcode:04X} jamais recu ; recus : {vus:X?}");
}

#[test]
fn le_client_quest3d_entre_en_jeu_sur_le_serveur_local() {
    let dossier = dossier_temporaire("bout-en-bout");
    let serveur = Serveur::demarrer(config_de_test(&dossier)).expect("serveur");

    let auth = authenticate("127.0.0.1", serveur.port_auth(), "test", "SECRET").expect("authentification");
    assert_eq!(auth.session_key.len(), 40);
    assert_eq!(auth.realms.len(), 1);
    assert_eq!(auth.realms[0].name, "Quest3D");
    assert_eq!(auth.realms[0].address, format!("127.0.0.1:{}", serveur.port_monde()));

    let mut en_attente = connect_and_enum("127.0.0.1", serveur.port_monde(), "test", &auth.session_key, 1).expect("monde");
    assert!(en_attente.characters.is_empty());
    let demande = CharCreateRequest { name: "garde".into(), race: 1, class: 1, gender: 0, skin: 1, face: 2, hair_style: 3, hair_color: 4, facial_hair: 5 };
    assert_eq!(en_attente.create_character(&demande).expect("creation"), CharCreateResult::Success);
    assert_eq!(en_attente.create_character(&demande).expect("doublon"), CharCreateResult::NameInUse);
    en_attente.refresh_char_enum().expect("liste");
    assert_eq!(en_attente.characters.len(), 1);
    let perso = en_attente.characters[0].clone();
    assert_eq!(perso.name, "Garde");
    assert_eq!((perso.race, perso.class, perso.hair_color), (1, 1, 4));
    assert_eq!(perso.map_id, 0);

    let mut session = finish_login(en_attente, perso.guid).expect("entree en jeu");
    assert_eq!(session.entry.map_id, 0);
    assert!((session.entry.x - -8949.95).abs() < 0.01);

    let mise_a_jour = attendre(&mut session, opcodes::SMSG_UPDATE_OBJECT);
    let blocs = parse_update_object(mise_a_jour);
    match blocs.first() {
        Some(ObjectUpdate::Create { guid, object_type, fields, .. }) => {
            assert_eq!(*guid, perso.guid);
            assert_eq!(*object_type, ObjectType::Player);
            assert_eq!(fields.display_id, Some(49));
            assert_eq!(fields.level, Some(1));
        }
        autre => panic!("bloc inattendu : {autre:?}"),
    }

    // Etape 2 : les creatures et objets de Northshire apparaissent, puis l'un d'eux se deplace.
    let (mut creatures, mut objets) = (0usize, 0usize);
    let mut basculable: Option<(u64, u8)> = None;
    let mut guid_par_entree: HashMap<u32, u64> = HashMap::new();
    let mut bots: Vec<u64> = Vec::new();
    for _ in 0..20 {
        if creatures > 0 && objets > 0 && guid_par_entree.contains_key(&823) && guid_par_entree.contains_key(&197) && bots.len() == 2 {
            break;
        }
        let paquet = attendre(&mut session, opcodes::SMSG_UPDATE_OBJECT);
        for bloc in parse_update_object(paquet) {
            match bloc {
                ObjectUpdate::Create { object_type: ObjectType::Player, guid, fields, .. } if guid != perso.guid => {
                    assert!(fields.level.is_some() && fields.display_id.is_some());
                    bots.push(guid);
                }
                ObjectUpdate::Create { object_type: ObjectType::Unit, position, fields, guid } => {
                    assert!(position.is_some());
                    assert!(fields.entry.is_some() && fields.display_id.is_some());
                    guid_par_entree.insert(fields.entry.unwrap(), guid);
                    creatures += 1;
                }
                ObjectUpdate::Create { object_type: ObjectType::GameObject, fields, guid, .. } => {
                    assert!(fields.display_id.is_some());
                    objets += 1;
                    // TSK-989 : un objet basculable (coffre, porte, levier) pour l'etape suivante.
                    if basculable.is_none() && matches!(fields.gameobject_type, Some(0 | 1 | 3 | 10)) {
                        basculable = Some((guid, fields.gameobject_state.unwrap_or(1)));
                    }
                }
                _ => {}
            }
        }
    }
    assert!(creatures >= 10, "{creatures} creatures vues");
    assert!(objets >= 1, "{objets} objets vus");
    // TSK-989 suite 2 : aucun objet basculable a portee du point de depart : on marche jusqu'au
    // coffre abime (`Battered Chest`, type 3) au sud de Comte-du-Nord pour le voir apparaitre.
    if basculable.is_none() {
        battement(&mut session, perso.guid, -9038.0, -303.0, 74.4);
        for _ in 0..60 {
            let paquet = attendre(&mut session, opcodes::SMSG_UPDATE_OBJECT);
            for bloc in parse_update_object(paquet) {
                if let ObjectUpdate::Create { object_type: ObjectType::GameObject, fields, guid, .. } = bloc {
                    if matches!(fields.gameobject_type, Some(0 | 1 | 3 | 10)) {
                        basculable = Some((guid, fields.gameobject_state.unwrap_or(1)));
                    }
                }
            }
            if basculable.is_some() {
                break;
            }
        }
    }
    let basculable = basculable.expect("un coffre ou une porte a portee du coffre abime");
    // TSK-989 : l'usage d'un coffre ou d'une porte bascule son etat, annonce par VALUES.
    {
        let (guid_objet, etat_avant) = basculable;
        let usage = quest3d_net::world::gameobjects::build_cmsg_gameobj_use(guid_objet);
        session.send(usage.opcode, &usage.data).unwrap();
        let mut bascule = None;
        for _ in 0..40 {
            let paquet = attendre(&mut session, opcodes::SMSG_UPDATE_OBJECT);
            for bloc in parse_update_object(paquet) {
                if let ObjectUpdate::Values { guid, fields } = bloc {
                    if guid == guid_objet {
                        bascule = fields.gameobject_state;
                    }
                }
            }
            if bascule.is_some() {
                break;
            }
        }
        assert_eq!(bascule, Some(if etat_avant == 1 { 0 } else { 1 }), "l'objet 0x{guid_objet:X} n'a pas bascule");
    }
    let mut deplacement = attendre(&mut session, opcodes::SMSG_MONSTER_MOVE);
    let guid_mobile = deplacement.read_packed_guid();
    assert_eq!(guid_mobile >> 48, 0xF130);

    // Les bots : deux joueurs factices nommes, qui bougent et parlent.
    assert_eq!(bots.len(), 2, "{bots:?}");
    session.send(opcodes::CMSG_NAME_QUERY, &bots[0].to_le_bytes()).unwrap();
    let mut nom = attendre(&mut session, opcodes::SMSG_NAME_QUERY_RESPONSE);
    assert_eq!(nom.read_packed_guid(), bots[0]);
    assert_eq!(nom.read_u8(), 0);
    assert_eq!(nom.read_string(), "Aldric");
    let (mut bouge, mut parle) = (false, false);
    for _ in 0..400 {
        let paquet = session.recv().expect("paquet");
        match paquet.opcode {
            opcodes::MSG_MOVE_HEARTBEAT | opcodes::MSG_MOVE_START_FORWARD => {
                let mut p = paquet;
                if let Some((guid, _)) = quest3d_net::world::update_object::parse_incoming_movement(&mut p) {
                    if bots.contains(&guid) {
                        bouge = true;
                    }
                }
            }
            opcodes::SMSG_MESSAGECHAT => {
                if let Some(message) = quest3d_net::world::chat::parse_message_chat(&paquet) {
                    if bots.contains(&message.sender_guid) && !message.text.is_empty() {
                        parle = true;
                    }
                }
            }
            _ => {}
        }
        if bouge && parle {
            break;
        }
    }
    assert!(bouge && parle, "bouge={bouge} parle={parle}");

    // Etape 5 (social) : qui, chuchotement a un bot qui invite en groupe, roster de guilde refuse.
    let qui = quest3d_net::world::social::build_who(1, 80, "", "", "");
    session.send(qui.opcode, &qui.data).unwrap();
    let mut reponse = attendre(&mut session, opcodes::SMSG_WHO);
    let qui = quest3d_net::world::social::parse_who(Packet::with_data(reponse.opcode, std::mem::take(&mut reponse.data))).unwrap();
    assert_eq!(qui.total, 3, "le joueur et deux bots");
    let chuchotement = quest3d_net::world::chat::build_message_chat(7, 7, Some("Aldric"), "invite");
    session.send(chuchotement.opcode, &chuchotement.data).unwrap();
    let invitation = attendre(&mut session, opcodes::SMSG_GROUP_INVITE);
    assert!(matches!(quest3d_net::world::groupe::parse(opcodes::SMSG_GROUP_INVITE, invitation), Some(quest3d_net::world::groupe::EvenementGroupe::Invitation { nom }) if nom == "Aldric"));
    session.send(opcodes::CMSG_GROUP_ACCEPT, &[]).unwrap();
    let liste = attendre(&mut session, opcodes::SMSG_GROUP_LIST);
    assert!(matches!(quest3d_net::world::groupe::parse(opcodes::SMSG_GROUP_LIST, liste), Some(quest3d_net::world::groupe::EvenementGroupe::Liste { chef, membres, .. }) if chef == bots[0] && membres.len() == 1));
    session.send(opcodes::CMSG_GROUP_DISBAND, &[]).unwrap();
    attendre(&mut session, opcodes::SMSG_GROUP_DESTROYED);
    session.send(opcodes::CMSG_GUILD_ROSTER, &[]).unwrap();
    attendre(&mut session, opcodes::SMSG_GUILD_COMMAND_RESULT);
    let mut whois = Packet::new(opcodes::CMSG_WHOIS);
    whois.write_string("Aldric");
    session.send(whois.opcode, &whois.data).unwrap();
    let mut reponse = attendre(&mut session, opcodes::SMSG_WHOIS);
    assert!(reponse.read_string().starts_with("Aldric's account"));
    let mut ping = Packet::new(opcodes::MSG_MINIMAP_PING);
    ping.write_f32(0.25);
    ping.write_f32(-0.5);
    session.send(ping.opcode, &ping.data).unwrap();
    let mut echo = attendre(&mut session, opcodes::MSG_MINIMAP_PING);
    assert_eq!(echo.read_u64(), perso.guid);
    // TSK-984 suite : le navigateur de raids rend les inscrits (les bots et nous).
    let lfr = quest3d_net::world::lfg::build_cmsg_lfr_join(249);
    session.send(lfr.opcode, &lfr.data).unwrap();
    let mut liste = attendre(&mut session, opcodes::SMSG_LFG_UPDATE_LIST);
    let liste = quest3d_net::world::lfg::parse_update_lfg_list(&mut liste).expect("liste LFR");
    assert!(liste.complete && liste.donjon == 249 && liste.joueurs.iter().any(|j| j.guid == perso.guid));

    // Etape 3 : la quete 783 chez le depute Willem, rendue au marechal McBride, qui enchaine la 7.
    let willem = guid_par_entree[&823];
    let mcbride = guid_par_entree[&197];
    let requete = build_questgiver_status_query(willem);
    session.send(requete.opcode, &requete.data).unwrap();
    let mut statut = attendre(&mut session, opcodes::SMSG_QUESTGIVER_STATUS);
    assert_eq!(parse_questgiver_status(&mut statut), Some((willem, 6)));

    let bonjour = build_gossip_hello(willem);
    session.send(bonjour.opcode, &bonjour.data).unwrap();
    let mut menu = attendre(&mut session, opcodes::SMSG_GOSSIP_MESSAGE);
    let menu = parse_gossip_message(&mut menu).unwrap();
    assert_eq!(menu.title_text_id, 50016);
    assert!(menu.quests.iter().any(|q| q.quest_id == 783));

    let demande = build_questgiver_query_quest(willem, 783);
    session.send(demande.opcode, &demande.data).unwrap();
    let mut details = attendre(&mut session, opcodes::SMSG_QUESTGIVER_QUEST_DETAILS);
    let details = parse_quest_details(&mut details).unwrap();
    assert_eq!(details.title, "A Threat Within");
    assert!(details.details.contains("young warrior"));

    let acceptation = build_questgiver_accept_quest(willem, 783);
    session.send(acceptation.opcode, &acceptation.data).unwrap();
    let journal = attendre(&mut session, opcodes::SMSG_UPDATE_OBJECT);
    match parse_update_object(journal).first() {
        Some(ObjectUpdate::Values { guid, fields }) => {
            assert_eq!(*guid, perso.guid);
            assert_eq!(fields.quest_log[0][0], Some(783));
            assert_eq!(fields.quest_log[0][1], Some(1), "terminee des l'acceptation");
        }
        autre => panic!("{autre:?}"),
    }
    attendre(&mut session, opcodes::SMSG_QUESTUPDATE_COMPLETE);

    let requete = build_questgiver_status_query(mcbride);
    session.send(requete.opcode, &requete.data).unwrap();
    let mut statut = attendre(&mut session, opcodes::SMSG_QUESTGIVER_STATUS);
    assert_eq!(parse_questgiver_status(&mut statut), Some((mcbride, 8)));

    let fin = build_questgiver_complete_quest(mcbride, 783);
    session.send(fin.opcode, &fin.data).unwrap();
    let mut offre = attendre(&mut session, opcodes::SMSG_QUESTGIVER_OFFER_REWARD);
    let offre = parse_quest_offer_reward(&mut offre).unwrap();
    assert_eq!((offre.npc_guid, offre.quest_id), (mcbride, 783));

    let choix = build_questgiver_choose_reward(mcbride, 783, 0);
    session.send(choix.opcode, &choix.data).unwrap();
    let mut terminee = attendre(&mut session, opcodes::SMSG_QUESTGIVER_QUEST_COMPLETE);
    assert_eq!(parse_quest_complete(&mut terminee), Some(783));
    attendre(&mut session, opcodes::SMSG_LOG_XPGAIN);
    let mut suivante = attendre(&mut session, opcodes::SMSG_QUESTGIVER_QUEST_DETAILS);
    assert_eq!(parse_quest_details(&mut suivante).unwrap().quest_id, 7, "la quete suivante est proposee aussitot");

    let fiche = build_quest_query(7);
    session.send(fiche.opcode, &fiche.data).unwrap();
    let mut fiche = attendre(&mut session, opcodes::SMSG_QUEST_QUERY_RESPONSE);
    let fiche = parse_quest_query_response(&mut fiche).unwrap();
    assert_eq!((fiche.quest_id, fiche.required_npc_or_go[0]), (7, (6, 8)));

    session.send(opcodes::CMSG_QUERY_QUESTS_COMPLETED, &[]).unwrap();
    let mut terminees = attendre(&mut session, opcodes::SMSG_QUERY_QUESTS_COMPLETED_RESPONSE);
    assert_eq!(terminees.read_u32(), 1);
    assert_eq!(terminees.read_u32(), 783);

    // Etape 4 : au camp des kobolds, la quete 7 acceptee, un kobold est tue, pille, credite.
    let acceptation = build_questgiver_accept_quest(mcbride, 7);
    session.send(acceptation.opcode, &acceptation.data).unwrap();
    attendre(&mut session, opcodes::SMSG_UPDATE_OBJECT);
    battement(&mut session, perso.guid, -8785.0, -165.0, 82.0);
    let mut kobold = None;
    for _ in 0..60 {
        let paquet = attendre(&mut session, opcodes::SMSG_UPDATE_OBJECT);
        for bloc in parse_update_object(paquet) {
            if let ObjectUpdate::Create { object_type: ObjectType::Unit, fields, guid, position } = bloc {
                if fields.entry == Some(6) {
                    let p = position.unwrap();
                    kobold = Some((guid, p.x, p.y, p.z));
                }
            }
        }
        if kobold.is_some() {
            break;
        }
    }
    let (kobold, kx, ky, kz) = kobold.expect("un kobold en vue");
    battement(&mut session, perso.guid, kx + 1.0, ky, kz);
    // TSK-984 suite : un tir automatique sur le kobold, confirme par SMSG_SPELL_GO, puis arrete a la demande.
    let tir = quest3d_net::world::spell::build_cast_spell(0, 75, kobold);
    session.send(tir.opcode, &tir.data).unwrap();
    // L'aggro (SMSG_AI_REACTION) part des le premier tir, avant la melee.
    attendre(&mut session, opcodes::SMSG_AI_REACTION);
    let mut go = attendre(&mut session, opcodes::SMSG_SPELL_GO);
    assert!(matches!(quest3d_net::world::combat::parse_spell_go(&mut go), Some(CombatEvent::SpellGo { spell_id: 75, .. })));
    session.send(opcodes::CMSG_CANCEL_AUTO_REPEAT_SPELL, &[]).unwrap();
    attendre(&mut session, opcodes::SMSG_CANCEL_AUTO_REPEAT);
    let selection = build_set_selection(kobold);
    session.send(selection.opcode, &selection.data).unwrap();
    let attaque = build_attack_swing(kobold);
    session.send(attaque.opcode, &attaque.data).unwrap();
    attendre(&mut session, opcodes::SMSG_ATTACKSTART);
    let (mut coups_donnes, mut coups_recus, mut mort, mut credit, mut xp) = (0, 0, false, None, None);
    let (mut aggro, mut partykill) = (true, false);
    for _ in 0..2000 {
        let paquet = session.recv().expect("paquet");
        match paquet.opcode {
            opcodes::SMSG_AI_REACTION => aggro = true,
            opcodes::SMSG_PARTYKILLLOG => partykill = true,
            opcodes::SMSG_ATTACKERSTATEUPDATE => {
                let mut p = paquet;
                if let Some(CombatEvent::Damage { attacker_guid, .. }) = parse_attacker_state_update(&mut p) {
                    if attacker_guid == perso.guid { coups_donnes += 1 } else { coups_recus += 1 }
                }
            }
            opcodes::SMSG_UPDATE_OBJECT => {
                for bloc in parse_update_object(paquet) {
                    if let ObjectUpdate::Values { guid, fields } = bloc {
                        if guid == kobold && fields.dynamic_flags.is_some_and(|f| f & 0x20 != 0) {
                            mort = true;
                        }
                    }
                }
            }
            opcodes::SMSG_QUESTUPDATE_ADD_KILL => {
                credit = parse_suivi_de_quete(paquet.opcode, paquet);
            }
            opcodes::SMSG_LOG_XPGAIN => {
                let mut p = paquet;
                xp = quest3d_net::world::progression::parse_log_xpgain(&mut p);
            }
            _ => {}
        }
        if mort && credit.is_some() && xp.is_some() {
            break;
        }
    }
    assert!(mort, "le kobold meurt");
    assert!(aggro && partykill, "aggro={aggro} partykill={partykill} (l'aggro est arrive au tir)");
    assert!(coups_donnes >= 3 && coups_recus >= 1, "{coups_donnes} coups donnes, {coups_recus} recus");
    assert_eq!(credit, Some(EvenementDeQuete::Progres { quete: 7, entree: 6, actuel: 1, requis: 8, guid: kobold }));
    let xp = xp.unwrap();
    assert!(xp.par_un_combat && xp.victime == kobold && xp.total >= 50, "{xp:?}");

    let mut pillage = Packet::new(0);
    pillage.write_u64(kobold);
    session.send(opcodes::CMSG_LOOT, &pillage.data).unwrap();
    let mut butin = attendre(&mut session, opcodes::SMSG_LOOT_RESPONSE);
    let butin = parse_loot_response(&mut butin).unwrap();
    assert!(butin.money >= 1 && butin.money <= 5, "{}", butin.money);
    let argent = build_loot_money();
    session.send(argent.opcode, &argent.data).unwrap();
    attendre(&mut session, opcodes::SMSG_LOOT_MONEY_NOTIFY);
    let relache = build_loot_release(kobold);
    session.send(relache.opcode, &relache.data).unwrap();
    attendre(&mut session, opcodes::SMSG_LOOT_RELEASE_RESPONSE);

    // TSK-984 suite 3 : la base de test n'exporte pas `item_template` : l'objet est inconnu.
    let requete_d_objet = quest3d_net::world::name_query::build_item_query(2589, 0);
    session.send(requete_d_objet.opcode, &requete_d_objet.data).unwrap();
    let mut inconnu = attendre(&mut session, opcodes::SMSG_ITEM_QUERY_SINGLE_RESPONSE);
    assert_eq!(inconnu.read_u32(), 2589 | 0x8000_0000);

    // Un gabarit d'objet de la base.
    let mut requete = Packet::new(0);
    requete.write_u32(55);
    requete.write_u64(0);
    session.send(opcodes::CMSG_GAMEOBJECT_QUERY, &requete.data).unwrap();
    let mut gabarit = attendre(&mut session, opcodes::SMSG_GAMEOBJECT_QUERY_RESPONSE);
    let info = quest3d_net::world::name_query::parse_gameobject_query_response(&mut gabarit).expect("gabarit d'objet");
    assert_eq!((info.entry, info.go_type, info.display_id), (55, 2, 14));

    // Ping, puis nom du joueur et gabarit d'une creature de la base Elwynn.
    let mut ping = Packet::new(0);
    ping.write_u32(42);
    ping.write_u32(0);
    session.send(opcodes::CMSG_PING, &ping.data).unwrap();
    let mut pong = attendre(&mut session, opcodes::SMSG_PONG);
    assert_eq!(pong.read_u32(), 42);

    session.send(opcodes::CMSG_NAME_QUERY, &perso.guid.to_le_bytes()).unwrap();
    let mut nom = attendre(&mut session, opcodes::SMSG_NAME_QUERY_RESPONSE);
    assert_eq!(nom.read_packed_guid(), perso.guid);
    assert_eq!(nom.read_u8(), 0);
    assert_eq!(nom.read_string(), "Garde");

    let mut requete = Packet::new(0);
    requete.write_u32(197);
    requete.write_u64(0);
    session.send(opcodes::CMSG_CREATURE_QUERY, &requete.data).unwrap();
    let mut gabarit = attendre(&mut session, opcodes::SMSG_CREATURE_QUERY_RESPONSE);
    assert_eq!(gabarit.read_u32(), 197);
    assert_eq!(gabarit.read_string(), "Marshal McBride");

    // Un battement de coeur loin de tout : la vue se vide ; la deconnexion sauvegarde.
    battement(&mut session, perso.guid, -8900.0, 900.0, 84.0);
    let mut sortis = 0usize;
    for _ in 0..200 {
        let paquet = attendre(&mut session, opcodes::SMSG_UPDATE_OBJECT);
        if let Some(ObjectUpdate::OutOfRange(guids)) = parse_update_object(paquet).first() {
            sortis = guids.len();
            break;
        }
    }
    assert!(sortis >= 10, "{sortis} entites sorties");
    session.send(opcodes::CMSG_LOGOUT_REQUEST, &[]).unwrap();
    attendre(&mut session, opcodes::SMSG_LOGOUT_COMPLETE);

    let texte = std::fs::read_to_string(dossier.join("personnages.json")).expect("fichier sauvegarde");
    let liste: Vec<serde_json::Value> = serde_json::from_str(&texte).unwrap();
    assert_eq!(liste.len(), 1);
    assert_eq!(liste[0]["nom"], "Garde");
    assert_eq!(liste[0]["quetes_terminees"], serde_json::json!([783]));
    assert!(liste[0]["xp"].as_u64().unwrap() > 0);
    assert!((liste[0]["x"].as_f64().unwrap() - -8900.0).abs() < 0.01);
    assert!(liste[0]["argent"].as_u64().unwrap() >= 1, "l'argent du butin est sauvegarde");
    assert_eq!(liste[0]["quetes"][0]["comptes"][0], 1, "le kobold est compte pour la quete 7");

    drop(session);
    serveur.arreter();
    let _ = std::fs::remove_dir_all(&dossier);
}

#[test]
fn un_mauvais_mot_de_passe_ou_un_compte_inconnu_sont_refuses() {
    let dossier = dossier_temporaire("refus");
    let serveur = Serveur::demarrer(config_de_test(&dossier)).expect("serveur");
    match authenticate("127.0.0.1", serveur.port_auth(), "test", "faux").map(|_| ()) {
        Err(AuthError::LogonProofFailed(code)) => assert_eq!(code, 0x05),
        autre => panic!("attendu un refus de preuve, obtenu {autre:?}"),
    }
    match authenticate("127.0.0.1", serveur.port_auth(), "inconnu", "x").map(|_| ()) {
        Err(AuthError::LogonChallengeFailed(code)) => assert_eq!(code, 0x04),
        autre => panic!("attendu un compte inconnu, obtenu {autre:?}"),
    }
    serveur.arreter();
    let _ = std::fs::remove_dir_all(&dossier);
}

/// TSK-990 : un compte entre en jeu avec un personnage neuf ; rend la session et son guid.
fn entrer_en_jeu(serveur: &Serveur, compte: &str, nom: &str) -> (quest3d_net::world::socket::WorldSession, u64) {
    entrer_en_jeu_en(serveur, compte, nom, 1)
}

fn entrer_en_jeu_en(serveur: &Serveur, compte: &str, nom: &str, classe: u8) -> (quest3d_net::world::socket::WorldSession, u64) {
    entrer_en_jeu_complet(serveur, compte, nom, 1, classe)
}

fn entrer_en_jeu_complet(serveur: &Serveur, compte: &str, nom: &str, race: u8, classe: u8) -> (quest3d_net::world::socket::WorldSession, u64) {
    let auth = authenticate("127.0.0.1", serveur.port_auth(), compte, "SECRET").expect("authentification");
    let mut en_attente = connect_and_enum("127.0.0.1", serveur.port_monde(), compte, &auth.session_key, 1).expect("monde");
    let demande = CharCreateRequest { name: nom.into(), race, class: classe, gender: 0, skin: 1, face: 2, hair_style: 3, hair_color: 4, facial_hair: 5 };
    assert_eq!(en_attente.create_character(&demande).expect("creation"), CharCreateResult::Success);
    en_attente.refresh_char_enum().expect("liste");
    let guid = en_attente.characters[0].guid;
    (finish_login(en_attente, guid).expect("entree en jeu"), guid)
}

/// TSK-990 : deux sessions partagent le monde : elles se voient, se voient bouger et voient
/// mourir le meme kobold, tue par la premiere.
#[test]
fn deux_sessions_partagent_le_monde_du_serveur_local() {
    let dossier = dossier_temporaire("deux-sessions");
    let serveur = Serveur::demarrer(config_de_test(&dossier)).expect("serveur");
    let (mut a, guid_a) = entrer_en_jeu(&serveur, "test", "alpha");
    attendre(&mut a, opcodes::SMSG_UPDATE_OBJECT);
    let (mut b, guid_b) = entrer_en_jeu(&serveur, "second", "beta");
    assert_ne!(guid_a, guid_b);

    // B voit A (deja en jeu) ; A voit B arriver.
    let voit = |session: &mut quest3d_net::world::socket::WorldSession, cherche: u64| -> bool {
        for _ in 0..40 {
            let paquet = attendre(session, opcodes::SMSG_UPDATE_OBJECT);
            for bloc in parse_update_object(paquet) {
                if let ObjectUpdate::Create { object_type: ObjectType::Player, guid, fields, .. } = bloc {
                    if guid == cherche {
                        assert!(fields.display_id.is_some() && fields.level.is_some());
                        return true;
                    }
                }
            }
        }
        false
    };
    assert!(voit(&mut b, guid_a), "B ne voit pas A");
    assert!(voit(&mut a, guid_b), "A ne voit pas B");

    // B bouge : A recoit son battement, avec le guid de B.
    battement(&mut b, guid_b, -8940.0, -130.0, 83.5);
    let mut relaye = attendre(&mut a, opcodes::MSG_MOVE_HEARTBEAT);
    assert_eq!(relaye.read_packed_guid(), guid_b);

    // Au camp des kobolds, les deux voient le meme kobold (meme guid).
    battement(&mut a, guid_a, -8785.0, -165.0, 82.0);
    battement(&mut b, guid_b, -8785.0, -166.0, 82.0);
    let kobold_de = |session: &mut quest3d_net::world::socket::WorldSession| -> Option<(u64, f32, f32, f32)> {
        for _ in 0..60 {
            let paquet = attendre(session, opcodes::SMSG_UPDATE_OBJECT);
            for bloc in parse_update_object(paquet) {
                if let ObjectUpdate::Create { object_type: ObjectType::Unit, fields, guid, position } = bloc {
                    if fields.entry == Some(6) {
                        let p = position.unwrap();
                        return Some((guid, p.x, p.y, p.z));
                    }
                }
            }
        }
        None
    };
    let (kobold, kx, ky, kz) = kobold_de(&mut a).expect("un kobold pour A");
    let mut kobold_b = kobold_de(&mut b).expect("un kobold pour B").0;
    // Les blocs partent par paquets de 40 dans l'ordre du peuplement : B peut avoir lu un autre
    // kobold en premier ; on cherche celui de A dans ses paquets suivants.
    for _ in 0..3 {
        if kobold_b == kobold {
            break;
        }
        kobold_b = kobold_de(&mut b).map_or(kobold_b, |k| k.0);
    }
    assert_eq!(kobold_b, kobold, "les deux sessions voient le meme kobold");

    // A tue le kobold, B le voit mourir.
    battement(&mut a, guid_a, kx + 1.0, ky, kz);
    battement(&mut b, guid_b, kx + 2.0, ky, kz);
    let selection = build_set_selection(kobold);
    a.send(selection.opcode, &selection.data).unwrap();
    let attaque = build_attack_swing(kobold);
    a.send(attaque.opcode, &attaque.data).unwrap();
    attendre(&mut a, opcodes::SMSG_ATTACKSTART);
    // B voit le debut de l'attaque de A, puis la mort du kobold.
    let mut debut_vu = false;
    let mut mort_vue = false;
    let mut coups_de_a = 0;
    for _ in 0..3000 {
        let paquet = b.recv().expect("paquet");
        match paquet.opcode {
            opcodes::SMSG_ATTACKSTART => debut_vu = true,
            opcodes::SMSG_ATTACKERSTATEUPDATE => {
                let mut p = paquet;
                if let Some(CombatEvent::Damage { attacker_guid, .. }) = parse_attacker_state_update(&mut p) {
                    if attacker_guid == guid_a {
                        coups_de_a += 1;
                    }
                }
            }
            opcodes::SMSG_UPDATE_OBJECT => {
                for bloc in parse_update_object(paquet) {
                    if let ObjectUpdate::Values { guid, fields } = bloc {
                        if guid == kobold && fields.dynamic_flags.is_some_and(|f| f & 0x20 != 0) {
                            mort_vue = true;
                        }
                    }
                }
            }
            _ => {}
        }
        if mort_vue {
            break;
        }
    }
    assert!(debut_vu && coups_de_a >= 1 && mort_vue, "debut={debut_vu} coups={coups_de_a} mort={mort_vue}");
    // A seule recoit l'experience ; B n'en a pas recu pour ce kobold.
    attendre(&mut a, opcodes::SMSG_LOG_XPGAIN);

    // B se deconnecte : A recoit sa destruction.
    b.send(opcodes::CMSG_LOGOUT_REQUEST, &[]).unwrap();
    attendre(&mut b, opcodes::SMSG_LOGOUT_COMPLETE);
    let mut detruit = attendre(&mut a, opcodes::SMSG_DESTROY_OBJECT);
    assert_eq!(detruit.read_u64(), guid_b);
    drop(serveur);
    let _ = std::fs::remove_dir_all(&dossier);
}

/// TSK-992 : un chasseur entre avec son loup : le familier est rattache a lui (`UNIT_FIELD_SUMMON`,
/// `UNIT_FIELD_SUMMONEDBY`), la barre arrive, le nom se demande et se change, le loup suit, puis
/// il est renvoye ; une seconde session voit le loup apparaitre et disparaitre.
#[test]
fn le_chasseur_du_serveur_local_a_un_familier() {
    use quest3d_net::world::familier::{self as fam, EvenementFamilier, ACT_COMMAND, COMMANDE_RESTER};
    let dossier = dossier_temporaire("familier");
    let serveur = Serveur::demarrer(config_de_test(&dossier)).expect("serveur");
    let (mut temoin, guid_temoin) = entrer_en_jeu(&serveur, "second", "temoin");
    attendre(&mut temoin, opcodes::SMSG_UPDATE_OBJECT);
    let (mut chasseur, guid) = entrer_en_jeu_en(&serveur, "test", "nemrod", 3);

    // Le loup et le `UNIT_FIELD_SUMMON` du maitre, dans le meme paquet.
    let (mut loup, mut numero, mut summon) = (None, None, None);
    for _ in 0..40 {
        let paquet = attendre(&mut chasseur, opcodes::SMSG_UPDATE_OBJECT);
        for bloc in parse_update_object(paquet) {
            match bloc {
                ObjectUpdate::Create { object_type: ObjectType::Unit, guid: g, fields, .. } if fields.pet_number.is_some() => {
                    assert_eq!(fields.summoned_by_lo, Some(guid as u32));
                    loup = Some(g);
                    numero = fields.pet_number;
                }
                ObjectUpdate::Values { guid: g, fields } if g == guid && fields.summon_lo.is_some() => summon = fields.summon_lo,
                _ => {}
            }
        }
        if loup.is_some() && summon.is_some() {
            break;
        }
    }
    let loup = loup.expect("le loup du chasseur");
    assert_eq!(summon, Some(loup as u32));
    assert_eq!(loup >> 48, 0xF140);
    let barre = fam::parse_pet_spells(attendre(&mut chasseur, opcodes::SMSG_PET_SPELLS)).unwrap();
    assert!(barre.active);
    assert_eq!(barre.guid, loup);

    // Le temoin voit le loup arriver.
    let temoin_voit = |session: &mut quest3d_net::world::socket::WorldSession| -> bool {
        for _ in 0..40 {
            for bloc in parse_update_object(attendre(session, opcodes::SMSG_UPDATE_OBJECT)) {
                if let ObjectUpdate::Create { guid: g, .. } = bloc {
                    if g == loup {
                        return true;
                    }
                }
            }
        }
        false
    };
    assert!(temoin_voit(&mut temoin), "le temoin ne voit pas le loup");

    // Nom, renommage (refus puis accord).
    let q = fam::build_pet_name_query(numero.unwrap(), loup);
    chasseur.send(q.opcode, &q.data).unwrap();
    let r = attendre(&mut chasseur, opcodes::SMSG_PET_NAME_QUERY_RESPONSE);
    assert_eq!(fam::parse_familier(r.opcode, r), Some(EvenementFamilier::NomDuFamilier { numero: numero.unwrap(), nom: "Loup".into() }));
    let r = fam::build_pet_rename(loup, "x");
    chasseur.send(r.opcode, &r.data).unwrap();
    attendre(&mut chasseur, opcodes::SMSG_PET_NAME_INVALID);
    let r = fam::build_pet_rename(loup, "rex");
    chasseur.send(r.opcode, &r.data).unwrap();
    let r = attendre(&mut chasseur, opcodes::SMSG_PET_NAME_QUERY_RESPONSE);
    assert_eq!(fam::parse_familier(r.opcode, r), Some(EvenementFamilier::NomDuFamilier { numero: numero.unwrap(), nom: "Rex".into() }));

    // Le maitre s'eloigne : le loup court derriere lui, et le temoin le voit courir.
    battement(&mut chasseur, guid, -8900.0, -132.0, 83.5);
    let mut course = attendre(&mut chasseur, opcodes::SMSG_MONSTER_MOVE);
    assert_eq!(course.read_packed_guid(), loup);
    let mut vue = attendre(&mut temoin, opcodes::SMSG_MONSTER_MOVE);
    assert_eq!(vue.read_packed_guid(), loup);

    // Ordre « rester » : mode renvoye ; ordre d'attaque sur une cible inconnue : retour d'action.
    let ordre = quest3d_net::world::spell::build_pet_action(loup, fam::bouton(COMMANDE_RESTER, ACT_COMMAND), 0);
    chasseur.send(ordre.opcode, &ordre.data).unwrap();
    let mode = fam::parse_pet_mode(attendre(&mut chasseur, opcodes::SMSG_PET_MODE)).unwrap();
    assert_eq!(mode.commande, COMMANDE_RESTER as u8);
    let ordre = quest3d_net::world::spell::build_pet_action(loup, fam::bouton(fam::COMMANDE_ATTAQUER, ACT_COMMAND), 0xF130_0000_0001);
    chasseur.send(ordre.opcode, &ordre.data).unwrap();
    attendre(&mut chasseur, opcodes::SMSG_PET_ACTION_FEEDBACK);

    // TSK-997 : la barre se reorganise (Morsure en case 5), l'attaque s'arrete, les infos se redemandent.
    let s = fam::build_pet_set_action(loup, &[(4, fam::bouton(17253, fam::ACT_ENABLED)), (3, 0)]);
    chasseur.send(s.opcode, &s.data).unwrap();
    let barre = fam::parse_pet_spells(attendre(&mut chasseur, opcodes::SMSG_PET_SPELLS)).unwrap();
    assert_eq!((fam::bouton_id(barre.boutons[4]), barre.boutons[3]), (17253, 0));
    let s = fam::build_pet_stop_attack(loup);
    chasseur.send(s.opcode, &s.data).unwrap();
    let mode = fam::parse_pet_mode(attendre(&mut chasseur, opcodes::SMSG_PET_MODE)).unwrap();
    assert_eq!(mode.commande, fam::COMMANDE_SUIVRE as u8);
    chasseur.send(opcodes::CMSG_REQUEST_PET_INFO, &[]).unwrap();
    assert!(fam::parse_pet_spells(attendre(&mut chasseur, opcodes::SMSG_PET_SPELLS)).unwrap().active);

    // TSK-992 suite : au camp des kobolds, l'ordre d'attaque fait mordre le loup ; le temoin voit le coup.
    battement(&mut chasseur, guid, -8785.0, -165.0, 82.0);
    battement(&mut temoin, guid_temoin, -8785.0, -166.0, 82.0);
    let kobold = (0..60)
        .find_map(|_| {
            parse_update_object(attendre(&mut chasseur, opcodes::SMSG_UPDATE_OBJECT)).into_iter().find_map(|bloc| match bloc {
                ObjectUpdate::Create { object_type: ObjectType::Unit, fields, guid, .. } if fields.entry == Some(6) => Some(guid),
                _ => None,
            })
        })
        .expect("un kobold pour le chasseur");
    let ordre = quest3d_net::world::spell::build_pet_action(loup, fam::bouton(fam::COMMANDE_ATTAQUER, ACT_COMMAND), kobold);
    chasseur.send(ordre.opcode, &ordre.data).unwrap();
    attendre(&mut chasseur, opcodes::SMSG_PET_ACTION_SOUND);
    for session in [&mut chasseur, &mut temoin] {
        let coup = parse_attacker_state_update(&mut attendre(session, opcodes::SMSG_ATTACKERSTATEUPDATE));
        assert!(matches!(coup, Some(CombatEvent::Damage { attacker_guid, victim_guid, total_damage, .. }) if attacker_guid == loup && victim_guid == kobold && total_damage > 0), "{coup:?}");
    }
    let s = fam::build_pet_stop_attack(loup);
    chasseur.send(s.opcode, &s.data).unwrap();
    attendre(&mut chasseur, opcodes::SMSG_PET_MODE);

    // Renvoi : son, destruction, barre videe ; le temoin voit le loup detruit.
    chasseur.send(opcodes::CMSG_PET_ABANDON, &[]).unwrap();
    attendre(&mut chasseur, opcodes::SMSG_PET_DISMISS_SOUND);
    let mut detruit = attendre(&mut chasseur, opcodes::SMSG_DESTROY_OBJECT);
    assert_eq!(detruit.read_u64(), loup);
    assert!(!fam::parse_pet_spells(attendre(&mut chasseur, opcodes::SMSG_PET_SPELLS)).unwrap().active);
    let mut detruit = attendre(&mut temoin, opcodes::SMSG_DESTROY_OBJECT);
    assert_eq!(detruit.read_u64(), loup);

    // TSK-992 suite : le nom « Rex » est sauve avec le personnage : a la reconnexion, le loup le porte.
    drop(chasseur);
    let auth = authenticate("127.0.0.1", serveur.port_auth(), "test", "SECRET").expect("authentification");
    let en_attente = connect_and_enum("127.0.0.1", serveur.port_monde(), "test", &auth.session_key, 1).expect("monde");
    let mut chasseur = finish_login(en_attente, guid).expect("retour en jeu");
    let q = fam::build_pet_name_query(numero.unwrap(), loup);
    chasseur.send(q.opcode, &q.data).unwrap();
    let r = attendre(&mut chasseur, opcodes::SMSG_PET_NAME_QUERY_RESPONSE);
    assert_eq!(fam::parse_familier(r.opcode, r), Some(EvenementFamilier::NomDuFamilier { numero: numero.unwrap(), nom: "Rex".into() }));
}

/// TSK-990 suite : un compte dont un personnage est deja en jeu ne peut pas en faire entrer un
/// second ; le refus est `SMSG_CHARACTER_LOGIN_FAILED` et `finish_login` le rapporte.
#[test]
fn le_serveur_local_refuse_un_second_personnage_du_meme_compte() {
    let dossier = dossier_temporaire("double-compte");
    let serveur = Serveur::demarrer(config_de_test(&dossier)).expect("serveur");
    let (_premier, _guid) = entrer_en_jeu(&serveur, "test", "premier");
    let auth = authenticate("127.0.0.1", serveur.port_auth(), "test", "SECRET").expect("authentification");
    let mut en_attente = connect_and_enum("127.0.0.1", serveur.port_monde(), "test", &auth.session_key, 1).expect("monde");
    let demande = CharCreateRequest { name: "second".into(), race: 1, class: 1, gender: 0, skin: 1, face: 2, hair_style: 3, hair_color: 4, facial_hair: 5 };
    assert_eq!(en_attente.create_character(&demande).expect("creation"), CharCreateResult::Success);
    en_attente.refresh_char_enum().expect("liste");
    let second = en_attente.characters.iter().find(|c| c.name.eq_ignore_ascii_case("second")).expect("second personnage").guid;
    match finish_login(en_attente, second) {
        Err(quest3d_net::world::socket::WorldError::LoginRefuse(code)) => assert_eq!(code, 0x42),
        autre => panic!("entree acceptee ou autre erreur : {:?}", autre.err()),
    }
}

/// TSK-993 : a l'entree, le serveur local envoie les tutoriels, le message du jour, les fonctions et
/// la version du cache ; l'heure Unix repond a `CMSG_QUERY_TIME` ; un ticket MJ recoit une reponse
/// (statut, texte, bouton, chuchotement MJ) et se clot ; un tutoriel vu est sauve.
#[test]
fn le_serveur_local_parle_au_joueur_et_repond_aux_tickets() {
    use quest3d_net::world::systeme::{self as sys, EvenementSysteme as S};
    let dossier = dossier_temporaire("systeme");
    let serveur = Serveur::demarrer(config_de_test(&dossier)).expect("serveur");
    let (mut session, _guid) = entrer_en_jeu(&serveur, "test", "bavard");
    let lire = |p: Packet| sys::parse_systeme(p.opcode, p);
    assert!(matches!(lire(attendre(&mut session, opcodes::SMSG_TUTORIAL_FLAGS)), Some(S::Tutoriels(_))));
    let motd = lire(attendre(&mut session, opcodes::SMSG_MOTD));
    assert!(matches!(motd, Some(S::Motd(ref l)) if l[0].starts_with("Bienvenue")), "{motd:?}");
    assert_eq!(lire(attendre(&mut session, opcodes::SMSG_FEATURE_SYSTEM_STATUS)), Some(S::Fonctions { plaintes: 2, voix: false }));
    assert_eq!(lire(attendre(&mut session, opcodes::SMSG_CLIENTCACHE_VERSION)), Some(S::VersionDuCache(12340)));

    let q = sys::build_query_time();
    session.send(q.opcode, &q.data).unwrap();
    assert!(matches!(lire(attendre(&mut session, opcodes::SMSG_QUERY_TIME_RESPONSE)), Some(S::HeureDuServeur { unix, prochaine_remise }) if unix > 1_700_000_000 && prochaine_remise <= 86_400));
    let r = sys::build_realm_split(0xFFFF_FFFF);
    session.send(r.opcode, &r.data).unwrap();
    assert_eq!(lire(attendre(&mut session, opcodes::SMSG_REALM_SPLIT)), Some(S::SeparationDeRoyaume { etat: 0, date: "01/01/01".into() }));

    // Ticket MJ.
    let t = quest3d_net::world::ticket::build_create(0, -8949.0, -132.0, 83.5, "Je suis coince dans un mur.");
    session.send(t.opcode, &t.data).unwrap();
    let mut cree = attendre(&mut session, opcodes::SMSG_GMTICKET_CREATE);
    assert_eq!(cree.read_u32(), 2);
    assert_eq!(lire(attendre(&mut session, opcodes::SMSG_GM_TICKET_STATUS_UPDATE)), Some(S::StatutDuTicket(sys::TICKET_MIS_A_JOUR)));
    match lire(attendre(&mut session, opcodes::SMSG_GMRESPONSE_RECEIVED)) {
        Some(S::ReponseDuMJ { texte_du_ticket, reponses, .. }) => {
            assert_eq!(texte_du_ticket, "Je suis coince dans un mur.");
            assert!(reponses.len() >= 2 && reponses[1].contains("coince"), "{reponses:?}");
        }
        autre => panic!("{autre:?}"),
    }
    assert_eq!(lire(attendre(&mut session, opcodes::SMSG_GMRESPONSE_STATUS_UPDATE)), Some(S::BoutonDeReponseDuMJ(true)));
    let mj = quest3d_net::world::chat::parse_gm_message_chat(&attendre(&mut session, opcodes::SMSG_GM_MESSAGECHAT)).expect("chuchotement du MJ");
    assert_eq!(mj.sender_name.as_deref(), Some("Mj"));
    assert!(mj.tag & quest3d_net::world::chat::CHAT_TAG_GM != 0);
    let g = quest3d_net::world::ticket::build_get();
    session.send(g.opcode, &g.data).unwrap();
    let ouvert = quest3d_net::world::ticket::parse(opcodes::SMSG_GMTICKET_GETTICKET, attendre(&mut session, opcodes::SMSG_GMTICKET_GETTICKET));
    assert!(matches!(ouvert, Some(quest3d_net::world::ticket::EvenementTicket::Ticket(Some(ref t))) if t.texte.starts_with("Je suis")), "{ouvert:?}");
    let r = sys::build_gmresponse_resolve();
    session.send(r.opcode, &r.data).unwrap();
    assert_eq!(lire(attendre(&mut session, opcodes::SMSG_GMRESPONSE_STATUS_UPDATE)), Some(S::BoutonDeReponseDuMJ(false)));
    assert_eq!(lire(attendre(&mut session, opcodes::SMSG_GM_TICKET_STATUS_UPDATE)), Some(S::StatutDuTicket(sys::TICKET_FERME)));
    session.send(g.opcode, &g.data).unwrap();
    assert_eq!(quest3d_net::world::ticket::parse(opcodes::SMSG_GMTICKET_GETTICKET, attendre(&mut session, opcodes::SMSG_GMTICKET_GETTICKET)), Some(quest3d_net::world::ticket::EvenementTicket::Ticket(None)));

    // Un tutoriel vu, puis sauve a la deconnexion.
    let f = sys::build_tutorial_flag(5);
    session.send(f.opcode, &f.data).unwrap();
    session.send(opcodes::CMSG_LOGOUT_REQUEST, &[]).unwrap();
    attendre(&mut session, opcodes::SMSG_LOGOUT_COMPLETE);
    let (mut session, _) = {
        let auth = authenticate("127.0.0.1", serveur.port_auth(), "test", "SECRET").expect("authentification");
        let mut en_attente = connect_and_enum("127.0.0.1", serveur.port_monde(), "test", &auth.session_key, 1).expect("monde");
        en_attente.refresh_char_enum().expect("liste");
        let guid = en_attente.characters[0].guid;
        (finish_login(en_attente, guid).expect("retour en jeu"), guid)
    };
    assert_eq!(lire(attendre(&mut session, opcodes::SMSG_TUTORIAL_FLAGS)), Some(S::Tutoriels([1 << 5, 0, 0, 0, 0, 0, 0, 0])));
}

/// TSK-994 : le serveur local nomme un objet par `CMSG_ITEM_NAME_QUERY`, refuse la vente d'un objet
/// que le joueur n'a pas, ignore l'usage d'un objet inconnu.
#[test]
fn le_serveur_local_nomme_et_vend_les_objets() {
    use quest3d_net::world::inventaire::{self as inv, EvenementInventaire as I};
    let dossier = dossier_temporaire("objets");
    let serveur = Serveur::demarrer(config_de_test(&dossier)).expect("serveur");
    let (mut session, guid) = entrer_en_jeu(&serveur, "test", "marchand");
    attendre(&mut session, opcodes::SMSG_UPDATE_OBJECT);
    let q = inv::build_item_name_query(2092, 0);
    session.send(q.opcode, &q.data).unwrap();
    let r = attendre(&mut session, opcodes::SMSG_ITEM_NAME_QUERY_RESPONSE);
    match inv::parse_inventaire(r.opcode, r) {
        Some(I::NomDObjet { entree: 2092, nom, .. }) => assert!(!nom.is_empty()),
        autre => panic!("{autre:?}"),
    }
    let objet_fictif = 0x4000_0000_0000_0000 | ((guid & 0xFFFF_FFFF) << 8) | 9;
    let v = quest3d_net::world::vendor::build_sell_item(0xF130_0000_0001, objet_fictif, 1);
    session.send(v.opcode, &v.data).unwrap();
    let r = attendre(&mut session, opcodes::SMSG_SELL_ITEM);
    assert_eq!(inv::parse_inventaire(r.opcode, r), Some(I::Vente { marchand: 0xF130_0000_0001, objet: objet_fictif, resultat: inv::VENTE_OBJET_INTROUVABLE }));

    // TSK-994 suite 3 : sans `item_template` dans la base de test, le catalogue est vide ; un achat
    // y est refuse, un remboursement d'un objet jamais achete aussi.
    let l = quest3d_net::world::vendor::build_list_inventory(0xF130_0000_0001);
    session.send(l.opcode, &l.data).unwrap();
    let liste = quest3d_net::world::vendor::parse_list_inventory(attendre(&mut session, opcodes::SMSG_LIST_INVENTORY)).expect("catalogue");
    assert!(liste.items.is_empty());
    let a = quest3d_net::world::vendor::build_buy_item_in_slot(0xF130_0000_0001, 25, 1, 1);
    session.send(a.opcode, &a.data).unwrap();
    let mut refus = attendre(&mut session, opcodes::SMSG_BUY_FAILED);
    let _ = refus.read_u64();
    assert_eq!((refus.read_u32(), refus.read_u8()), (25, 0));
    let r = inv::build_item_refund(objet_fictif);
    session.send(r.opcode, &r.data).unwrap();
    let r = attendre(&mut session, opcodes::SMSG_ITEM_REFUND_RESULT);
    assert!(matches!(inv::parse_inventaire(r.opcode, r), Some(I::ResultatDeRemboursement { erreur: 10, .. })));
}

/// TSK-995 : une aire visitee pour la premiere fois rapporte de l'experience d'exploration (une
/// seule fois) ; sans cadavre, `MSG_CORPSE_QUERY` repond « aucun » ; le cabrage de monture d'une
/// session est vu de l'autre.
#[test]
fn le_serveur_local_recompense_l_exploration_et_relaie_le_cabrage() {
    use quest3d_net::world::joueur::{self as jr, EvenementJoueur as J};
    let dossier = dossier_temporaire("joueur");
    let serveur = Serveur::demarrer(config_de_test(&dossier)).expect("serveur");
    let (mut a, guid_a) = entrer_en_jeu(&serveur, "test", "explorateur");
    attendre(&mut a, opcodes::SMSG_UPDATE_OBJECT);
    let (mut b, _guid_b) = entrer_en_jeu(&serveur, "second", "spectateur");
    attendre(&mut b, opcodes::SMSG_UPDATE_OBJECT);

    a.send(opcodes::CMSG_ZONEUPDATE, &12u32.to_le_bytes()).unwrap();
    let r = attendre(&mut a, opcodes::SMSG_EXPLORATION_EXPERIENCE);
    assert!(matches!(jr::parse_joueur(r.opcode, r), Some(J::Exploration { aire: 12, xp }) if xp > 0));
    attendre(&mut a, opcodes::SMSG_UPDATE_OBJECT);
    // La meme aire une seconde fois : rien ; une autre : de nouveau.
    a.send(opcodes::CMSG_ZONEUPDATE, &12u32.to_le_bytes()).unwrap();
    a.send(opcodes::CMSG_ZONEUPDATE, &9u32.to_le_bytes()).unwrap();
    let r = attendre(&mut a, opcodes::SMSG_EXPLORATION_EXPERIENCE);
    assert!(matches!(jr::parse_joueur(r.opcode, r), Some(J::Exploration { aire: 9, .. })));

    a.send(opcodes::MSG_CORPSE_QUERY, &[]).unwrap();
    let r = attendre(&mut a, opcodes::MSG_CORPSE_QUERY);
    assert_eq!(jr::parse_joueur(r.opcode, r), Some(J::Cadavre(None)));

    a.send(opcodes::CMSG_MOUNTSPECIAL_ANIM, &[]).unwrap();
    let r = attendre(&mut b, opcodes::SMSG_MOUNTSPECIAL_ANIM);
    assert_eq!(jr::parse_joueur(r.opcode, r), Some(J::AnimationDeMonture(guid_a)));
}

/// TSK-995 suite 3 : le serveur local monte le joueur (resultat, modele vu du second client),
/// le fait descendre, tend une ligne (flotteur, morsure, poisson) et montre un point d'interet
/// de dialogue.
#[test]
fn le_serveur_local_monte_peche_et_montre_un_point_d_interet() {
    use quest3d_net::world::joueur::{self as jr, EvenementJoueur as J};
    use quest3d_net::world::spell::build_cast_spell;
    let dossier = dossier_temporaire("monture-peche");
    let serveur = Serveur::demarrer(config_de_test(&dossier)).expect("serveur");
    let (mut a, guid_a) = entrer_en_jeu(&serveur, "test", "cavalier");
    attendre(&mut a, opcodes::SMSG_UPDATE_OBJECT);
    let (mut b, _guid_b) = entrer_en_jeu(&serveur, "second", "badaud");
    attendre(&mut b, opcodes::SMSG_UPDATE_OBJECT);

    // Monture : le resultat au cavalier, le modele de monture au badaud ; descente.
    let c = build_cast_spell(1, 458, 0);
    a.send(c.opcode, &c.data).unwrap();
    let r = attendre(&mut a, opcodes::SMSG_MOUNTRESULT);
    assert_eq!(jr::parse_joueur(r.opcode, r), Some(J::ResultatDeMonture(10)));
    let mut monte = false;
    for _ in 0..20 {
        for bloc in parse_update_object(attendre(&mut b, opcodes::SMSG_UPDATE_OBJECT)) {
            if let ObjectUpdate::Values { guid, fields } = bloc {
                if guid == guid_a && fields.mount_display_id == Some(2404) {
                    monte = true;
                }
            }
        }
        if monte {
            break;
        }
    }
    assert!(monte, "le badaud ne voit pas la monture");
    a.send(opcodes::CMSG_CANCEL_MOUNT_AURA, &[]).unwrap();
    let r = attendre(&mut a, opcodes::SMSG_DISMOUNT);
    assert_eq!(jr::parse_joueur(r.opcode, r), Some(J::Descente(guid_a)));

    // Peche : le flotteur apparait, mord, et se releve avec un poisson.
    let c = build_cast_spell(1, 7620, 0);
    a.send(c.opcode, &c.data).unwrap();
    attendre(&mut a, opcodes::SMSG_SPELL_GO);
    let mut flotteur = None;
    for _ in 0..20 {
        for bloc in parse_update_object(attendre(&mut a, opcodes::SMSG_UPDATE_OBJECT)) {
            if let ObjectUpdate::Create { object_type: ObjectType::GameObject, guid, fields, .. } = bloc {
                if fields.entry == Some(35591) {
                    flotteur = Some(guid);
                }
            }
        }
        if flotteur.is_some() {
            break;
        }
    }
    let flotteur = flotteur.expect("le flotteur");
    let mut anim = attendre(&mut a, opcodes::SMSG_GAMEOBJECT_CUSTOM_ANIM);
    assert_eq!(anim.read_u64(), flotteur, "ca mord");
    a.send(opcodes::CMSG_GAMEOBJ_USE, &flotteur.to_le_bytes()).unwrap();
    let mut detruit = attendre(&mut a, opcodes::SMSG_DESTROY_OBJECT);
    assert_eq!(detruit.read_u64(), flotteur);
    let mut poisson = attendre(&mut a, opcodes::SMSG_ITEM_PUSH_RESULT);
    let _ = poisson.read_u64();
    let _ = (poisson.read_u32(), poisson.read_u32(), poisson.read_u32(), poisson.read_u8(), poisson.read_u32());
    assert_eq!(poisson.read_u32(), 6291, "un poisson dans le sac");

    // Point d'interet : « The inn » d'un garde de Hurlevent vise l'aubergiste le plus proche.
    let garde = 0xF130_0000_0000_0000u64 | (68u64 << 24) | 2473;
    let o = quest3d_net::world::gossip::build_gossip_select_option(garde, 435, 4, None);
    a.send(o.opcode, &o.data).unwrap();
    let r = attendre(&mut a, opcodes::SMSG_GOSSIP_POI);
    assert!(matches!(jr::parse_joueur(r.opcode, r), Some(J::PointDInteret { nom, x, .. }) if nom == "The inn" && x < -8000.0));
}

/// TSK-992 suite 2 : Apprivoiser une bete : refuse tant que le loup est la, puis une dinde
/// sauvage devient le familier (entree, modele, nom) et le reste apres reconnexion ; un humanoide
/// est refuse.
#[test]
fn le_chasseur_du_serveur_local_apprivoise_une_dinde() {
    use quest3d_net::world::familier::{self as fam, EvenementFamilier};
    use quest3d_net::world::spell::build_cast_spell;
    let dossier = dossier_temporaire("apprivoisement");
    // TSK-1064 : la dinde sauvage appartient a la Bienfaisance du pelerin (evenement 26).
    let serveur = Serveur::demarrer(Config { evenements: vec![26], ..config_de_test(&dossier) }).expect("serveur");
    let (mut chasseur, guid) = entrer_en_jeu_en(&serveur, "test", "dompteur", 3);
    let dinde = 0xF130_0000_0000_0000u64 | (32820u64 << 24) | 241931;
    let kobold = 0xF130_0000_0000_0000u64 | (6u64 << 24) | 1;
    let lire = |p: Packet| fam::parse_familier(p.opcode, p);

    // Le loup de depart est la : refus « un autre familier est actif ».
    let c = build_cast_spell(1, 1515, dinde);
    chasseur.send(c.opcode, &c.data).unwrap();
    assert_eq!(lire(attendre(&mut chasseur, opcodes::SMSG_PET_TAME_FAILURE)), Some(EvenementFamilier::EchecDApprivoisement(5)));
    chasseur.send(opcodes::CMSG_PET_ABANDON, &[]).unwrap();
    attendre(&mut chasseur, opcodes::SMSG_PET_DISMISS_SOUND);

    // Un kobold ne s'apprivoise pas ; la dinde si.
    let c = build_cast_spell(1, 1515, kobold);
    chasseur.send(c.opcode, &c.data).unwrap();
    assert_eq!(lire(attendre(&mut chasseur, opcodes::SMSG_PET_TAME_FAILURE)), Some(EvenementFamilier::EchecDApprivoisement(4)));
    let c = build_cast_spell(1, 1515, dinde);
    chasseur.send(c.opcode, &c.data).unwrap();
    let cherche_la_dinde = |session: &mut quest3d_net::world::socket::WorldSession| -> Option<(u64, u32)> {
        for _ in 0..40 {
            for bloc in parse_update_object(attendre(session, opcodes::SMSG_UPDATE_OBJECT)) {
                if let ObjectUpdate::Create { object_type: ObjectType::Unit, guid: g, fields, .. } = bloc {
                    if fields.pet_number.is_some() && fields.entry == Some(32820) {
                        return Some((g, fields.display_id.unwrap_or(0)));
                    }
                }
            }
        }
        None
    };
    let (familier, modele) = cherche_la_dinde(&mut chasseur).expect("la dinde apprivoisee");
    assert_eq!((familier >> 48, modele), (0xF140, 21774));
    assert!(fam::parse_pet_spells(attendre(&mut chasseur, opcodes::SMSG_PET_SPELLS)).unwrap().active);
    let q = fam::build_pet_name_query((guid & 0xFFFF_FFFF) as u32, familier);
    chasseur.send(q.opcode, &q.data).unwrap();
    let r = attendre(&mut chasseur, opcodes::SMSG_PET_NAME_QUERY_RESPONSE);
    assert!(matches!(lire(r), Some(EvenementFamilier::NomDuFamilier { nom, .. }) if nom == "Wild Turkey"));

    // Reconnexion : la dinde revient.
    drop(chasseur);
    let auth = authenticate("127.0.0.1", serveur.port_auth(), "test", "SECRET").expect("authentification");
    let en_attente = connect_and_enum("127.0.0.1", serveur.port_monde(), "test", &auth.session_key, 1).expect("monde");
    let mut chasseur = finish_login(en_attente, guid).expect("retour en jeu");
    assert!(cherche_la_dinde(&mut chasseur).is_some(), "la dinde n'est pas revenue");
}

/// TSK-998 : les services de personnage du serveur local : `.rename` dit en jeu marque le
/// personnage, la selection le montre a renommer, `CMSG_CHAR_RENAME` l'applique (une fois) ;
/// `.customize` puis `CMSG_CHAR_CUSTOMIZE` change l'apparence ; `.changefaction` refuse une race du
/// meme camp et accepte un orc ; les noms declines se posent en jeu.
#[test]
fn le_serveur_local_renomme_personnalise_et_change_de_faction() {
    use quest3d_net::world::personnage::{self as pe, Apparence, EvenementPersonnage as E};
    let dossier = dossier_temporaire("services-personnage");
    let serveur = Serveur::demarrer(config_de_test(&dossier)).expect("serveur");
    let (mut session, guid) = entrer_en_jeu(&serveur, "test", "ancien");
    let dire = |session: &mut quest3d_net::world::socket::WorldSession, texte: &str| {
        let m = quest3d_net::world::chat::build_message_chat(1, 7, None, texte);
        session.send(m.opcode, &m.data).unwrap();
        let r = quest3d_net::world::chat::parse_message_chat(&attendre(session, opcodes::SMSG_MESSAGECHAT)).expect("reponse");
        r.text
    };
    assert!(dire(&mut session, ".rename").contains("renommage"));
    assert!(dire(&mut session, ".customize").contains("personnalisation"));
    assert!(dire(&mut session, ".changefaction").contains("faction"));
    assert!(dire(&mut session, ".bidule").contains("inconnue"));
    let d = pe::build_set_player_declined_names(guid, &["Anciena".into(), "Ancienu".into()]);
    session.send(d.opcode, &d.data).unwrap();
    let r = attendre(&mut session, opcodes::SMSG_SET_PLAYER_DECLINED_NAMES_RESULT);
    assert_eq!(pe::parse_personnage(r.opcode, r), Some(E::NomsDeclinesPoses { resultat: 0, guid }));
    session.send(opcodes::CMSG_LOGOUT_REQUEST, &[]).unwrap();
    attendre(&mut session, opcodes::SMSG_LOGOUT_COMPLETE);
    drop(session);

    let auth = authenticate("127.0.0.1", serveur.port_auth(), "test", "SECRET").expect("authentification");
    let mut en_attente = connect_and_enum("127.0.0.1", serveur.port_monde(), "test", &auth.session_key, 1).expect("monde");
    let c = en_attente.characters.iter().find(|c| c.guid == guid).expect("personnage").clone();
    assert_eq!(c.flags & pe::DRAPEAU_RENOMMAGE, pe::DRAPEAU_RENOMMAGE, "a renommer");
    assert_eq!(c.customization, pe::PERSONNALISATION_APPARENCE | pe::PERSONNALISATION_FACTION);
    assert!(matches!(en_attente.rename_character(guid, "x").unwrap(), E::Renomme { code: pe::NOM_TROP_COURT, .. }));
    assert_eq!(en_attente.rename_character(guid, "nouveau").unwrap(), E::Renomme { code: 0, guid, nom: "Nouveau".into() });
    assert!(matches!(en_attente.rename_character(guid, "encore").unwrap(), E::Renomme { code: pe::CREATION_ERREUR, .. }), "une seule fois");
    let a = Apparence { sexe: 1, peau: 3, visage: 2, coiffure: 4, couleur: 5, pilosite: 1 };
    assert_eq!(en_attente.customize_character(guid, "Nouveau", &a).unwrap(), E::Personnalise { code: 0, guid, nom: "Nouveau".into(), apparence: a });
    assert!(matches!(en_attente.change_faction_or_race(true, guid, "Nouveau", &a, 3).unwrap(), E::FactionOuRaceChangee { code: pe::CREATION_ERREUR, .. }), "un nain est du meme camp");
    assert_eq!(en_attente.change_faction_or_race(true, guid, "Nouveau", &a, 2).unwrap(), E::FactionOuRaceChangee { code: 0, guid, nom: "Nouveau".into(), apparence: a, race: 2 });
    en_attente.refresh_char_enum().unwrap();
    let c = en_attente.characters.iter().find(|c| c.guid == guid).unwrap();
    assert_eq!((c.name.as_str(), c.race, c.gender, c.skin, c.flags, c.customization, c.map_id), ("Nouveau", 2, 1, 3, 0, 0, 1), "orc, au point de depart des orcs, plus rien a proposer");
}

/// TSK-993 suite 3 : horloge a l'entree, ready check sans groupe, chuchotement a un autre joueur
/// (recu par lui, echo a l'emetteur), mauvaise faction vers un orc, arrivee et depart d'un canal
/// diffuses aux autres (`USERLIST_*`).
#[test]
fn le_serveur_local_chuchote_entre_joueurs_et_diffuse_les_canaux() {
    use quest3d_net::world::chat::{build_message_chat, parse_message_chat};
    use quest3d_net::world::systeme::{self as sys, EvenementSysteme as S, ListeDUtilisateurs};
    let dossier = dossier_temporaire("chuchotement");
    let serveur = Serveur::demarrer(config_de_test(&dossier)).expect("serveur");
    let (mut a, guid_a) = entrer_en_jeu(&serveur, "test", "bavard");
    assert!(matches!(sys::parse_systeme(opcodes::SMSG_SERVERTIME, attendre(&mut a, opcodes::SMSG_SERVERTIME)), Some(S::HorlogeDuServeur(_))));
    let (mut b, _guid_b) = entrer_en_jeu(&serveur, "second", "ecouteur");
    attendre(&mut b, opcodes::SMSG_UPDATE_OBJECT);

    a.send(opcodes::MSG_RAID_READY_CHECK, &[]).unwrap();
    attendre(&mut a, opcodes::SMSG_RAID_READY_CHECK_ERROR);

    // A chuchote a B : B le recoit, A en a l'echo.
    let m = build_message_chat(7, 7, Some("Ecouteur"), "Bonjour !");
    a.send(m.opcode, &m.data).unwrap();
    let recu = parse_message_chat(&attendre(&mut b, opcodes::SMSG_MESSAGECHAT)).expect("chuchotement");
    assert_eq!((recu.chat_type, recu.sender_guid, recu.text.as_str()), (7, guid_a, "Bonjour !"));
    let echo = parse_message_chat(&attendre(&mut a, opcodes::SMSG_MESSAGECHAT)).expect("echo");
    assert_eq!((echo.chat_type, echo.text.as_str()), (9, "Bonjour !"));

    // Un orc entre en jeu depuis un autre compte : A ne peut pas lui parler.
    let (mut orc, _) = entrer_en_jeu_complet(&serveur, "troisieme", "grunt", 2, 1);
    // Son entree est finie quand il repond au ping (la session n'est enregistree qu'a la fin).
    orc.send(opcodes::CMSG_PING, &[1, 0, 0, 0, 0, 0, 0, 0]).unwrap();
    attendre(&mut orc, opcodes::SMSG_PONG);
    let m = build_message_chat(7, 7, Some("Grunt"), "Lok'tar ?");
    a.send(m.opcode, &m.data).unwrap();
    attendre(&mut a, opcodes::SMSG_CHAT_WRONG_FACTION);

    // B est membre du canal libre « Amis » ; A le rejoint puis le quitte : B voit l'ajout et le
    // retrait (TSK-1000 : un canal libre previent ses membres, un canal constant ceux qui le
    // surveillent par `CMSG_SET_CHANNEL_WATCH`).
    use quest3d_net::world::canaux::{construire_ordre_canal, OrdreCanal};
    let j = construire_ordre_canal(&OrdreCanal::Rejoindre { id: 0, nom: "Amis".into(), mot_de_passe: String::new() });
    b.send(j.opcode, &j.data).unwrap();
    attendre(&mut b, opcodes::SMSG_CHANNEL_NOTIFY);
    a.send(j.opcode, &j.data).unwrap();
    let ajout = sys::parse_systeme(opcodes::SMSG_USERLIST_ADD, attendre(&mut b, opcodes::SMSG_USERLIST_ADD));
    assert!(matches!(ajout, Some(S::Utilisateur { genre: ListeDUtilisateurs::Ajoute, guid, ref canal, .. }) if guid == guid_a && canal == "Amis"), "{ajout:?}");
    let l = construire_ordre_canal(&OrdreCanal::Quitter("Amis".into()));
    a.send(l.opcode, &l.data).unwrap();
    let retrait = sys::parse_systeme(opcodes::SMSG_USERLIST_REMOVE, attendre(&mut b, opcodes::SMSG_USERLIST_REMOVE));
    assert!(matches!(retrait, Some(S::Utilisateur { genre: ListeDUtilisateurs::Retire, guid, .. }) if guid == guid_a), "{retrait:?}");
}

/// TSK-996 : reponses minimales du serveur local : fiche d'inspection, texte d'onglet du coffre,
/// liste de champs d'un maitre de guerre, renommage de charte.
#[test]
fn le_serveur_local_repond_a_l_inspection_au_coffre_et_au_maitre_de_guerre() {
    use quest3d_net::world::guilde::{self as gd, EvenementGuilde, OrdreGuilde};
    let dossier = dossier_temporaire("dette");
    let serveur = Serveur::demarrer(config_de_test(&dossier)).expect("serveur");
    let (mut session, guid) = entrer_en_jeu(&serveur, "test", "inspecteur");
    attendre(&mut session, opcodes::SMSG_UPDATE_OBJECT);

    let q = quest3d_net::world::inspect::build_inspect(guid);
    session.send(q.opcode, &q.data).unwrap();
    let fiche = quest3d_net::world::inspect::parse_inspect_talent(&attendre(&mut session, opcodes::SMSG_INSPECT_TALENT)).expect("fiche");
    assert_eq!(fiche.guid, guid);
    assert_eq!(fiche.objets.len(), 1);
    assert_eq!(fiche.objets[0].0, 15);

    let o = gd::construire(&OrdreGuilde::TexteDeBanque { onglet: 1, texte: "Potions".into() });
    session.send(o.opcode, &o.data).unwrap();
    attendre(&mut session, opcodes::MSG_QUERY_GUILD_BANK_TEXT);
    let o = gd::construire(&OrdreGuilde::DemanderTexteDeBanque(1));
    session.send(o.opcode, &o.data).unwrap();
    let r = attendre(&mut session, opcodes::MSG_QUERY_GUILD_BANK_TEXT);
    assert_eq!(gd::parse(r.opcode, r), Some(EvenementGuilde::TexteDeBanque { onglet: 1, texte: "Potions".into() }));

    let o = gd::construire(&OrdreGuilde::RenommerCharte { charte: 9, nom: "Les Gardiens".into() });
    session.send(o.opcode, &o.data).unwrap();
    let r = attendre(&mut session, opcodes::MSG_PETITION_RENAME);
    assert_eq!(gd::parse(r.opcode, r), Some(EvenementGuilde::CharteRenommee { charte: 9, nom: "Les Gardiens".into() }));

    let h = quest3d_net::world::pvp::build_battlemaster_hello(0xF130_0000_0001);
    session.send(h.opcode, &h.data).unwrap();
    let r = attendre(&mut session, opcodes::SMSG_BATTLEFIELD_LIST);
    assert!(matches!(quest3d_net::world::pvp::parse_pvp(r.opcode, r), Some(quest3d_net::world::pvp::EvenementPvp::ListeDesChamps { type_bg: 2, .. })));
}

/// TSK-999 : gestes d'inventaire et de groupe du lot 2 sur le serveur local : `.additem`, emballage
/// d'une potion dans un papier cadeau (detruite puis recreee en cadeau, papier consomme), second
/// emballage refuse, ouverture du cadeau, case vide refusee, munitions inconnues refusees et
/// retirees, lettre d'un courrier inconnu refusee, equipement vers un emplacement refuse ; fiche
/// complete d'un bot du groupe, echange de sous-groupes, exclusion par GUID, annulation
/// d'invitation ; sortie de champ de bataille et liste temporisee.
#[test]
fn le_serveur_local_emballe_ouvre_et_renseigne_le_groupe() {
    use quest3d_net::world::gestes as g;
    use quest3d_net::world::groupe::{construire, parse as parse_groupe, EvenementGroupe as G, OrdreGroupe};
    use quest3d_serveur::objets::{INV_ERR_DEJA_EMBALLE, INV_ERR_MAUVAIS_EMPLACEMENT, INV_ERR_OBJET_INTROUVABLE};
    let dossier = dossier_temporaire("gestes");
    let serveur = Serveur::demarrer(config_de_test(&dossier)).expect("serveur");
    let (mut session, _guid) = entrer_en_jeu(&serveur, "test", "cadeau");
    attendre(&mut session, opcodes::SMSG_UPDATE_OBJECT);
    let dire = |session: &mut quest3d_net::world::socket::WorldSession, texte: &str| {
        let m = quest3d_net::world::chat::build_message_chat(1, 7, None, texte);
        session.send(m.opcode, &m.data).unwrap();
        quest3d_net::world::chat::parse_message_chat(&attendre(session, opcodes::SMSG_MESSAGECHAT)).expect("reponse").text
    };
    let envoyer = |session: &mut quest3d_net::world::socket::WorldSession, p: Packet| session.send(p.opcode, &p.data).unwrap();
    let refus = |session: &mut quest3d_net::world::socket::WorldSession| attendre(session, opcodes::SMSG_INVENTORY_CHANGE_FAILURE).read_u8();

    assert!(dire(&mut session, ".additem 5042 2").contains("ajoute"), "deux papiers cadeaux");
    assert!(dire(&mut session, ".additem 118").contains("ajoute"), "une potion");
    assert!(dire(&mut session, ".additem").contains("Usage"));
    // Emballage : la potion (case 24) est detruite puis recreee en cadeau, un papier consomme.
    envoyer(&mut session, g::build_wrap_item(255, 23, 255, 24));
    attendre(&mut session, opcodes::SMSG_DESTROY_OBJECT);
    attendre(&mut session, opcodes::SMSG_UPDATE_OBJECT);
    envoyer(&mut session, g::build_wrap_item(255, 23, 255, 24));
    assert_eq!(refus(&mut session), INV_ERR_DEJA_EMBALLE);
    envoyer(&mut session, g::build_open_item(255, 24));
    attendre(&mut session, opcodes::SMSG_DESTROY_OBJECT);
    attendre(&mut session, opcodes::SMSG_UPDATE_OBJECT);
    envoyer(&mut session, g::build_open_item(255, 30));
    assert_eq!(refus(&mut session), INV_ERR_OBJET_INTROUVABLE);
    envoyer(&mut session, g::build_set_ammo(2512));
    assert_eq!(refus(&mut session), INV_ERR_OBJET_INTROUVABLE, "des fleches absentes du sac");
    envoyer(&mut session, g::build_set_ammo(0));
    attendre(&mut session, opcodes::SMSG_UPDATE_OBJECT);
    envoyer(&mut session, g::build_mail_create_text_item(0, 99));
    let mut r = attendre(&mut session, opcodes::SMSG_SEND_MAIL_RESULT);
    assert_eq!((r.read_u32(), r.read_u32(), r.read_u32()), (99, 5, 1), "courrier inconnu");
    envoyer(&mut session, g::build_autoequip_item_slot(0x4000_0000_0000_0001, 11));
    assert_eq!(refus(&mut session), INV_ERR_MAUVAIS_EMPLACEMENT);
    envoyer(&mut session, g::build_autostore_bag_item(255, 23, 19));
    assert_eq!(refus(&mut session), INV_ERR_MAUVAIS_EMPLACEMENT);
    envoyer(&mut session, g::build_gameobj_report_use(0xF110_0000_0000_0001));

    // Groupe : Aldric invite, sa fiche complete, echange de sous-groupes, exclusion par GUID.
    let bot = quest3d_serveur::bots::PREMIER_GUID_DE_BOT;
    envoyer(&mut session, construire(&OrdreGroupe::Inviter("Aldric".into())));
    attendre(&mut session, opcodes::SMSG_GROUP_LIST);
    envoyer(&mut session, g::build_request_party_member_stats(bot));
    let stats = attendre(&mut session, opcodes::SMSG_PARTY_MEMBER_STATS_FULL);
    assert!(matches!(parse_groupe(opcodes::SMSG_PARTY_MEMBER_STATS_FULL, stats), Some(G::Stats(s)) if s.guid == bot));
    envoyer(&mut session, g::build_group_swap_sub_group("Cadeau", "Aldric"));
    attendre(&mut session, opcodes::SMSG_GROUP_LIST);
    envoyer(&mut session, g::build_group_swap_sub_group("Cadeau", "Brenna"));
    attendre(&mut session, opcodes::SMSG_PARTY_COMMAND_RESULT);
    envoyer(&mut session, g::build_group_uninvite_guid(bot, "afk"));
    attendre(&mut session, opcodes::SMSG_GROUP_DESTROYED);
    envoyer(&mut session, g::build_group_cancel());

    // Champs de bataille : sortie sans champ, liste puis liste temporisee.
    envoyer(&mut session, g::build_leave_battlefield(2));
    attendre(&mut session, opcodes::SMSG_BATTLEFIELD_STATUS);
    let mut liste = Packet::new(opcodes::CMSG_BATTLEFIELD_LIST);
    liste.write_u32(2);
    envoyer(&mut session, liste.clone());
    attendre(&mut session, opcodes::SMSG_BATTLEFIELD_LIST);
    envoyer(&mut session, liste);
    attendre(&mut session, opcodes::SMSG_BATTLEGROUND_INFO_THROTTLED);
    envoyer(&mut session, g::build_pvp_queue_stats_request());
    session.send(opcodes::CMSG_PING, &[1, 0, 0, 0, 0, 0, 0, 0]).unwrap();
    attendre(&mut session, opcodes::SMSG_PONG);
}

/// TSK-1000 : requetes restantes sur le serveur local : plainte, absent refuse, etat LFG a la
/// demande, dialogue de quete ferme, menu d'un maitre de vol vide, chartes, deconnexion annulee,
/// cadavre sur la carte (zeros, vivant), teleportation sur la meme carte, journal reordonne sans
/// quete (rien), chuchotement ignore relaye a l'autre joueur.
#[test]
fn le_serveur_local_repond_aux_requetes_restantes() {
    use quest3d_net::world::requetes::{self as rq, EvenementRequete as R};
    let dossier = dossier_temporaire("requetes");
    let serveur = Serveur::demarrer(config_de_test(&dossier)).expect("serveur");
    let (mut session, guid) = entrer_en_jeu(&serveur, "test", "plaintif");
    attendre(&mut session, opcodes::SMSG_UPDATE_OBJECT);
    let envoyer = |session: &mut quest3d_net::world::socket::WorldSession, p: Packet| session.send(p.opcode, &p.data).unwrap();
    let lire = |p: Packet| rq::parse_requete(p.opcode, p);

    envoyer(&mut session, rq::build_complain(&rq::Plainte::Chat { auteur: 0x10_0000, langue: 7, genre: 1, canal: 0, secondes: 3, texte: "wts gold".into() }));
    assert_eq!(lire(attendre(&mut session, opcodes::SMSG_COMPLAIN_RESULT)), Some(R::PlainteEnregistree));
    envoyer(&mut session, rq::build_report_pvp_afk(0x10_0000));
    assert_eq!(lire(attendre(&mut session, opcodes::SMSG_REPORT_PVP_AFK_RESULT)), Some(R::AbsentSignale { resultat: rq::AFK_PAS_EN_CHAMP, guid: 0x10_0000 }));
    envoyer(&mut session, rq::build_lfg_get_status());
    attendre(&mut session, opcodes::SMSG_LFG_UPDATE_PLAYER);
    attendre(&mut session, opcodes::SMSG_LFG_UPDATE_PARTY);
    envoyer(&mut session, rq::build_questgiver_cancel());
    attendre(&mut session, opcodes::SMSG_GOSSIP_COMPLETE);
    envoyer(&mut session, rq::build_taxi_query_available_nodes(0xF130_0000_0000_0001));
    let vols = quest3d_net::world::taxi::parse_show_taxinodes(attendre(&mut session, opcodes::SMSG_SHOWTAXINODES)).expect("menu de vol");
    assert_eq!((vols.npc_guid, vols.nearest_node), (0xF130_0000_0000_0001, 0));
    envoyer(&mut session, rq::build_petition_showlist(0xF130_0000_0000_0001));
    let chartes = attendre(&mut session, opcodes::SMSG_PETITION_SHOWLIST);
    assert!(matches!(quest3d_net::world::guilde::parse(chartes.opcode, chartes), Some(quest3d_net::world::guilde::EvenementGuilde::ListeChartes { prix: 1000, signatures: 9, .. })));
    envoyer(&mut session, rq::build_sans_corps(opcodes::CMSG_LOGOUT_CANCEL));
    assert_eq!(lire(attendre(&mut session, opcodes::SMSG_LOGOUT_CANCEL_ACK)), Some(R::DeconnexionAnnulee));
    envoyer(&mut session, rq::build_corpse_map_position_query());
    let mut cadavre = attendre(&mut session, opcodes::SMSG_CORPSE_MAP_POSITION_QUERY_RESPONSE);
    assert_eq!((cadavre.read_f32(), cadavre.read_f32()), (0.0, 0.0), "vivant : pas de cadavre");
    envoyer(&mut session, rq::build_world_teleport(0, (-8949.0, -132.0, 83.5), 1.0));
    let mut tp = attendre(&mut session, opcodes::MSG_MOVE_TELEPORT_ACK);
    let _ = tp.read_packed_guid();
    assert_eq!(tp.read_u32(), 1, "premiere teleportation de la session");
    envoyer(&mut session, rq::build_questlog_swap_quest(0, 1));
    envoyer(&mut session, rq::build_set_taxi_benchmark_mode(true));

    // Un second joueur ignore le premier : le chuchotement ignore lui revient en `CHAT_MSG_IGNORED`.
    let (mut autre, autre_guid) = entrer_en_jeu(&serveur, "second", "ignoreur");
    attendre(&mut autre, opcodes::SMSG_UPDATE_OBJECT);
    autre.send(opcodes::CMSG_PING, &[1, 0, 0, 0, 0, 0, 0, 0]).unwrap();
    attendre(&mut autre, opcodes::SMSG_PONG);
    envoyer(&mut autre, rq::build_chat_ignored(guid));
    let m = quest3d_net::world::chat::parse_message_chat(&attendre(&mut session, opcodes::SMSG_MESSAGECHAT)).expect("message");
    assert_eq!((m.chat_type, m.sender_guid, m.text.as_str()), (0x19, autre_guid, "Ignoreur"));
}

/// TSK-1001 : gestes secondaires sur le serveur local : temps saute rediffuse a l'autre session,
/// canalisation interrompue (`MSG_CHANNEL_UPDATE` a zero), depot d'une case vide refuse, resurrection
/// propre d'un vivant sans effet (le ping suit), gestes acceptes sans effet.
#[test]
fn le_serveur_local_relaie_le_temps_saute_et_interrompt_la_canalisation() {
    use quest3d_net::world::secondaires as sc;
    let dossier = dossier_temporaire("secondaires");
    let serveur = Serveur::demarrer(config_de_test(&dossier)).expect("serveur");
    let (mut a, guid_a) = entrer_en_jeu(&serveur, "test", "pilote");
    attendre(&mut a, opcodes::SMSG_UPDATE_OBJECT);
    let (mut b, _) = entrer_en_jeu(&serveur, "second", "temoin");
    attendre(&mut b, opcodes::SMSG_UPDATE_OBJECT);
    b.send(opcodes::CMSG_PING, &[1, 0, 0, 0, 0, 0, 0, 0]).unwrap();
    attendre(&mut b, opcodes::SMSG_PONG);
    let envoyer = |session: &mut quest3d_net::world::socket::WorldSession, p: Packet| session.send(p.opcode, &p.data).unwrap();

    envoyer(&mut a, sc::build_move_time_skipped(guid_a, 1500));
    let mut saute = attendre(&mut b, opcodes::MSG_MOVE_TIME_SKIPPED);
    assert_eq!(sc::lire_move_time_skipped(&mut saute), Some((guid_a, 1500)));
    envoyer(&mut a, sc::build_cancel_channelling(5143));
    let maj = quest3d_net::world::channel::parse_channel_update(&attendre(&mut a, opcodes::MSG_CHANNEL_UPDATE)).expect("fin de canalisation");
    assert_eq!((maj.caster_guid, maj.remaining_ms), (guid_a, 0));
    // TSK-1082 : la banque existe ; deposer une case vide du sac est refuse (`SLOT_IS_EMPTY`).
    envoyer(&mut a, sc::build_autobank_item(255, 23));
    assert_eq!(attendre(&mut a, opcodes::SMSG_INVENTORY_CHANGE_FAILURE).read_u8(), quest3d_serveur::banque::EQUIP_ERR_SLOT_IS_EMPTY);
    // TSK-1082 : achat d'un emplacement de sac de banque sans banquier : `ERR_BANKSLOT_NOTBANKER`.
    envoyer(&mut a, quest3d_net::world::bank::build_buy_bank_slot(0));
    let mut r = attendre(&mut a, opcodes::SMSG_BUY_BANK_SLOT_RESULT);
    assert_eq!(r.read_u32(), quest3d_serveur::banque::ERR_BANKSLOT_NOTBANKER);
    envoyer(&mut a, sc::build_sans_corps(opcodes::CMSG_SELF_RES));
    envoyer(&mut a, sc::build_set_active_mover(guid_a));
    envoyer(&mut a, sc::build_far_sight(false));
    envoyer(&mut a, sc::build_pet_cancel_aura(0, 136));
    envoyer(&mut a, sc::build_remove_glyph(1));
    envoyer(&mut a, sc::build_cancel_temp_enchantment(15));
    envoyer(&mut a, sc::build_dismiss_critter(0));
    envoyer(&mut a, sc::build_move_not_active_mover(guid_a, quest3d_net::world::movement::MovementInfo::default()));
    a.send(opcodes::CMSG_PING, &[2, 0, 0, 0, 0, 0, 0, 0]).unwrap();
    attendre(&mut a, opcodes::SMSG_PONG);
}

/// TSK-1044 C02 : une partie de survie sur le serveur local, vue du client. `.survie` lance la
/// partie autour du joueur ; les ennemis de la partie (guids bas au-dela de `BASE_DES_GUIDS`)
/// apparaissent, foncent sur le heros (`SMSG_MONSTER_MOVE`), prennent les sorts du joueur
/// (`SMSG_SPELLNONMELEEDAMAGELOG`) ; `.survie stop` les retire de la vue.
#[test]
fn le_serveur_local_joue_une_partie_de_survie() {
    use quest3d_net::world::combat::{parse_spell_damage_log, CombatEvent};
    use quest3d_net::world::monster_move::parse_monster_move;
    use quest3d_net::world::update_object::{parse_update_object, ObjectUpdate};
    use quest3d_serveur::survie::adaptateur::BASE_DES_GUIDS;
    use std::collections::HashSet;

    let de_la_partie = |guid: u64| (guid & 0xFF_FFFF) as u32 >= BASE_DES_GUIDS && guid >> 48 == 0xF130;
    let dossier = dossier_temporaire("survie");
    let serveur = Serveur::demarrer(config_de_test(&dossier)).expect("serveur");
    let (mut session, guid) = entrer_en_jeu_en(&serveur, "test", "survivant", 8);
    attendre(&mut session, opcodes::SMSG_UPDATE_OBJECT);
    let dire = |session: &mut quest3d_net::world::socket::WorldSession, texte: &str| {
        let m = quest3d_net::world::chat::build_message_chat(1, 7, None, texte);
        session.send(m.opcode, &m.data).unwrap();
    };
    dire(&mut session, ".survie carte 1");
    let reponse = quest3d_net::world::chat::parse_message_chat(&attendre(&mut session, opcodes::SMSG_MESSAGECHAT)).expect("reponse").text;
    assert!(reponse.contains("Aucune partie"), "{reponse}");

    dire(&mut session, ".survie");
    let annonce = quest3d_net::world::chat::parse_message_chat(&attendre(&mut session, opcodes::SMSG_MESSAGECHAT)).expect("annonce").text;
    assert!(annonce.contains("Partie lancee"), "{annonce}");

    let mut crees: HashSet<u64> = HashSet::new();
    let mut deplaces: HashSet<u64> = HashSet::new();
    let mut touches = 0;
    let fin = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while std::time::Instant::now() < fin && (crees.len() < 3 || deplaces.is_empty() || touches == 0) {
        let p = session.recv().expect("paquet");
        match p.opcode {
            opcodes::SMSG_UPDATE_OBJECT => {
                for u in parse_update_object(p) {
                    if let ObjectUpdate::Create { guid, .. } = u {
                        if de_la_partie(guid) {
                            crees.insert(guid);
                        }
                    }
                }
            }
            opcodes::SMSG_MONSTER_MOVE => {
                if let Some(ObjectUpdate::Spline { guid: g, .. }) = parse_monster_move(p) {
                    if de_la_partie(g) {
                        assert!(crees.contains(&g), "deplacement d'un ennemi jamais cree");
                        deplaces.insert(g);
                    }
                }
            }
            opcodes::SMSG_SPELLNONMELEEDAMAGELOG => {
                let mut p = p;
                if let Some(CombatEvent::SpellDamage { attacker_guid, victim_guid, damage, .. }) = parse_spell_damage_log(&mut p) {
                    if attacker_guid == guid && de_la_partie(victim_guid) {
                        assert!(crees.contains(&victim_guid) && damage > 0);
                        touches += 1;
                    }
                }
            }
            _ => {}
        }
    }
    assert!(crees.len() >= 3, "des ennemis apparaissent ({})", crees.len());
    assert!(!deplaces.is_empty(), "ils foncent sur le heros");
    assert!(touches > 0, "le sort automatique du heros les touche");

    dire(&mut session, ".survie stop");
    let mut retires: HashSet<u64> = HashSet::new();
    for _ in 0..400 {
        let p = session.recv().expect("paquet");
        if p.opcode == opcodes::SMSG_UPDATE_OBJECT {
            for u in parse_update_object(p) {
                if let ObjectUpdate::OutOfRange(g) = u {
                    retires.extend(g.into_iter().filter(|g| de_la_partie(*g)));
                }
            }
        }
        if !retires.is_empty() {
            break;
        }
    }
    assert!(!retires.is_empty(), "l'arret retire les ennemis de la vue");
    assert!(retires.iter().all(|g| crees.contains(g)));
}

/// TSK-1157 : `.survie archetype 1` (guerrier orc) habille le joueur de l'apparence de l'archetype,
/// dit `Q3DS|debut|1|...` a l'interface, puis des lignes `etat` ; `.survie objets` rend le profil
/// et le catalogue jusqu'a `objets_fin` ; `.survie stop` rend l'apparence et ecrit le profil.
#[test]
fn le_serveur_local_lance_une_partie_d_archetype() {
    use quest3d_net::world::update_object::{parse_update_object, ObjectUpdate};
    use quest3d_serveur::survie::interface::{lire, Ligne};

    let dossier = dossier_temporaire("survie_archetype");
    let config = config_de_test(&dossier);
    let profil = config.fichier_des_personnages.with_file_name("survie_profil.json");
    let serveur = Serveur::demarrer(config).expect("serveur");
    let (mut session, guid) = entrer_en_jeu_en(&serveur, "test", "orcette", 8);
    attendre(&mut session, opcodes::SMSG_UPDATE_OBJECT);
    let dire = |session: &mut quest3d_net::world::socket::WorldSession, texte: &str| {
        let m = quest3d_net::world::chat::build_message_chat(1, 7, None, texte);
        session.send(m.opcode, &m.data).unwrap();
    };
    // Lit les paquets jusqu'a `fini` : lignes d'interface et affichages poses sur le joueur.
    let lire_jusqu_a = |session: &mut quest3d_net::world::socket::WorldSession, fini: &dyn Fn(&[Ligne], &[u32]) -> bool| {
        let (mut lignes, mut affichages) = (Vec::new(), Vec::new());
        let fin = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while std::time::Instant::now() < fin && !fini(&lignes, &affichages) {
            let p = session.recv().expect("paquet");
            match p.opcode {
                opcodes::SMSG_MESSAGECHAT => {
                    if let Some(l) = quest3d_net::world::chat::parse_message_chat(&p).and_then(|m| lire(&m.text)) {
                        lignes.push(l);
                    }
                }
                opcodes::SMSG_UPDATE_OBJECT => {
                    for u in parse_update_object(p) {
                        if let ObjectUpdate::Values { guid: g, fields } = u {
                            if g == guid {
                                affichages.extend(fields.display_id);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        (lignes, affichages)
    };

    dire(&mut session, ".survie archetype 99");
    let reponse = quest3d_net::world::chat::parse_message_chat(&attendre(&mut session, opcodes::SMSG_MESSAGECHAT)).expect("reponse").text;
    assert!(reponse.contains("Usage"), "{reponse}");

    dire(&mut session, ".survie archetype 1");
    let (lignes, affichages) = lire_jusqu_a(&mut session, &|l, _| l.iter().any(|x| matches!(x, Ligne::Etat { .. })));
    assert!(lignes.iter().any(|l| matches!(l, Ligne::Debut { archetype: 1, .. })), "{lignes:?}");
    assert!(lignes.iter().any(|l| matches!(l, Ligne::Sorts(s) if s.first().map(|x| x.0) == Some(78))), "Frappe heroique du guerrier : {lignes:?}");
    assert!(affichages.contains(&3743), "apparence du guerrier orc : {affichages:?}");

    dire(&mut session, ".survie objets");
    let (lignes, _) = lire_jusqu_a(&mut session, &|l, _| l.contains(&Ligne::ObjetsFin));
    assert!(lignes.iter().any(|l| matches!(l, Ligne::Profil { .. })));
    assert!(lignes.iter().filter(|l| matches!(l, Ligne::Legendaire { .. })).count() >= 5, "{lignes:?}");

    dire(&mut session, ".survie stop");
    let (_, affichages) = lire_jusqu_a(&mut session, &|_, a| a.iter().any(|d| *d != 3743));
    assert!(affichages.iter().any(|d| *d != 3743), "apparence rendue : {affichages:?}");
    let p = quest3d_serveur::survie::profil::Profil::charger(&profil);
    assert_eq!(p.parties, 1, "profil ecrit dans {}", profil.display());
}

/// TSK-1427 C01 : une zone de survie d'une autre carte (Gouffre de Ragefeu, carte 389) : `.survie`
/// teleporte le heros par `SMSG_TRANSFER_PENDING` puis `SMSG_NEW_WORLD` ; la partie (ennemis de
/// remplacement : la base d'Elwynn n'a pas les creatures du donjon) ne commence qu'apres l'accuse
/// `MSG_MOVE_WORLDPORT_ACK` ; `.survie stop` ramene le heros a son point d'origine, sur sa carte, et
/// le monde d'Elwynn revient dans sa vue.
#[test]
fn le_serveur_local_teleporte_la_survie_dans_un_donjon_et_ramene_le_heros() {
    use quest3d_net::world::area_trigger::{parse, EvenementDeclencheur};
    use quest3d_net::world::dispatch::dispatch_packet;
    use quest3d_net::world::update_object::{parse_update_object, ObjectUpdate};
    use quest3d_net::world::WorldEvent;
    use quest3d_serveur::survie::adaptateur::BASE_DES_GUIDS;

    let de_la_partie = |guid: u64| (guid & 0xFF_FFFF) as u32 >= BASE_DES_GUIDS && guid >> 48 == 0xF130;
    let dossier = dossier_temporaire("survie_donjon");
    let config = config_de_test(&dossier);
    // Le compte a fini Elwynn et Durotar : le Gouffre de Ragefeu (zone 21) est ouvert.
    let mut profil = quest3d_serveur::survie::profil::Profil::default();
    profil.zones_terminees.extend([1, 2]);
    profil.enregistrer(&config.fichier_des_personnages.with_file_name("survie_profil.json")).unwrap();
    let serveur = Serveur::demarrer(config).expect("serveur");
    let (mut session, guid) = entrer_en_jeu_en(&serveur, "test", "speleo", 8);
    attendre(&mut session, opcodes::SMSG_UPDATE_OBJECT);
    let origine = (-9000.0f32, -100.0f32, 80.0f32);
    battement(&mut session, guid, origine.0, origine.1, origine.2);
    let dire = |session: &mut quest3d_net::world::socket::WorldSession, texte: &str| {
        let m = quest3d_net::world::chat::build_message_chat(1, 7, None, texte);
        session.send(m.opcode, &m.data).unwrap();
    };
    dire(&mut session, ".survie zone 21");
    let reponse = quest3d_net::world::chat::parse_message_chat(&attendre(&mut session, opcodes::SMSG_MESSAGECHAT)).expect("reponse").text;
    assert!(reponse.contains("Ragefeu"), "{reponse}");

    // Aller : attente de transfert puis nouveau monde, sur la carte 389, au depart de la zone.
    dire(&mut session, ".survie");
    let attente = attendre(&mut session, opcodes::SMSG_TRANSFER_PENDING);
    assert_eq!(parse(attente.opcode, attente), Some(EvenementDeclencheur::TransfertEnCours { carte: 389 }));
    let monde = attendre(&mut session, opcodes::SMSG_NEW_WORLD);
    match dispatch_packet(monde).as_slice() {
        [WorldEvent::TeleportNewWorld { map_id: 389, x, y, .. }] => assert!((x - 3.8).abs() < 0.01 && (y + 14.8).abs() < 0.01, "({x}, {y})"),
        autre => panic!("nouveau monde : {autre:?}"),
    }
    assert_eq!(serveur.etat.personnages.lock().unwrap().par_guid(guid).map(|p| p.carte), Some(389), "le personnage est sur la carte du donjon");
    // Rien de la partie avant l'accuse : elle attend le client.
    std::thread::sleep(std::time::Duration::from_millis(600));
    session.send(opcodes::MSG_MOVE_WORLDPORT_ACK, &[]).unwrap();
    let mut crees = 0;
    let mut annonce = String::new();
    let fin = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while std::time::Instant::now() < fin && (crees < 3 || annonce.is_empty()) {
        let p = session.recv().expect("paquet");
        match p.opcode {
            opcodes::SMSG_UPDATE_OBJECT => {
                for u in parse_update_object(p) {
                    if let ObjectUpdate::Create { guid: g, fields, .. } = u {
                        assert!(de_la_partie(g) || g >> 48 != 0xF130, "seuls les ennemis de la partie sont dans le donjon ({g:X}, entree {:?})", fields.entry);
                        if de_la_partie(g) {
                            crees += 1;
                        }
                    }
                }
            }
            opcodes::SMSG_MESSAGECHAT => {
                let t = quest3d_net::world::chat::parse_message_chat(&p).map(|m| m.text).unwrap_or_default();
                if t.contains("Partie lancee") {
                    annonce = t;
                }
            }
            _ => {}
        }
    }
    assert!(crees >= 3, "des ennemis apparaissent dans le donjon ({crees})");
    assert!(annonce.contains("remplacement"), "{annonce}");

    // Retour : changement de carte vers l'origine, puis le monde d'Elwynn revient.
    dire(&mut session, ".survie stop");
    let attente = attendre(&mut session, opcodes::SMSG_TRANSFER_PENDING);
    assert_eq!(parse(attente.opcode, attente), Some(EvenementDeclencheur::TransfertEnCours { carte: 0 }));
    match dispatch_packet(attendre(&mut session, opcodes::SMSG_NEW_WORLD)).as_slice() {
        [WorldEvent::TeleportNewWorld { map_id: 0, x, y, z, .. }] => assert_eq!((*x, *y, *z), origine),
        autre => panic!("retour : {autre:?}"),
    }
    let perso = serveur.etat.personnages.lock().unwrap().par_guid(guid).cloned().unwrap();
    assert_eq!((perso.carte, perso.x, perso.y, perso.z), (0, origine.0, origine.1, origine.2), "le personnage est rendu a son origine");
    session.send(opcodes::MSG_MOVE_WORLDPORT_ACK, &[]).unwrap();
    let mut elwynn = 0;
    for _ in 0..400 {
        let p = session.recv().expect("paquet");
        if p.opcode == opcodes::SMSG_UPDATE_OBJECT {
            elwynn += parse_update_object(p).iter().filter(|u| matches!(u, ObjectUpdate::Create { guid: g, .. } if !de_la_partie(*g) && *g != guid)).count();
        }
        if elwynn > 0 {
            break;
        }
    }
    assert!(elwynn > 0, "les creatures d'Elwynn reviennent dans la vue");
}

/// TSK-1427 suite (base complete, `QUEST3D_SERVEUR_BASE` et `QUEST3D_MPQ_CLIENT` ; sans eux le test ne
/// fait rien) : partie dans les Mortemines par le vrai serveur : teleportation, aire praticable avec les
/// creatures de l'instance, ennemis et boss des Mortemines (aucun remplacement), et les chemins autour
/// des murs arrivent au client en `SMSG_MONSTER_MOVE` lisibles.
#[test]
fn le_serveur_local_avec_la_base_complete_prend_les_ennemis_de_l_instance() {
    use quest3d_net::world::update_object::{parse_update_object, ObjectUpdate};
    use quest3d_serveur::survie::adaptateur::BASE_DES_GUIDS;

    let (Some(base), Some(client)) = (std::env::var_os("QUEST3D_SERVEUR_BASE"), std::env::var_os("QUEST3D_MPQ_CLIENT")) else { return };
    let de_la_partie = |guid: u64| (guid & 0xFF_FFFF) as u32 >= BASE_DES_GUIDS && guid >> 48 == 0xF130;
    let dossier = dossier_temporaire("survie_base_complete");
    let config = Config { base: Some(PathBuf::from(base)), client: Some(PathBuf::from(client)), carte: Some(0), bots: 0, ..config_de_test(&dossier) };
    // Loch Modan (4) fini : les Mortemines (22) sont ouvertes.
    let mut profil = quest3d_serveur::survie::profil::Profil::default();
    profil.zones_terminees.extend([4]);
    profil.enregistrer(&config.fichier_des_personnages.with_file_name("survie_profil.json")).unwrap();
    let t = std::time::Instant::now();
    let serveur = Serveur::demarrer(config).expect("serveur");
    println!("[base complete] serveur demarre en {:?} ({} creatures sur la carte 0)", t.elapsed(), serveur.etat.peuplement.creatures.len());
    let (mut session, guid) = entrer_en_jeu_en(&serveur, "test", "mineur", 8);
    attendre(&mut session, opcodes::SMSG_UPDATE_OBJECT);
    battement(&mut session, guid, -9000.0, -100.0, 80.0);
    let dire = |session: &mut quest3d_net::world::socket::WorldSession, texte: &str| {
        let m = quest3d_net::world::chat::build_message_chat(1, 7, None, texte);
        session.send(m.opcode, &m.data).unwrap();
    };
    dire(&mut session, ".survie zone 22");
    attendre(&mut session, opcodes::SMSG_MESSAGECHAT);
    dire(&mut session, ".survie");
    attendre(&mut session, opcodes::SMSG_NEW_WORLD);
    session.send(opcodes::MSG_MOVE_WORLDPORT_ACK, &[]).unwrap();
    let mines: std::collections::HashSet<u32> = quest3d_serveur::base::Base::ouvrir(std::path::Path::new(&std::env::var_os("QUEST3D_SERVEUR_BASE").unwrap())).unwrap().creatures_de_la_carte(36).iter().map(|c| c.entree).collect();
    let (mut crees, mut messages, mut trajets) = (Vec::new(), Vec::new(), 0);
    let fin = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while std::time::Instant::now() < fin && (crees.len() < 8 || trajets == 0) {
        let p = session.recv().expect("paquet");
        match p.opcode {
            opcodes::SMSG_UPDATE_OBJECT => {
                for u in parse_update_object(p) {
                    if let ObjectUpdate::Create { guid: g, fields, .. } = u {
                        if de_la_partie(g) {
                            crees.push(fields.entry.unwrap_or(0));
                        }
                    }
                }
            }
            opcodes::SMSG_MONSTER_MOVE => {
                let m = quest3d_net::world::monster_move::decode_monster_move(&mut Packet::with_data(p.opcode, p.data.clone()), false).expect("deplacement lisible");
                if de_la_partie(m.guid) && m.points.len() > 1 {
                    trajets += 1;
                }
            }
            opcodes::SMSG_MESSAGECHAT => messages.push(quest3d_net::world::chat::parse_message_chat(&p).map(|m| m.text).unwrap_or_default()),
            _ => {}
        }
    }
    println!("[base complete] Mortemines : {} ennemis crees {crees:?}, {trajets} trajet(s) a plusieurs points ; {messages:?}", crees.len());
    assert!(messages.iter().any(|m| m.contains("creature(s) de l'instance dans l'aire") && !m.contains(" 0 creature")), "{messages:?}");
    assert!(messages.iter().any(|m| m.contains("Partie lancee") && !m.contains("remplacement")), "{messages:?}");
    assert!(messages.iter().any(|m| m.contains("Boss de la zone Les Mortemines")), "{messages:?}");
    assert!(crees.len() >= 3 && crees.iter().all(|e| mines.contains(e)), "ennemis des Mortemines : {crees:?}");
}
