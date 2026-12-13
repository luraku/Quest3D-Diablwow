//! TSK-984 etape 3 : les quetes. Dialogues des PNJ (`gossip_menu`, `npc_text`), liste et details
//! des quetes proposees, acceptation dans le journal (champs `PLAYER_QUEST_LOG` du joueur), fiche
//! `SMSG_QUEST_QUERY_RESPONSE`, rendu avec experience, argent et montee de niveau, statuts des
//! donneurs. Formats 3.3.5a d'AzerothCore tels que `quest3d-net` les relit. Une quete sans cible ni
//! objet a rapporter est terminee des son acceptation ; les cibles a tuer attendent le combat.

use quest3d_net::packet::Packet;
use quest3d_net::world::opcodes;

use crate::base::{Base, Quete};
use crate::peuplement::{champs, Champs, Peuplement};
use crate::personnages::{vie_du_joueur, xp_pour_le_niveau, Personnage, QueteEnCours, EMPLACEMENTS_DE_JOURNAL};

pub const DIALOG_STATUS_NONE: u8 = 0;
pub const DIALOG_STATUS_UNAVAILABLE: u8 = 1;
pub const DIALOG_STATUS_CHAT: u8 = 2;
pub const DIALOG_STATUS_INCOMPLETE: u8 = 3;
pub const DIALOG_STATUS_AVAILABLE: u8 = 6;
pub const DIALOG_STATUS_REWARD: u8 = 8;
/// Icone d'une quete dans une liste : 2 proposee, 4 a rendre.
const ICONE_PROPOSEE: u32 = 2;
const ICONE_A_RENDRE: u32 = 4;
const QUEST_STATE_COMPLETE: u32 = 1;

/// Un paquet a envoyer : opcode et corps.
pub type Envoi = (u16, Vec<u8>);

fn nom_de_classe(classe: u8) -> &'static str {
    match classe {
        1 => "warrior",
        2 => "paladin",
        3 => "hunter",
        4 => "rogue",
        5 => "priest",
        6 => "death knight",
        7 => "shaman",
        8 => "mage",
        9 => "warlock",
        11 => "druid",
        _ => "adventurer",
    }
}

fn nom_de_race(race: u8) -> &'static str {
    match race {
        1 => "human",
        2 => "orc",
        3 => "dwarf",
        4 => "night elf",
        5 => "undead",
        6 => "tauren",
        7 => "gnome",
        8 => "troll",
        10 => "blood elf",
        11 => "draenei",
        _ => "stranger",
    }
}

/// Remplace les variables des textes Blizzard (`$N`, `$c`, `$r`, `$B`, `$G...:...;`).
pub fn personnaliser(texte: &str, perso: &Personnage) -> String {
    let mut sortie = String::with_capacity(texte.len());
    let mut reste = texte;
    while let Some(i) = reste.find('$') {
        sortie.push_str(&reste[..i]);
        let suite = &reste[i + 1..];
        let mut lettres = suite.chars();
        match lettres.next() {
            Some('N') | Some('n') => {
                sortie.push_str(&perso.nom);
                reste = &suite[1..];
            }
            Some('C') | Some('c') => {
                sortie.push_str(nom_de_classe(perso.classe));
                reste = &suite[1..];
            }
            Some('R') | Some('r') => {
                sortie.push_str(nom_de_race(perso.race));
                reste = &suite[1..];
            }
            Some('B') | Some('b') => {
                sortie.push('\n');
                reste = &suite[1..];
            }
            Some('G') | Some('g') => {
                // $Gmasculin:feminin;
                if let Some(fin) = suite.find(';') {
                    let corps = &suite[1..fin];
                    let (m, f) = corps.split_once(':').unwrap_or((corps, corps));
                    sortie.push_str(if perso.genre == 1 { f } else { m });
                    reste = &suite[fin + 1..];
                } else {
                    sortie.push('$');
                    reste = suite;
                }
            }
            _ => {
                sortie.push('$');
                reste = suite;
            }
        }
    }
    sortie.push_str(reste);
    sortie
}

/// Experience d'une quete (approximation de `QuestXP.dbc`, non importee).
pub fn xp_de_la_quete(q: &Quete) -> u32 {
    q.difficulte_xp * 10 * q.niveau.max(1) as u32
}

fn ecrire_un_titre_de_quete(p: &mut Packet, q: &Quete, icone: u32) {
    p.write_u32(q.id);
    p.write_u32(icone);
    p.write_u32(q.niveau as u32);
    p.write_u32(q.drapeaux);
    p.write_u8(0);
    p.write_string(&q.titre);
}

/// Ce qu'un PNJ a a dire au joueur sur ses quetes.
pub struct Offre {
    pub proposees: Vec<Quete>,
    pub a_rendre: Vec<Quete>,
    pub en_cours: Vec<Quete>,
}

/// Les quetes qu'un gabarit de creature propose ou recoit, vues par ce personnage.
pub fn offre_de(base: &Base, entree: u32, perso: &Personnage) -> Offre {
    let mut offre = Offre { proposees: Vec::new(), a_rendre: Vec::new(), en_cours: Vec::new() };
    for id in base.quetes_proposees_par(entree) {
        if perso.quetes_terminees.contains(&id) || perso.emplacement_de_la_quete(id).is_some() {
            continue;
        }
        if let Some(precedente) = base.quete_precedente(id) {
            if !perso.quetes_terminees.contains(&precedente) {
                continue;
            }
        }
        if let Some(q) = base.quete(id) {
            offre.proposees.push(q);
        }
    }
    for id in base.quetes_rendues_a(entree) {
        if let Some(en_cours) = perso.quetes.iter().find(|q| q.id == id) {
            if let Some(q) = base.quete(id) {
                if en_cours.terminee {
                    offre.a_rendre.push(q);
                } else {
                    offre.en_cours.push(q);
                }
            }
        }
    }
    offre
}

/// Statut de dialogue d'une creature pour le point d'exclamation ou d'interrogation.
pub fn statut_de(base: &Base, peuplement: &Peuplement, guid: u64, perso: &Personnage) -> u8 {
    let Some(c) = peuplement.creature(guid) else { return DIALOG_STATUS_NONE };
    let offre = offre_de(base, c.entree, perso);
    if !offre.a_rendre.is_empty() {
        return DIALOG_STATUS_REWARD;
    }
    if !offre.en_cours.is_empty() {
        return DIALOG_STATUS_INCOMPLETE;
    }
    if !offre.proposees.is_empty() {
        let une_a_son_niveau = offre.proposees.iter().any(|q| q.niveau_min <= perso.niveau as u32);
        return if une_a_son_niveau { DIALOG_STATUS_AVAILABLE } else { DIALOG_STATUS_UNAVAILABLE };
    }
    if c.menu != 0 {
        return DIALOG_STATUS_CHAT;
    }
    DIALOG_STATUS_NONE
}

pub fn paquet_de_statut(guid: u64, statut: u8) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u64(guid);
    p.write_u8(statut);
    (opcodes::SMSG_QUESTGIVER_STATUS, p.data)
}

pub fn paquet_de_statuts(statuts: &[(u64, u8)]) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u32(statuts.len() as u32);
    for (guid, statut) in statuts {
        p.write_u64(*guid);
        p.write_u8(*statut);
    }
    (opcodes::SMSG_QUESTGIVER_STATUS_MULTIPLE, p.data)
}

/// `SMSG_GOSSIP_MESSAGE` d'un menu, avec les quetes en pied de menu.
pub fn paquet_de_menu(base: &Base, guid: u64, menu: u32, offre: &Offre) -> Option<Envoi> {
    let (texte, options) = base.menu(menu)?;
    let mut p = Packet::new(0);
    p.write_u64(guid);
    p.write_u32(menu);
    p.write_u32(texte);
    p.write_u32(options.len() as u32);
    for o in &options {
        p.write_u32(o.id);
        p.write_u8(o.icone);
        p.write_u8(o.code as u8);
        p.write_u32(o.prix);
        p.write_string(&o.texte);
        p.write_string(&o.texte_de_boite);
    }
    p.write_u32((offre.proposees.len() + offre.a_rendre.len() + offre.en_cours.len()) as u32);
    for q in &offre.a_rendre {
        ecrire_un_titre_de_quete(&mut p, q, ICONE_A_RENDRE);
    }
    for q in &offre.en_cours {
        ecrire_un_titre_de_quete(&mut p, q, ICONE_A_RENDRE);
    }
    for q in &offre.proposees {
        ecrire_un_titre_de_quete(&mut p, q, ICONE_PROPOSEE);
    }
    Some((opcodes::SMSG_GOSSIP_MESSAGE, p.data))
}

/// `SMSG_QUESTGIVER_QUEST_LIST` quand le PNJ n'a pas de menu.
pub fn paquet_de_liste(guid: u64, offre: &Offre) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u64(guid);
    p.write_string("I have several tasks for you, $N.");
    p.write_u32(0);
    p.write_u32(0);
    p.write_u8((offre.proposees.len() + offre.a_rendre.len() + offre.en_cours.len()) as u8);
    for q in &offre.a_rendre {
        ecrire_un_titre_de_quete(&mut p, q, ICONE_A_RENDRE);
    }
    for q in &offre.en_cours {
        ecrire_un_titre_de_quete(&mut p, q, ICONE_A_RENDRE);
    }
    for q in &offre.proposees {
        ecrire_un_titre_de_quete(&mut p, q, ICONE_PROPOSEE);
    }
    (opcodes::SMSG_QUESTGIVER_QUEST_LIST, p.data)
}

/// `SMSG_NPC_TEXT_UPDATE` : les huit variantes, textes personnalises.
pub fn paquet_de_texte(base: &Base, id: u32, perso: &Personnage) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u32(id);
    let variantes = base.texte_de_pnj(id).unwrap_or_default();
    for i in 0..8 {
        match variantes.get(i) {
            Some(v) => {
                p.write_f32(v.probabilite);
                let masculin = if v.masculin.is_empty() { &v.feminin } else { &v.masculin };
                let feminin = if v.feminin.is_empty() { &v.masculin } else { &v.feminin };
                p.write_string(&personnaliser(masculin, perso));
                p.write_string(&personnaliser(feminin, perso));
                p.write_u32(v.langue);
                for (delai, emote) in v.emotes {
                    p.write_u32(delai);
                    p.write_u32(emote);
                }
            }
            None => {
                p.write_f32(if i == 0 { 1.0 } else { 0.0 });
                p.write_string(if i == 0 { "Greetings, $N." } else { "" });
                p.write_string(if i == 0 { "Greetings, $N." } else { "" });
                for _ in 0..7 {
                    p.write_u32(0);
                }
            }
        }
    }
    (opcodes::SMSG_NPC_TEXT_UPDATE, p.data)
}

fn ecrire_les_recompenses(p: &mut Packet, q: &Quete) {
    let choix: Vec<_> = q.choix.iter().filter(|(id, _)| *id != 0).collect();
    p.write_u32(choix.len() as u32);
    for (id, n) in choix {
        p.write_u32(*id);
        p.write_u32(*n);
        p.write_u32(0);
    }
    let recompenses: Vec<_> = q.recompenses.iter().filter(|(id, _)| *id != 0).collect();
    p.write_u32(recompenses.len() as u32);
    for (id, n) in recompenses {
        p.write_u32(*id);
        p.write_u32(*n);
        p.write_u32(0);
    }
    p.write_u32(q.argent);
    p.write_u32(xp_de_la_quete(q));
    p.write_u32(0); // honneur
    p.write_f32(0.0);
    p.write_u32(q.sort);
    p.write_u32(0); // sort lance
    p.write_u32(0); // titre
    p.write_u32(0); // talents
    p.write_u32(0); // arene
    p.write_u32(0);
    for _ in 0..15 {
        p.write_u32(0); // reputations
    }
}

/// `SMSG_QUESTGIVER_QUEST_DETAILS`.
pub fn paquet_de_details(guid: u64, q: &Quete, perso: &Personnage) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u64(guid);
    p.write_u64(0);
    p.write_u32(q.id);
    p.write_string(&q.titre);
    p.write_string(&personnaliser(&q.description, perso));
    p.write_string(&personnaliser(&q.objectifs, perso));
    p.write_u8(1); // acceptation active
    p.write_u32(q.drapeaux);
    p.write_u32(q.joueurs_suggeres);
    p.write_u8(0); // terminee
    ecrire_les_recompenses(&mut p, q);
    p.write_u32(4);
    for _ in 0..4 {
        p.write_u32(0);
        p.write_u32(0);
    }
    (opcodes::SMSG_QUESTGIVER_QUEST_DETAILS, p.data)
}

/// `SMSG_QUESTGIVER_OFFER_REWARD`.
pub fn paquet_d_offre_de_recompense(guid: u64, q: &Quete, perso: &Personnage) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u64(guid);
    p.write_u32(q.id);
    p.write_string(&q.titre);
    let texte = if q.fin.is_empty() { "Well done, $N." } else { &q.fin };
    p.write_string(&personnaliser(texte, perso));
    p.write_u8(1); // fin automatique
    p.write_u32(q.drapeaux);
    p.write_u32(q.joueurs_suggeres);
    p.write_u32(0); // emotes
    ecrire_les_recompenses(&mut p, q);
    (opcodes::SMSG_QUESTGIVER_OFFER_REWARD, p.data)
}

/// `SMSG_QUESTGIVER_REQUEST_ITEMS` : ce qu'il manque pour rendre la quete.
pub fn paquet_de_demande(guid: u64, q: &Quete, perso: &Personnage, terminee: bool) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u64(guid);
    p.write_u32(q.id);
    p.write_string(&q.titre);
    let texte = if q.fin.is_empty() { "You are not done yet, $N." } else { &q.fin };
    p.write_string(&personnaliser(texte, perso));
    p.write_u32(0); // delai d'emote
    p.write_u32(0); // emote
    p.write_u32(1); // fermer sur annulation
    p.write_u32(q.drapeaux);
    p.write_u32(q.joueurs_suggeres);
    p.write_u32(0); // argent requis
    let objets: Vec<_> = q.objets_requis.iter().filter(|(id, _)| *id != 0).collect();
    p.write_u32(objets.len() as u32);
    for (id, n) in objets {
        p.write_u32(*id);
        p.write_u32(*n);
        p.write_u32(0);
    }
    p.write_u32(if terminee { 0x03 } else { 0x00 });
    p.write_u32(0x04);
    p.write_u32(0x08);
    p.write_u32(0x10);
    (opcodes::SMSG_QUESTGIVER_REQUEST_ITEMS, p.data)
}

/// `SMSG_QUEST_QUERY_RESPONSE`, dans l'ordre de `Quest::InitializeQueryData` d'AzerothCore.
pub fn paquet_de_fiche(q: &Quete, perso: &Personnage) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u32(q.id);
    p.write_u32(2); // methode
    p.write_u32(q.niveau as u32);
    p.write_u32(q.niveau_min);
    p.write_u32(q.tri as u32);
    p.write_u32(q.genre);
    p.write_u32(q.joueurs_suggeres);
    for _ in 0..4 {
        p.write_u32(0); // reputation requise
    }
    p.write_u32(q.suivante);
    p.write_u32(q.difficulte_xp);
    p.write_u32(q.argent);
    p.write_u32(0); // argent au niveau maximum
    p.write_u32(q.sort);
    p.write_u32(0); // sort lance
    p.write_u32(0); // honneur
    p.write_f32(0.0);
    p.write_u32(q.objet_de_depart);
    p.write_u32(q.drapeaux);
    for _ in 0..5 {
        p.write_u32(0); // titre, joueurs tues, talents, arene, masque de reputation
    }
    for (id, n) in q.recompenses {
        p.write_u32(id);
        p.write_u32(n);
    }
    for (id, n) in q.choix {
        p.write_u32(id);
        p.write_u32(n);
    }
    for _ in 0..15 {
        p.write_u32(0); // reputations recompensees
    }
    p.write_u32(0); // point d'interet : continent
    p.write_f32(0.0);
    p.write_f32(0.0);
    p.write_u32(0);
    p.write_string(&q.titre);
    p.write_string(&personnaliser(&q.objectifs, perso));
    p.write_string(&personnaliser(&q.description, perso));
    p.write_string(&q.zone);
    p.write_string(&personnaliser(&q.fin, perso));
    for (cible, n) in q.cibles {
        p.write_u32(cible);
        p.write_u32(n);
        p.write_u32(0); // objet lache
        p.write_u32(0);
    }
    for (id, n) in q.objets_requis {
        p.write_u32(id);
        p.write_u32(n);
    }
    for t in &q.textes_d_objectif {
        p.write_string(t);
    }
    (opcodes::SMSG_QUEST_QUERY_RESPONSE, p.data)
}

/// Valeurs d'un emplacement du journal (id, etat, comptes, minuteur).
fn champs_de_l_emplacement(champs: &mut Champs, emplacement: usize, quete: Option<&QueteEnCours>) {
    let base = champs::PLAYER_QUEST_LOG_START + 5 * emplacement as u32;
    match quete {
        Some(q) => {
            champs.poser(base, q.id);
            champs.poser(base + 1, if q.terminee { QUEST_STATE_COMPLETE } else { 0 });
            champs.poser(base + 2, q.comptes[0] as u32 | (q.comptes[1] as u32) << 16);
            champs.poser(base + 3, q.comptes[2] as u32 | (q.comptes[3] as u32) << 16);
            champs.poser(base + 4, 0);
        }
        None => {
            for i in 0..5 {
                champs.poser(base + i, 0);
            }
        }
    }
}

/// Tous les champs de progression du joueur (journal, experience, argent, niveau, vie) a poser
/// dans son bloc de creation.
pub fn poser_la_progression(champs: &mut Champs, perso: &Personnage) {
    for (i, q) in perso.quetes.iter().enumerate().take(EMPLACEMENTS_DE_JOURNAL) {
        champs_de_l_emplacement(champs, i, Some(q));
    }
    champs.poser(champs::PLAYER_XP, perso.xp);
    champs.poser(champs::PLAYER_NEXT_LEVEL_XP, xp_pour_le_niveau(perso.niveau as u32));
    champs.poser(champs::PLAYER_FIELD_COINAGE, perso.argent);
}

/// `SMSG_UPDATE_OBJECT` avec un bloc VALUES du joueur.
fn paquet_de_valeurs(perso: &Personnage, champs: &Champs) -> Envoi {
    (opcodes::SMSG_UPDATE_OBJECT, crate::peuplement::paquet_de_valeurs(perso.guid, champs))
}

/// Champs d'experience, d'argent et de niveau apres un gain (`niveaux` gagnes, vides sinon).
pub fn champs_de_progression(perso: &Personnage, niveaux: &[u8]) -> Champs {
    let mut champs = Champs::nouveau();
    champs.poser(champs::PLAYER_XP, perso.xp);
    champs.poser(champs::PLAYER_NEXT_LEVEL_XP, xp_pour_le_niveau(perso.niveau as u32));
    champs.poser(champs::PLAYER_FIELD_COINAGE, perso.argent);
    if !niveaux.is_empty() {
        champs.poser(champs::UNIT_FIELD_LEVEL, perso.niveau as u32);
        champs.poser(champs::UNIT_FIELD_HEALTH, vie_du_joueur(perso.niveau));
        champs.poser(champs::UNIT_FIELD_MAXHEALTH, vie_du_joueur(perso.niveau));
    }
    champs
}

/// `SMSG_LEVELUP_INFO` d'un niveau gagne.
pub fn paquet_de_montee(niveau: u8) -> Envoi {
    let mut montee = Packet::new(0);
    montee.write_u32(niveau as u32);
    montee.write_u32(10);
    for _ in 0..12 {
        montee.write_u32(0);
    }
    (opcodes::SMSG_LEVELUP_INFO, montee.data)
}

/// Accepte une quete : journal, puis `SMSG_QUESTUPDATE_COMPLETE` si elle n'a pas d'objectif.
pub fn accepter(perso: &mut Personnage, q: &Quete) -> Vec<Envoi> {
    if perso.emplacement_de_la_quete(q.id).is_some() || perso.quetes_terminees.contains(&q.id) {
        return Vec::new();
    }
    if perso.quetes.len() >= EMPLACEMENTS_DE_JOURNAL {
        return vec![(opcodes::SMSG_QUESTLOG_FULL, Vec::new())];
    }
    let terminee = q.sans_objectif();
    perso.quetes.push(QueteEnCours { id: q.id, terminee, comptes: [0; 4] });
    let emplacement = perso.quetes.len() - 1;
    let mut champs = Champs::nouveau();
    champs_de_l_emplacement(&mut champs, emplacement, perso.quetes.last());
    let mut envois = vec![paquet_de_valeurs(perso, &champs)];
    if terminee {
        envois.push((opcodes::SMSG_QUESTUPDATE_COMPLETE, q.id.to_le_bytes().to_vec()));
    }
    envois
}

/// Retire la quete d'un emplacement (abandon) et retasse le journal comme le client l'attend.
pub fn abandonner(perso: &mut Personnage, emplacement: usize) -> Vec<Envoi> {
    if emplacement >= perso.quetes.len() {
        return Vec::new();
    }
    perso.quetes.remove(emplacement);
    let mut champs = Champs::nouveau();
    for i in emplacement..EMPLACEMENTS_DE_JOURNAL {
        champs_de_l_emplacement(&mut champs, i, perso.quetes.get(i));
    }
    vec![paquet_de_valeurs(perso, &champs)]
}

/// TSK-1000 : `CMSG_QUESTLOG_SWAP_QUEST` -- deux emplacements du journal echanges, leurs champs renvoyes.
pub fn echanger(perso: &mut Personnage, premier: usize, second: usize) -> Vec<Envoi> {
    if premier == second || premier >= perso.quetes.len() || second >= perso.quetes.len() {
        return Vec::new();
    }
    perso.quetes.swap(premier, second);
    let mut champs = Champs::nouveau();
    champs_de_l_emplacement(&mut champs, premier, perso.quetes.get(premier));
    champs_de_l_emplacement(&mut champs, second, perso.quetes.get(second));
    vec![paquet_de_valeurs(perso, &champs)]
}

/// Rend une quete terminee : recompenses, experience, niveaux, journal.
pub fn rendre(perso: &mut Personnage, q: &Quete) -> Vec<Envoi> {
    let Some(emplacement) = perso.emplacement_de_la_quete(q.id) else { return Vec::new() };
    if !perso.quetes[emplacement].terminee {
        return Vec::new();
    }
    let xp = xp_de_la_quete(q);
    let argent = q.argent;
    perso.quetes.remove(emplacement);
    perso.quetes_terminees.push(q.id);
    perso.argent = perso.argent.saturating_add(argent);
    let niveaux = perso.gagner_de_l_xp(xp);

    let mut envois = Vec::new();
    let mut fin = Packet::new(0);
    fin.write_u32(q.id);
    fin.write_u32(0);
    fin.write_u32(xp);
    fin.write_u32(argent);
    fin.write_u32(0); // honneur
    fin.write_u32(0); // talents
    fin.write_u32(0); // arene
    envois.push((opcodes::SMSG_QUESTGIVER_QUEST_COMPLETE, fin.data));
    if xp > 0 {
        let mut gain = Packet::new(0);
        gain.write_u64(0);
        gain.write_u32(xp);
        gain.write_u8(1);
        gain.write_u8(0);
        envois.push((opcodes::SMSG_LOG_XPGAIN, gain.data));
    }
    for niveau in &niveaux {
        envois.push(paquet_de_montee(*niveau));
    }
    let mut champs = champs_de_progression(perso, &niveaux);
    for i in emplacement..EMPLACEMENTS_DE_JOURNAL {
        champs_de_l_emplacement(&mut champs, i, perso.quetes.get(i));
    }
    envois.push(paquet_de_valeurs(perso, &champs));
    envois
}

/// Progression d'une cible tuee : comptes du journal, `SMSG_QUESTUPDATE_ADD_KILL`, et
/// `SMSG_QUESTUPDATE_COMPLETE` quand toutes les cibles sont atteintes. Pour l'etape combat.
pub fn noter_une_cible(perso: &mut Personnage, quetes: &[Quete], entree: u32, guid_de_la_cible: u64) -> Vec<Envoi> {
    let mut envois = Vec::new();
    for q in quetes {
        let Some(emplacement) = perso.emplacement_de_la_quete(q.id) else { continue };
        if perso.quetes[emplacement].terminee {
            continue;
        }
        for (i, (cible, requis)) in q.cibles.iter().enumerate() {
            if *cible != entree || perso.quetes[emplacement].comptes[i] as u32 >= *requis {
                continue;
            }
            perso.quetes[emplacement].comptes[i] += 1;
            let actuel = perso.quetes[emplacement].comptes[i] as u32;
            let mut p = Packet::new(0);
            p.write_u32(q.id);
            p.write_u32(entree);
            p.write_u32(actuel);
            p.write_u32(*requis);
            p.write_u64(guid_de_la_cible);
            envois.push((opcodes::SMSG_QUESTUPDATE_ADD_KILL, p.data));
            let tout_atteint = q
                .cibles
                .iter()
                .enumerate()
                .all(|(k, (c, r))| *c == 0 || perso.quetes[emplacement].comptes[k] as u32 >= *r)
                && q.objets_requis.iter().all(|(id, _)| *id == 0);
            if tout_atteint {
                perso.quetes[emplacement].terminee = true;
                envois.push((opcodes::SMSG_QUESTUPDATE_COMPLETE, q.id.to_le_bytes().to_vec()));
            }
            let mut champs = Champs::nouveau();
            champs_de_l_emplacement(&mut champs, emplacement, perso.quetes.get(emplacement));
            envois.push(paquet_de_valeurs(perso, &champs));
        }
    }
    envois
}

/// TSK-984 suite 3 : `SMSG_INVENTORY_CHANGE_FAILURE` sans objet (code seul).
pub fn message_systeme_d_inventaire(code: u8) -> Envoi {
    let mut p = Packet::new(0);
    p.write_u8(code);
    p.write_u64(0);
    p.write_u64(0);
    p.write_u8(0);
    (opcodes::SMSG_INVENTORY_CHANGE_FAILURE, p.data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_net::world::gossip::{parse_gossip_message, parse_npc_text_update, parse_quest_details, parse_quest_offer_reward, parse_quest_query_response, parse_quest_request_items, parse_questgiver_quest_list};
    use quest3d_net::world::progression::{parse_levelup_info, parse_log_xpgain};
    use quest3d_net::world::update_object::{parse_update_object, ObjectUpdate};
    use std::path::Path;

    fn base() -> Base {
        Base::ouvrir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests_data/acore/elwynn.sqlite")).unwrap()
    }

    fn perso() -> Personnage {
        Personnage {
            guid: 3, nom: "Garde".into(), race: 1, classe: 1, genre: 1, peau: 0, visage: 0, coiffure: 0, couleur_des_cheveux: 0,
            pilosite: 0, niveau: 1, carte: 0, zone: 12, x: 0.0, y: 0.0, z: 0.0, orientation: 0.0, xp: 0, argent: 0,
            quetes: Vec::new(), quetes_terminees: Vec::new(), ..Personnage::vide()
        }
    }

    fn paquet((opcode, corps): Envoi) -> Packet {
        Packet::with_data(opcode, corps)
    }

    #[test]
    fn les_textes_sont_personnalises() {
        let p = perso();
        assert_eq!(personnaliser("Hello $N, $c of the $r.$BBye $Gsir:madam;.", &p), "Hello Garde, warrior of the human.\nBye madam.");
        assert_eq!(personnaliser("Costs $5", &p), "Costs $5");
    }

    #[test]
    fn l_offre_suit_la_chaine_des_quetes() {
        let base = base();
        let mut p = perso();
        let willem = offre_de(&base, 823, &p);
        assert!(willem.proposees.iter().any(|q| q.id == 783));
        let mcbride = offre_de(&base, 197, &p);
        assert!(!mcbride.proposees.iter().any(|q| q.id == 7), "7 attend 783");
        p.quetes_terminees.push(783);
        let mcbride = offre_de(&base, 197, &p);
        assert!(mcbride.proposees.iter().any(|q| q.id == 7));
    }

    #[test]
    fn menu_liste_texte_et_details_sont_relus_par_le_client() {
        let base = base();
        let p = perso();
        let offre = offre_de(&base, 823, &p);
        let mut menu = paquet(paquet_de_menu(&base, 0x42, 57020, &offre).expect("menu de Willem"));
        let lu = parse_gossip_message(&mut menu).unwrap();
        assert_eq!((lu.npc_guid, lu.menu_id, lu.title_text_id), (0x42, 57020, 50016));
        let menace = lu.quests.iter().find(|q| q.quest_id == 783).expect("783 proposee");
        assert_eq!((menace.quest_icon, menace.title.as_str()), (2, "A Threat Within"));

        let mut liste = paquet(paquet_de_liste(0x42, &offre));
        let lu = parse_questgiver_quest_list(&mut liste).unwrap();
        assert!(lu.quests.iter().any(|q| q.quest_id == 783));

        let mut texte = paquet(paquet_de_texte(&base, 50016, &p));
        let (id, masculin, _) = parse_npc_text_update(&mut texte).unwrap();
        assert_eq!(id, 50016);
        assert!(masculin.starts_with("Hello there, warrior."), "{masculin}");

        let q = base.quete(783).unwrap();
        let mut details = paquet(paquet_de_details(0x42, &q, &p));
        let lu = parse_quest_details(&mut details).unwrap();
        assert_eq!((lu.npc_guid, lu.quest_id, lu.title.as_str()), (0x42, 783, "A Threat Within"));
        assert!(lu.details.contains("young warrior"));
        assert_eq!(lu.reward_xp, xp_de_la_quete(&q));

        let mut fiche = paquet(paquet_de_fiche(&base.quete(7).unwrap(), &p));
        let lu = parse_quest_query_response(&mut fiche).unwrap();
        assert_eq!((lu.quest_id, lu.level, lu.reward_money), (7, 2, 25));
        assert_eq!(lu.required_npc_or_go[0], (6, 8));
        assert_eq!(lu.title, "Kobold Camp Cleanup");
    }

    #[test]
    fn accepter_rendre_et_monter_de_niveau() {
        let base = base();
        let mut p = perso();
        p.xp = 390;
        let q = base.quete(783).unwrap();
        let envois = accepter(&mut p, &q);
        assert_eq!(envois.len(), 2, "journal puis QUESTUPDATE_COMPLETE");
        assert_eq!(envois[1].0, opcodes::SMSG_QUESTUPDATE_COMPLETE);
        match parse_update_object(paquet(envois[0].clone())).first() {
            Some(ObjectUpdate::Values { guid, fields }) => {
                assert_eq!(*guid, 3);
                assert_eq!(fields.quest_log[0][0], Some(783));
                assert_eq!(fields.quest_log[0][1], Some(1));
            }
            autre => panic!("{autre:?}"),
        }
        assert!(accepter(&mut p, &q).is_empty(), "deja dans le journal");

        let mut offre = paquet(paquet_d_offre_de_recompense(0x42, &q, &p));
        let lu = parse_quest_offer_reward(&mut offre).unwrap();
        assert_eq!(lu.quest_id, 783);
        let mut demande = paquet(paquet_de_demande(0x42, &base.quete(7).unwrap(), &p, false));
        assert!(!parse_quest_request_items(&mut demande).unwrap().completable);

        let envois = rendre(&mut p, &q);
        assert_eq!(envois[0].0, opcodes::SMSG_QUESTGIVER_QUEST_COMPLETE);
        let gain = parse_log_xpgain(&mut paquet(envois[1].clone())).unwrap();
        assert_eq!(gain.total, xp_de_la_quete(&q));
        let montee = parse_levelup_info(&mut paquet(envois[2].clone())).unwrap();
        assert_eq!(montee.niveau, 2);
        assert_eq!((p.niveau, p.xp, p.quetes.len(), p.quetes_terminees), (2, 390 + xp_de_la_quete(&q) - 400, 0, vec![783]));
        match parse_update_object(paquet(envois[3].clone())).first() {
            Some(ObjectUpdate::Values { fields, .. }) => {
                assert_eq!(fields.quest_log[0][0], Some(0));
                assert_eq!(fields.level, Some(2));
                assert_eq!(fields.xp, Some(p.xp));
                assert_eq!(fields.next_level_xp, Some(900));
            }
            autre => panic!("{autre:?}"),
        }
    }

    #[test]
    fn les_cibles_tuees_terminent_la_quete() {
        let base = base();
        let mut p = perso();
        let q = base.quete(7).unwrap();
        accepter(&mut p, &q);
        assert!(!p.quetes[0].terminee);
        let quetes = vec![q.clone()];
        for _ in 0..7 {
            let envois = noter_une_cible(&mut p, &quetes, 6, 0xF130_0000_0600_0001);
            assert_eq!(envois.len(), 2);
        }
        let envois = noter_une_cible(&mut p, &quetes, 6, 0xF130_0000_0600_0001);
        assert_eq!(envois.len(), 3);
        assert_eq!(envois[1].0, opcodes::SMSG_QUESTUPDATE_COMPLETE);
        assert!(p.quetes[0].terminee);
        assert!(noter_une_cible(&mut p, &quetes, 6, 1).is_empty());
        assert_eq!(abandonner(&mut p, 0).len(), 1);
        assert!(p.quetes.is_empty());
    }
}
