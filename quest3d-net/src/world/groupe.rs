//! TSK-779 -- ordres de groupe, temps de jeu et jet de des des commandes « / ».
//!
//! Les ordres partent tels que le client d'origine les emet ; les reponses du
//! serveur (`SMSG_PARTY_COMMAND_RESULT`, `SMSG_GROUP_INVITE`, `SMSG_PLAYED_TIME`,
//! `MSG_RANDOM_ROLL`) deviennent des `EvenementGroupe`. La liste du groupe
//! (`SMSG_GROUP_LIST`) releve du service de groupe de TSK-785.

use crate::packet::Packet;
use crate::world::opcodes;

/// Un geste du joueur vers le serveur.
#[derive(Debug, Clone, PartialEq)]
pub enum OrdreGroupe {
    Inviter(String),
    Exclure(String),
    Quitter,
    Promouvoir(u64),
    ModeButin { methode: u32, maitre: u64, seuil: u32 },
    Accepter,
    Refuser,
    /// `CMSG_PUSHQUESTTOPARTY` : propose une quete du journal au groupe.
    PartagerQuete(u32),
    /// `CMSG_QUEST_CONFIRM_ACCEPT` : accepte la quete qu'un membre a partagee.
    ConfirmerQuete(u32),
    /// `CMSG_SUMMON_RESPONSE` : accepte ou refuse l'invocation proposee par `invocateur`.
    RepondreInvocation { invocateur: u64, accepte: bool },
    TempsJoue,
    Jet { min: u32, max: u32 },
    /// `CMSG_LOOT_ROLL` : `choix` 0 passer, 1 besoin, 2 cupidite, 3 desenchanter.
    JetDeButin { source: u64, emplacement: u32, choix: u8 },
    /// `CMSG_GROUP_RAID_CONVERT` : le chef convertit le groupe en raid (le serveur n'offre pas le retour).
    ConvertirEnRaid,
    /// `CMSG_GROUP_CHANGE_SUB_GROUP` : deplace un membre (chef ou assistant, 8 sous-groupes de 0 a 7).
    DeplacerSousGroupe { nom: String, groupe: u8 },
    /// `CMSG_GROUP_ASSISTANT_LEADER` : le chef promeut ou retire un assistant.
    Assistant { guid: u64, actif: bool },
    /// `MSG_PARTY_ASSIGNMENT` : `role` 0 tank principal, 1 assistant principal.
    Affectation { role: u8, actif: bool, guid: u64 },
    /// `MSG_RAID_TARGET_UPDATE` : pose la marque `symbole` (0 a 7) sur `guid` ; `guid` 0 la retire.
    Marque { symbole: u8, guid: u64 },
    /// `MSG_RAID_TARGET_UPDATE` avec le symbole 0xFF : demande la liste des marques.
    DemanderMarques,
    /// TSK-938 : `MSG_RAID_READY_CHECK` vide, lance la verification.
    LancerDisponibilite,
    /// `MSG_RAID_READY_CHECK_CONFIRM` : la reponse du joueur.
    RepondreDisponibilite(bool),
    /// `CMSG_LOOT_MASTER_GIVE` : butin, emplacement, joueur.
    DonnerLeButin { source: u64, emplacement: u8, joueur: u64 },
}

/// Un membre du groupe, hors le joueur local (le serveur ne le liste pas).
#[derive(Debug, Clone, PartialEq)]
pub struct MembreGroupe {
    pub nom: String,
    pub guid: u64,
    pub en_ligne: bool,
    pub sous_groupe: u8,
    /// Bits du serveur : 1 assistant, 2 tank principal, 4 assistant principal.
    pub drapeaux: u8,
    /// Role assigne (bits du serveur : 2 tank, 4 soigneur, 8 degats), 0 si aucun.
    pub role: u8,
}

/// Statistiques partielles d'un membre : seuls les champs portes par le masque sont `Some`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StatsMembre {
    pub guid: u64,
    /// Bit 0 du statut : le membre est connecte.
    pub en_ligne: Option<bool>,
    pub vie: Option<u32>,
    pub vie_max: Option<u32>,
    pub type_pouvoir: Option<u8>,
    pub pouvoir: Option<u16>,
    pub pouvoir_max: Option<u16>,
    pub niveau: Option<u16>,
    pub zone: Option<u16>,
    /// Auras du membre, en cases du serveur : `Some` (meme vide) quand le masque porte le bit des auras.
    pub auras: Option<Vec<AuraDeMembre>>,
}

/// Une aura vue par le paquet de statistiques (sans duree ni pile : le serveur ne les joint pas).
#[derive(Debug, Clone, PartialEq)]
pub struct AuraDeMembre {
    pub case: u8,
    pub sort: u32,
    pub drapeaux: u8,
}

/// Texte affiche pour un `MSG_QUEST_PUSH_RESULT` (`QuestShareMessages` d'AzerothCore), `nom` etant
/// le membre concerne. `None` pour un code inconnu ou sans message (0 : partage en cours).
pub fn texte_du_partage(nom: &str, message: u8) -> Option<String> {
    Some(match message {
        1 => format!("{nom} is unable to take that quest."),
        2 => format!("{nom} has accepted your quest."),
        3 => format!("{nom} has declined your quest."),
        4 => format!("{nom} is busy."),
        5 => format!("{nom}'s quest log is full."),
        6 => format!("{nom} is already on that quest."),
        7 => format!("{nom} has already completed that quest."),
        8 => "That quest cannot be shared today.".to_string(),
        9 => "The shared quest has expired.".to_string(),
        10 => "You must be in a group to share a quest.".to_string(),
        _ => return None,
    })
}

/// Ce que le serveur repond.
#[derive(Debug, Clone, PartialEq)]
pub enum EvenementGroupe {
    /// `operation` : 0 inviter, 1 exclure, 2 quitter ; `resultat` : `PartyResult`.
    Resultat { operation: u32, nom: String, resultat: u32 },
    Invitation { nom: String },
    Refus { nom: String },
    TempsJoue { total: u32, niveau: u32 },
    Jet { min: u32, max: u32, jet: u32, guid: u64 },
    /// `SMSG_GROUP_LIST` : la composition complete du groupe, a chaque changement.
    Liste { chef: u64, membres: Vec<MembreGroupe>, methode_butin: u8, maitre: u64, seuil: u8, role_local: u8,
        /// Bits du serveur : 1 champ de bataille, 2 raid, 4 restreint LFG, 8 LFG.
        type_de_groupe: u8, sous_groupe_local: u8, drapeaux_locaux: u8 },
    /// `SMSG_PARTY_MEMBER_STATS[_FULL]` : les champs que le serveur a joints au masque,
    /// y compris pour un membre hors de portee dont l'entite n'existe pas (C03).
    Stats(StatsMembre),
    /// `SMSG_SUMMON_REQUEST` : un joueur propose de nous invoquer (zone, delai avant refus automatique en ms).
    InvocationProposee { invocateur: u64, zone: u32, delai_ms: u32 },
    /// `SMSG_QUEST_CONFIRM_ACCEPT` : un membre propose une quete.
    QueteProposee { quete: u32, titre: String, guid: u64 },
    /// `SMSG_LOOT_START_ROLL` : un objet est mis aux des. `masque` : 1 passer, 2 besoin, 4 cupidite, 8 desenchanter.
    DebutJet { source: u64, emplacement: u32, objet: u32, nombre: u32, delai_ms: u32, masque: u8 },
    /// `SMSG_LOOT_ROLL` : le vote d'un joueur (`tirage` ; `choix` comme `JetDeButin`).
    VoteDeJet { source: u64, emplacement: u32, joueur: u64, tirage: u8, choix: u8 },
    /// `SMSG_LOOT_ROLL_WON` : le gagnant, la mise aux des est close.
    JetGagne { source: u64, emplacement: u32, objet: u32, gagnant: u64, tirage: u8, choix: u8 },
    /// `SMSG_LOOT_ALL_PASSED` : personne n'a voulu de l'objet, la mise aux des est close.
    TousOntPasse { source: u64, emplacement: u32, objet: u32 },
    /// `MSG_QUEST_PUSH_RESULT` : reponse a un partage (`QuestShareMessages` du serveur).
    ResultatPartage { guid: u64, message: u8 },
    /// `SMSG_GROUP_DESTROYED` ou `SMSG_GROUP_UNINVITE` : le joueur n'est plus en groupe.
    Dissous,
    /// `MSG_RAID_TARGET_UPDATE` : une marque posee (`guid` 0 : retiree) sur le symbole 0 a 7.
    Marque { symbole: u8, guid: u64 },
    /// `MSG_RAID_TARGET_UPDATE` en liste : les marques posees, symbole et cible.
    Marques(Vec<(u8, u64)>),
    /// TSK-938 -- `MSG_RAID_READY_CHECK` : un chef lance la verification de disponibilite.
    Disponibilite { initiateur: u64 },
    /// `MSG_RAID_READY_CHECK_CONFIRM` : la reponse d'un membre.
    ReponseDisponibilite { guid: u64, prete: bool },
    /// `MSG_RAID_READY_CHECK_FINISHED` : fin de la verification.
    FinDisponibilite,
    /// `SMSG_GROUP_SET_LEADER` : le nouveau chef, par son nom.
    Chef { nom: String },
    /// `SMSG_REAL_GROUP_UPDATE` : type de groupe, nombre de membres, chef.
    MiseAJourReelle { genre: u8, membres: u32, chef: u64 },
    /// `SMSG_RAID_GROUP_ONLY` : la zone exige un raid (temps restant en ms, raison).
    RaidSeulement { reste_ms: u32, raison: u32 },
    /// `SMSG_LOOT_MASTER_LIST` : les joueurs a qui le maitre du butin peut donner.
    CandidatsDuButin(Vec<u64>),
    /// `SMSG_LOOT_MONEY_NOTIFY` : argent recu (`seul` : pas de partage).
    ArgentDuButin { montant: u32, seul: bool },
    /// `SMSG_LOOT_CLEAR_MONEY` : l'argent du butin ouvert a ete pris.
    ArgentRetire,
    /// `SMSG_LOOT_RELEASE_RESPONSE` : le serveur confirme la fermeture du butin.
    ButinRelache { source: u64 },
}

pub fn construire(ordre: &OrdreGroupe) -> Packet {
    match ordre {
        OrdreGroupe::Inviter(nom) => {
            let mut p = Packet::new(opcodes::CMSG_GROUP_INVITE);
            p.write_string(nom);
            p.write_u32(0);
            p
        }
        OrdreGroupe::Exclure(nom) => {
            let mut p = Packet::new(opcodes::CMSG_GROUP_UNINVITE);
            p.write_string(nom);
            p
        }
        OrdreGroupe::Quitter => Packet::new(opcodes::CMSG_GROUP_DISBAND),
        OrdreGroupe::Promouvoir(guid) => {
            let mut p = Packet::new(opcodes::CMSG_GROUP_SET_LEADER);
            p.write_u64(*guid);
            p
        }
        OrdreGroupe::ModeButin { methode, maitre, seuil } => {
            let mut p = Packet::new(opcodes::CMSG_LOOT_METHOD);
            p.write_u32(*methode);
            p.write_u64(*maitre);
            p.write_u32(*seuil);
            p
        }
        OrdreGroupe::ConvertirEnRaid => Packet::new(opcodes::CMSG_GROUP_RAID_CONVERT),
        OrdreGroupe::DeplacerSousGroupe { nom, groupe } => {
            let mut p = Packet::new(opcodes::CMSG_GROUP_CHANGE_SUB_GROUP);
            p.write_string(nom);
            p.write_u8(*groupe);
            p
        }
        OrdreGroupe::Assistant { guid, actif } => {
            let mut p = Packet::new(opcodes::CMSG_GROUP_ASSISTANT_LEADER);
            p.write_u64(*guid);
            p.write_u8(u8::from(*actif));
            p
        }
        OrdreGroupe::LancerDisponibilite => Packet::new(opcodes::MSG_RAID_READY_CHECK),
        OrdreGroupe::RepondreDisponibilite(prete) => {
            // TSK-938 : la reponse part sur MSG_RAID_READY_CHECK avec un octet (AzerothCore
            // `HandleRaidReadyCheckOpcode`) ; MSG_RAID_READY_CHECK_CONFIRM n'a pas de handler client->serveur.
            let mut p = Packet::new(opcodes::MSG_RAID_READY_CHECK);
            p.write_u8(u8::from(*prete));
            p
        }
        OrdreGroupe::DonnerLeButin { source, emplacement, joueur } => {
            let mut p = Packet::new(opcodes::CMSG_LOOT_MASTER_GIVE);
            p.write_u64(*source);
            p.write_u8(*emplacement);
            p.write_u64(*joueur);
            p
        }
        OrdreGroupe::Affectation { role, actif, guid } => {
            let mut p = Packet::new(opcodes::MSG_PARTY_ASSIGNMENT);
            p.write_u8(*role);
            p.write_u8(u8::from(*actif));
            p.write_u64(*guid);
            p
        }
        OrdreGroupe::Marque { symbole, guid } => {
            let mut p = Packet::new(opcodes::MSG_RAID_TARGET_UPDATE);
            p.write_u8(*symbole);
            p.write_u64(*guid);
            p
        }
        OrdreGroupe::DemanderMarques => {
            let mut p = Packet::new(opcodes::MSG_RAID_TARGET_UPDATE);
            p.write_u8(0xFF);
            p
        }
        OrdreGroupe::JetDeButin { source, emplacement, choix } => {
            let mut p = Packet::new(opcodes::CMSG_LOOT_ROLL);
            p.write_u64(*source);
            p.write_u32(*emplacement);
            p.write_u8(*choix);
            p
        }
        OrdreGroupe::PartagerQuete(quete) => {
            let mut p = Packet::new(opcodes::CMSG_PUSHQUESTTOPARTY);
            p.write_u32(*quete);
            p
        }
        OrdreGroupe::ConfirmerQuete(quete) => {
            let mut p = Packet::new(opcodes::CMSG_QUEST_CONFIRM_ACCEPT);
            p.write_u32(*quete);
            p
        }
        OrdreGroupe::RepondreInvocation { invocateur, accepte } => {
            let mut p = Packet::new(opcodes::CMSG_SUMMON_RESPONSE);
            p.write_u64(*invocateur);
            p.write_u8(u8::from(*accepte));
            p
        }
        OrdreGroupe::Accepter => {
            let mut p = Packet::new(opcodes::CMSG_GROUP_ACCEPT);
            p.write_u32(0);
            p
        }
        OrdreGroupe::Refuser => Packet::new(opcodes::CMSG_GROUP_DECLINE),
        OrdreGroupe::TempsJoue => {
            let mut p = Packet::new(opcodes::CMSG_PLAYED_TIME);
            p.write_u8(1);
            p
        }
        OrdreGroupe::Jet { min, max } => {
            let mut p = Packet::new(opcodes::MSG_RANDOM_ROLL);
            p.write_u32(*min);
            p.write_u32(*max);
            p
        }
    }
}

pub fn parse(opcode: u16, mut p: Packet) -> Option<EvenementGroupe> {
    match opcode {
        // Type 0 : `GUID de qui pose, symbole, GUID de la cible` ; type 1 : liste de `symbole, GUID`.
        opcodes::MSG_RAID_TARGET_UPDATE => {
            if !p.has_remaining(1) {
                return None;
            }
            if p.read_u8() == 0 {
                if !p.has_remaining(17) {
                    return None;
                }
                let _qui = p.read_u64();
                let symbole = p.read_u8();
                Some(EvenementGroupe::Marque { symbole, guid: p.read_u64() })
            } else {
                let mut v = Vec::new();
                while p.has_remaining(9) {
                    let symbole = p.read_u8();
                    v.push((symbole, p.read_u64()));
                }
                Some(EvenementGroupe::Marques(v))
            }
        }
        opcodes::SMSG_PARTY_COMMAND_RESULT => {
            if !p.has_remaining(4) {
                return None;
            }
            let operation = p.read_u32();
            let nom = p.read_string();
            if !p.has_remaining(4) {
                return None;
            }
            Some(EvenementGroupe::Resultat { operation, nom, resultat: p.read_u32() })
        }
        opcodes::SMSG_GROUP_INVITE => {
            if !p.has_remaining(2) {
                return None;
            }
            let _statut = p.read_u8();
            Some(EvenementGroupe::Invitation { nom: p.read_string() })
        }
        opcodes::SMSG_GROUP_DECLINE => Some(EvenementGroupe::Refus { nom: p.read_string() }),
        opcodes::SMSG_PLAYED_TIME => {
            if !p.has_remaining(8) {
                return None;
            }
            Some(EvenementGroupe::TempsJoue { total: p.read_u32(), niveau: p.read_u32() })
        }
        opcodes::SMSG_GROUP_DESTROYED | opcodes::SMSG_GROUP_UNINVITE => Some(EvenementGroupe::Dissous),
        opcodes::SMSG_GROUP_LIST => {
            if !p.has_remaining(4 + 8 + 8) {
                return None;
            }
            let type_de_groupe = p.read_u8();
            let sous_groupe_local = p.read_u8();
            let drapeaux_locaux = p.read_u8();
            let role_local = p.read_u8();
            // Groupe recherche par l'outil de donjons (LFG) : un octet d'etat
            // et l'identifiant du donjon precedent le GUID du groupe.
            if type_de_groupe & 0x08 != 0 {
                let _ = p.read_u8();
                let _ = p.read_u32();
            }
            let _guid_du_groupe = p.read_u64();
            let _compteur = p.read_u32();
            let nombre = p.read_u32();
            let mut membres = Vec::new();
            for _ in 0..nombre {
                if !p.has_remaining(1) {
                    return None;
                }
                let nom = p.read_string();
                if !p.has_remaining(8 + 4) {
                    return None;
                }
                let guid = p.read_u64();
                let en_ligne = p.read_u8() != 0;
                let sous_groupe = p.read_u8();
                let drapeaux = p.read_u8();
                let role = p.read_u8();
                membres.push(MembreGroupe { nom, guid, en_ligne, sous_groupe, drapeaux, role });
            }
            if !p.has_remaining(8) {
                return None;
            }
            let chef = p.read_u64();
            let (mut methode_butin, mut maitre, mut seuil) = (3, 0, 2);
            if nombre > 0 && p.has_remaining(10) {
                methode_butin = p.read_u8();
                maitre = p.read_u64();
                seuil = p.read_u8();
            }
            Some(EvenementGroupe::Liste { chef, membres, methode_butin, maitre, seuil, role_local, type_de_groupe, sous_groupe_local, drapeaux_locaux })
        }
        opcodes::SMSG_PARTY_MEMBER_STATS | opcodes::SMSG_PARTY_MEMBER_STATS_FULL => {
            // La variante complete prefixe un octet inutilise (WoWee `handlePartyMemberStats`).
            if opcode == opcodes::SMSG_PARTY_MEMBER_STATS_FULL {
                if !p.has_remaining(1) {
                    return None;
                }
                p.read_u8();
            }
            if !p.has_full_packed_guid() {
                return None;
            }
            let guid = p.read_packed_guid();
            if !p.has_remaining(4) {
                return None;
            }
            let masque = p.read_u32();
            let mut s = StatsMembre { guid, ..Default::default() };
            // Chaque champ est lu seulement s'il reste ses octets : un paquet tronque
            // rend ce qui a pu etre lu, comme le client d'origine.
            if masque & 0x01 != 0 && p.has_remaining(2) {
                s.en_ligne = Some(p.read_u16() & 1 != 0);
            }
            if masque & 0x02 != 0 && p.has_remaining(4) {
                s.vie = Some(p.read_u32());
            }
            if masque & 0x04 != 0 && p.has_remaining(4) {
                s.vie_max = Some(p.read_u32());
            }
            if masque & 0x08 != 0 && p.has_remaining(1) {
                s.type_pouvoir = Some(p.read_u8());
            }
            if masque & 0x10 != 0 && p.has_remaining(2) {
                s.pouvoir = Some(p.read_u16());
            }
            if masque & 0x20 != 0 && p.has_remaining(2) {
                s.pouvoir_max = Some(p.read_u16());
            }
            if masque & 0x40 != 0 && p.has_remaining(2) {
                s.niveau = Some(p.read_u16());
            }
            if masque & 0x80 != 0 && p.has_remaining(2) {
                s.zone = Some(p.read_u16());
            }
            if masque & 0x100 != 0 && p.has_remaining(4) {
                p.read_u32(); // position (x, y en u16), non utilisee
            }
            if masque & 0x200 != 0 && p.has_remaining(8) {
                let cases = p.read_u64();
                let mut auras = Vec::new();
                for case in 0..64u8 {
                    if cases & (1u64 << case) == 0 {
                        continue;
                    }
                    if !p.has_remaining(5) {
                        break;
                    }
                    let sort = p.read_u32();
                    let drapeaux = p.read_u8();
                    if sort != 0 {
                        auras.push(AuraDeMembre { case, sort, drapeaux });
                    }
                }
                s.auras = Some(auras);
            }
            // Le familier suit : il releve de TSK-789.
            Some(EvenementGroupe::Stats(s))
        }
        opcodes::SMSG_SUMMON_REQUEST => {
            if !p.has_remaining(16) {
                return None;
            }
            Some(EvenementGroupe::InvocationProposee { invocateur: p.read_u64(), zone: p.read_u32(), delai_ms: p.read_u32() })
        }
        opcodes::SMSG_QUEST_CONFIRM_ACCEPT => {
            if !p.has_remaining(5) {
                return None;
            }
            let quete = p.read_u32();
            let titre = p.read_string();
            // Le GUID de celui qui partage suit le titre (WoWee `handleQuestConfirmAccept`).
            let guid = if p.has_remaining(8) { p.read_u64() } else { 0 };
            Some(EvenementGroupe::QueteProposee { quete, titre, guid })
        }
        opcodes::MSG_QUEST_PUSH_RESULT => {
            if !p.has_remaining(9) {
                return None;
            }
            Some(EvenementGroupe::ResultatPartage { guid: p.read_u64(), message: p.read_u8() })
        }
        opcodes::SMSG_LOOT_START_ROLL => {
            // source(8) carte(4) emplacement(4) objet(4) suffixe(4) propriete(4) nombre(4) delai(4) masque(1)
            if !p.has_remaining(8 + 4 + 4 + 4 + 4 + 4 + 4 + 4 + 1) {
                return None;
            }
            let source = p.read_u64();
            let _carte = p.read_u32();
            let emplacement = p.read_u32();
            let objet = p.read_u32();
            let _suffixe = p.read_u32();
            let _propriete = p.read_u32();
            let nombre = p.read_u32();
            let delai_ms = p.read_u32();
            Some(EvenementGroupe::DebutJet { source, emplacement, objet, nombre, delai_ms, masque: p.read_u8() })
        }
        opcodes::SMSG_LOOT_ROLL => {
            // source(8) emplacement(4) joueur(8) objet(4) suffixe(4) propriete(4) tirage(1) choix(1) passe_auto(1)
            if !p.has_remaining(35) {
                return None;
            }
            let source = p.read_u64();
            let emplacement = p.read_u32();
            let joueur = p.read_u64();
            let _ = (p.read_u32(), p.read_u32(), p.read_u32());
            let (tirage, choix) = (p.read_u8(), p.read_u8());
            Some(EvenementGroupe::VoteDeJet { source, emplacement, joueur, tirage, choix })
        }
        opcodes::SMSG_LOOT_ROLL_WON => {
            // source(8) emplacement(4) objet(4) suffixe(4) propriete(4) gagnant(8) tirage(1) choix(1)
            if !p.has_remaining(34) {
                return None;
            }
            let source = p.read_u64();
            let emplacement = p.read_u32();
            let objet = p.read_u32();
            let _ = (p.read_u32(), p.read_u32());
            let gagnant = p.read_u64();
            let (tirage, choix) = (p.read_u8(), p.read_u8());
            Some(EvenementGroupe::JetGagne { source, emplacement, objet, gagnant, tirage, choix })
        }
        // TSK-938.
        opcodes::MSG_RAID_READY_CHECK => {
            let initiateur = if p.has_remaining(8) { p.read_u64() } else { 0 };
            Some(EvenementGroupe::Disponibilite { initiateur })
        }
        opcodes::MSG_RAID_READY_CHECK_CONFIRM => {
            if !p.has_remaining(9) {
                return None;
            }
            let guid = p.read_u64();
            Some(EvenementGroupe::ReponseDisponibilite { guid, prete: p.read_u8() != 0 })
        }
        opcodes::MSG_RAID_READY_CHECK_FINISHED => Some(EvenementGroupe::FinDisponibilite),
        opcodes::SMSG_GROUP_SET_LEADER => Some(EvenementGroupe::Chef { nom: p.read_string() }),
        opcodes::SMSG_REAL_GROUP_UPDATE => {
            if !p.has_remaining(13) {
                return None;
            }
            let genre = p.read_u8();
            let membres = p.read_u32();
            Some(EvenementGroupe::MiseAJourReelle { genre, membres, chef: p.read_u64() })
        }
        opcodes::SMSG_RAID_GROUP_ONLY => {
            if !p.has_remaining(8) {
                return None;
            }
            let reste_ms = p.read_u32();
            Some(EvenementGroupe::RaidSeulement { reste_ms, raison: p.read_u32() })
        }
        opcodes::SMSG_LOOT_MASTER_LIST => {
            if !p.has_remaining(1) {
                return None;
            }
            let n = p.read_u8() as usize;
            let mut v = Vec::with_capacity(n);
            for _ in 0..n {
                if !p.has_remaining(8) {
                    break;
                }
                v.push(p.read_u64());
            }
            Some(EvenementGroupe::CandidatsDuButin(v))
        }
        opcodes::SMSG_LOOT_MONEY_NOTIFY => {
            if !p.has_remaining(4) {
                return None;
            }
            let montant = p.read_u32();
            let seul = if p.has_remaining(1) { p.read_u8() != 0 } else { true };
            Some(EvenementGroupe::ArgentDuButin { montant, seul })
        }
        opcodes::SMSG_LOOT_CLEAR_MONEY => Some(EvenementGroupe::ArgentRetire),
        opcodes::SMSG_LOOT_RELEASE_RESPONSE => {
            if !p.has_remaining(8) {
                return None;
            }
            Some(EvenementGroupe::ButinRelache { source: p.read_u64() })
        }
        opcodes::SMSG_LOOT_ALL_PASSED => {
            // source(8) emplacement(4) objet(4) suffixe(4) propriete(4)
            if !p.has_remaining(24) {
                return None;
            }
            let source = p.read_u64();
            let emplacement = p.read_u32();
            let objet = p.read_u32();
            Some(EvenementGroupe::TousOntPasse { source, emplacement, objet })
        }
        opcodes::MSG_RANDOM_ROLL => {
            if !p.has_remaining(20) {
                return None;
            }
            Some(EvenementGroupe::Jet { min: p.read_u32(), max: p.read_u32(), jet: p.read_u32(), guid: p.read_u64() })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_invitation_part_comme_le_client_d_origine() {
        let p = construire(&OrdreGroupe::Inviter("Toile".into()));
        assert_eq!(p.opcode, opcodes::CMSG_GROUP_INVITE);
        assert_eq!(p.data, b"Toile\0\0\0\0\0");
    }

    /// TSK-938 : AzerothCore lit la reponse sur MSG_RAID_READY_CHECK (un octet), pas sur _CONFIRM.
    #[test]
    fn la_reponse_de_disponibilite_part_sur_le_ready_check() {
        let p = construire(&OrdreGroupe::RepondreDisponibilite(true));
        assert_eq!((p.opcode, p.data.as_slice()), (opcodes::MSG_RAID_READY_CHECK, &[1u8][..]));
    }

    #[test]
    fn le_mode_de_butin_porte_methode_maitre_et_seuil() {
        let p = construire(&OrdreGroupe::ModeButin { methode: 2, maitre: 7, seuil: 3 });
        assert_eq!(p.opcode, opcodes::CMSG_LOOT_METHOD);
        assert_eq!(p.data.len(), 16);
        assert_eq!(&p.data[..4], &2u32.to_le_bytes());
    }

    #[test]
    fn la_liste_du_groupe_se_lit_avec_son_chef_et_ses_membres() {
        let mut p = Packet::new(opcodes::SMSG_GROUP_LIST);
        p.write_u8(0);
        p.write_u8(0);
        p.write_u8(0);
        p.write_u8(0);
        p.write_u64(0x1000);
        p.write_u32(0);
        p.write_u32(1);
        p.write_string("Toile");
        p.write_u64(97);
        p.write_u8(1);
        p.write_u8(0);
        p.write_u8(0);
        p.write_u8(0);
        p.write_u64(97);
        p.write_u8(3);
        p.write_u64(0);
        p.write_u8(2);
        p.write_u8(0);
        p.write_u8(0);
        p.write_u8(0);
        assert_eq!(p.data.len(), 59, "la taille mesuree sur le serveur local");
        let lu = Packet::with_data(p.opcode, p.data.clone());
        assert_eq!(
            parse(opcodes::SMSG_GROUP_LIST, lu),
            Some(EvenementGroupe::Liste {
                chef: 97,
                membres: vec![MembreGroupe { nom: "Toile".into(), guid: 97, en_ligne: true, sous_groupe: 0, drapeaux: 0, role: 0 }],
                methode_butin: 3,
                maitre: 0,
                seuil: 2,
                role_local: 0,
                type_de_groupe: 0,
                sous_groupe_local: 0,
                drapeaux_locaux: 0,
            })
        );
    }

    #[test]
    fn les_stats_partielles_ne_rendent_que_les_champs_du_masque() {
        let mut p = Packet::new(opcodes::SMSG_PARTY_MEMBER_STATS);
        p.write_packed_guid(97);
        p.write_u32(0x01 | 0x02 | 0x04 | 0x40);
        p.write_u16(1);
        p.write_u32(300);
        p.write_u32(1200);
        p.write_u16(42);
        let lu = Packet::with_data(p.opcode, p.data.clone());
        assert_eq!(
            parse(opcodes::SMSG_PARTY_MEMBER_STATS, lu),
            Some(EvenementGroupe::Stats(StatsMembre {
                guid: 97,
                en_ligne: Some(true),
                vie: Some(300),
                vie_max: Some(1200),
                niveau: Some(42),
                ..Default::default()
            }))
        );
    }

    #[test]
    fn les_stats_completes_sautent_l_octet_de_tete_et_lisent_le_pouvoir() {
        let mut p = Packet::new(opcodes::SMSG_PARTY_MEMBER_STATS_FULL);
        p.write_u8(0);
        p.write_packed_guid(0x0102_0304);
        p.write_u32(0x08 | 0x10 | 0x20 | 0x80);
        p.write_u8(1);
        p.write_u16(55);
        p.write_u16(100);
        p.write_u16(1519);
        let lu = Packet::with_data(p.opcode, p.data.clone());
        let Some(EvenementGroupe::Stats(s)) = parse(opcodes::SMSG_PARTY_MEMBER_STATS_FULL, lu) else { panic!("stats attendues") };
        assert_eq!((s.guid, s.type_pouvoir, s.pouvoir, s.pouvoir_max, s.zone), (0x0102_0304, Some(1), Some(55), Some(100), Some(1519)));
        assert_eq!(s.vie, None, "un champ absent du masque reste None");
    }

    #[test]
    fn les_stats_lisent_les_auras_apres_la_position() {
        let mut p = Packet::new(opcodes::SMSG_PARTY_MEMBER_STATS);
        p.write_packed_guid(97);
        p.write_u32(0x100 | 0x200);
        p.write_u32(0x0001_0002); // position
        p.write_u64((1 << 0) | (1 << 5));
        p.write_u32(1459);
        p.write_u8(0x20);
        p.write_u32(770);
        p.write_u8(0x80);
        let lu = Packet::with_data(p.opcode, p.data.clone());
        let Some(EvenementGroupe::Stats(s)) = parse(opcodes::SMSG_PARTY_MEMBER_STATS, lu) else { panic!("stats attendues") };
        assert_eq!(
            s.auras,
            Some(vec![
                AuraDeMembre { case: 0, sort: 1459, drapeaux: 0x20 },
                AuraDeMembre { case: 5, sort: 770, drapeaux: 0x80 },
            ])
        );
    }

    #[test]
    fn un_masque_d_auras_vide_rend_some_vide() {
        let mut p = Packet::new(opcodes::SMSG_PARTY_MEMBER_STATS);
        p.write_packed_guid(97);
        p.write_u32(0x200);
        p.write_u64(0);
        let lu = Packet::with_data(p.opcode, p.data.clone());
        let Some(EvenementGroupe::Stats(s)) = parse(opcodes::SMSG_PARTY_MEMBER_STATS, lu) else { panic!("stats attendues") };
        assert_eq!(s.auras, Some(vec![]), "un retrait total doit effacer les anciennes auras");
    }

    #[test]
    fn le_partage_et_la_confirmation_d_une_quete_portent_son_numero() {
        let p = construire(&OrdreGroupe::PartagerQuete(783));
        assert_eq!((p.opcode, p.data.clone()), (opcodes::CMSG_PUSHQUESTTOPARTY, 783u32.to_le_bytes().to_vec()));
        let p = construire(&OrdreGroupe::ConfirmerQuete(783));
        assert_eq!((p.opcode, p.data.clone()), (opcodes::CMSG_QUEST_CONFIRM_ACCEPT, 783u32.to_le_bytes().to_vec()));
    }

    #[test]
    fn une_quete_proposee_se_lit_avec_son_titre_et_son_auteur() {
        let mut p = Packet::new(opcodes::SMSG_QUEST_CONFIRM_ACCEPT);
        p.write_u32(26);
        p.write_string("Kobold Candles");
        p.write_u64(97);
        let lu = Packet::with_data(p.opcode, p.data.clone());
        assert_eq!(
            parse(opcodes::SMSG_QUEST_CONFIRM_ACCEPT, lu),
            Some(EvenementGroupe::QueteProposee { quete: 26, titre: "Kobold Candles".into(), guid: 97 })
        );
    }

    #[test]
    fn le_resultat_d_un_partage_se_lit_et_un_paquet_court_est_refuse() {
        let mut p = Packet::new(opcodes::MSG_QUEST_PUSH_RESULT);
        p.write_u64(97);
        p.write_u8(5);
        let lu = Packet::with_data(p.opcode, p.data.clone());
        assert_eq!(parse(opcodes::MSG_QUEST_PUSH_RESULT, lu), Some(EvenementGroupe::ResultatPartage { guid: 97, message: 5 }));
        let court = Packet::with_data(p.opcode, vec![1, 2, 3]);
        assert_eq!(parse(opcodes::MSG_QUEST_PUSH_RESULT, court), None);
    }

    #[test]
    fn chaque_motif_de_refus_de_partage_a_son_texte() {
        assert_eq!(texte_du_partage("Toile", 5).as_deref(), Some("Toile's quest log is full."));
        assert_eq!(texte_du_partage("Toile", 6).as_deref(), Some("Toile is already on that quest."));
        assert_eq!(texte_du_partage("Toile", 7).as_deref(), Some("Toile has already completed that quest."));
        assert_eq!(texte_du_partage("Toile", 1).as_deref(), Some("Toile is unable to take that quest."));
        assert_eq!(texte_du_partage("", 10).as_deref(), Some("You must be in a group to share a quest."));
        assert_eq!(texte_du_partage("Toile", 0), None);
        assert_eq!(texte_du_partage("Toile", 200), None);
    }

    #[test]
    fn le_vote_de_jet_part_comme_le_client_d_origine() {
        let p = construire(&OrdreGroupe::JetDeButin { source: 0x1122, emplacement: 3, choix: 2 });
        assert_eq!(p.opcode, opcodes::CMSG_LOOT_ROLL);
        let mut attendu = 0x1122u64.to_le_bytes().to_vec();
        attendu.extend_from_slice(&3u32.to_le_bytes());
        attendu.push(2);
        assert_eq!(p.data, attendu);
    }

    #[test]
    fn la_mise_aux_des_se_lit_avec_son_delai_et_son_masque() {
        let mut p = Packet::new(opcodes::SMSG_LOOT_START_ROLL);
        p.write_u64(0xF130_0000_0000_0001);
        for v in [571u32, 2, 6948, 0, 0, 1, 60000] {
            p.write_u32(v);
        }
        p.write_u8(0x0F);
        let lu = Packet::with_data(p.opcode, p.data.clone());
        assert_eq!(
            parse(opcodes::SMSG_LOOT_START_ROLL, lu),
            Some(EvenementGroupe::DebutJet { source: 0xF130_0000_0000_0001, emplacement: 2, objet: 6948, nombre: 1, delai_ms: 60000, masque: 0x0F })
        );
        let court = Packet::with_data(p.opcode, p.data[..30].to_vec());
        assert_eq!(parse(opcodes::SMSG_LOOT_START_ROLL, court), None);
    }

    #[test]
    fn un_vote_le_gagnant_et_le_rejet_general_se_lisent() {
        let mut p = Packet::new(opcodes::SMSG_LOOT_ROLL);
        p.write_u64(7);
        p.write_u32(2);
        p.write_u64(97);
        for v in [6948u32, 0, 0] {
            p.write_u32(v);
        }
        p.write_u8(64);
        p.write_u8(1);
        p.write_u8(0);
        let lu = Packet::with_data(p.opcode, p.data.clone());
        assert_eq!(parse(opcodes::SMSG_LOOT_ROLL, lu), Some(EvenementGroupe::VoteDeJet { source: 7, emplacement: 2, joueur: 97, tirage: 64, choix: 1 }));

        let mut p = Packet::new(opcodes::SMSG_LOOT_ROLL_WON);
        p.write_u64(7);
        p.write_u32(2);
        for v in [6948u32, 0, 0] {
            p.write_u32(v);
        }
        p.write_u64(97);
        p.write_u8(64);
        p.write_u8(2);
        let lu = Packet::with_data(p.opcode, p.data.clone());
        assert_eq!(parse(opcodes::SMSG_LOOT_ROLL_WON, lu), Some(EvenementGroupe::JetGagne { source: 7, emplacement: 2, objet: 6948, gagnant: 97, tirage: 64, choix: 2 }));

        let mut p = Packet::new(opcodes::SMSG_LOOT_ALL_PASSED);
        p.write_u64(7);
        p.write_u32(2);
        for v in [6948u32, 0, 0] {
            p.write_u32(v);
        }
        let lu = Packet::with_data(p.opcode, p.data.clone());
        assert_eq!(parse(opcodes::SMSG_LOOT_ALL_PASSED, lu), Some(EvenementGroupe::TousOntPasse { source: 7, emplacement: 2, objet: 6948 }));
        let court = Packet::with_data(opcodes::SMSG_LOOT_ALL_PASSED, vec![0; 23]);
        assert_eq!(parse(opcodes::SMSG_LOOT_ALL_PASSED, court), None);
    }

    #[test]
    fn les_ordres_de_raid_partent_comme_le_serveur_les_lit() {
        let p = construire(&OrdreGroupe::ConvertirEnRaid);
        assert_eq!((p.opcode, p.data.len()), (opcodes::CMSG_GROUP_RAID_CONVERT, 0));
        let p = construire(&OrdreGroupe::DeplacerSousGroupe { nom: "Toile".into(), groupe: 3 });
        assert_eq!((p.opcode, p.data.clone()), (opcodes::CMSG_GROUP_CHANGE_SUB_GROUP, b"Toile\0\x03".to_vec()));
        let p = construire(&OrdreGroupe::Assistant { guid: 97, actif: true });
        let mut attendu = 97u64.to_le_bytes().to_vec();
        attendu.push(1);
        assert_eq!((p.opcode, p.data.clone()), (opcodes::CMSG_GROUP_ASSISTANT_LEADER, attendu));
        let p = construire(&OrdreGroupe::Affectation { role: 1, actif: false, guid: 97 });
        let mut attendu = vec![1, 0];
        attendu.extend_from_slice(&97u64.to_le_bytes());
        assert_eq!((p.opcode, p.data.clone()), (opcodes::MSG_PARTY_ASSIGNMENT, attendu));
    }

    #[test]
    fn la_liste_d_un_raid_garde_son_type_ses_sous_groupes_et_ses_drapeaux() {
        let mut p = Packet::new(opcodes::SMSG_GROUP_LIST);
        p.write_u8(0x02); // raid
        p.write_u8(3); // sous-groupe du joueur
        p.write_u8(1); // le joueur est assistant
        p.write_u8(0);
        p.write_u64(0x1000);
        p.write_u32(0);
        p.write_u32(1);
        p.write_string("Toile");
        p.write_u64(97);
        p.write_u8(1);
        p.write_u8(6); // sous-groupe du membre
        p.write_u8(2); // tank principal
        p.write_u8(0);
        p.write_u64(97);
        let lu = Packet::with_data(p.opcode, p.data.clone());
        let Some(EvenementGroupe::Liste { membres, type_de_groupe, sous_groupe_local, drapeaux_locaux, .. }) = parse(opcodes::SMSG_GROUP_LIST, lu) else { panic!("liste attendue") };
        assert_eq!((type_de_groupe, sous_groupe_local, drapeaux_locaux), (2, 3, 1));
        assert_eq!((membres[0].sous_groupe, membres[0].drapeaux), (6, 2));
    }

    #[test]
    fn des_stats_tronquees_rendent_ce_qui_a_pu_etre_lu() {
        let mut p = Packet::new(opcodes::SMSG_PARTY_MEMBER_STATS);
        p.write_packed_guid(97);
        p.write_u32(0x02 | 0x04);
        p.write_u32(300);
        p.write_u8(9);
        let lu = Packet::with_data(p.opcode, p.data.clone());
        let Some(EvenementGroupe::Stats(s)) = parse(opcodes::SMSG_PARTY_MEMBER_STATS, lu) else { panic!("stats attendues") };
        assert_eq!((s.vie, s.vie_max), (Some(300), None));
    }

    #[test]
    fn le_resultat_de_commande_se_lit() {
        let mut p = Packet::new(opcodes::SMSG_PARTY_COMMAND_RESULT);
        p.write_u32(0);
        p.write_string("Toile");
        p.write_u32(1);
        p.write_u32(0);
        let lu = Packet::with_data(p.opcode, p.data.clone());
        assert_eq!(
            parse(opcodes::SMSG_PARTY_COMMAND_RESULT, lu),
            Some(EvenementGroupe::Resultat { operation: 0, nom: "Toile".into(), resultat: 1 })
        );
    }

    #[test]
    fn marque_de_raid_ordre_et_reponses() {
        let p = construire(&OrdreGroupe::Marque { symbole: 7, guid: 0x1234 });
        assert_eq!(p.opcode, opcodes::MSG_RAID_TARGET_UPDATE);
        assert_eq!(p.data.len(), 1 + 8);
        assert_eq!(construire(&OrdreGroupe::DemanderMarques).data, vec![0xFF]);

        let mut u = Packet::new(opcodes::MSG_RAID_TARGET_UPDATE);
        u.write_u8(0);
        u.write_u64(5);
        u.write_u8(3);
        u.write_u64(0x99);
        assert_eq!(parse(opcodes::MSG_RAID_TARGET_UPDATE, u), Some(EvenementGroupe::Marque { symbole: 3, guid: 0x99 }));

        let mut l = Packet::new(opcodes::MSG_RAID_TARGET_UPDATE);
        l.write_u8(1);
        l.write_u8(0);
        l.write_u64(0);
        l.write_u8(1);
        l.write_u64(0x42);
        assert_eq!(
            parse(opcodes::MSG_RAID_TARGET_UPDATE, l),
            Some(EvenementGroupe::Marques(vec![(0, 0), (1, 0x42)]))
        );
    }

    /// TSK-833 : `SMSG_SUMMON_REQUEST` (guid, zone, delai) et `CMSG_SUMMON_RESPONSE` (guid, accepte) :
    /// format lu dans AzerothCore (`SpellEffects.cpp` `EffectSummonPlayer`, `HandleSummonResponseOpcode`).
    #[test]
    fn l_invocation_se_lit_et_se_repond() {
        let mut p = Packet::new(opcodes::SMSG_SUMMON_REQUEST);
        p.write_u64(0xA6);
        p.write_u32(12);
        p.write_u32(120_000);
        let lu = Packet::with_data(p.opcode, p.data.clone());
        assert_eq!(
            parse(opcodes::SMSG_SUMMON_REQUEST, lu),
            Some(EvenementGroupe::InvocationProposee { invocateur: 0xA6, zone: 12, delai_ms: 120_000 })
        );
        let r = construire(&OrdreGroupe::RepondreInvocation { invocateur: 0xA6, accepte: true });
        assert_eq!(r.opcode, opcodes::CMSG_SUMMON_RESPONSE);
        assert_eq!(r.data, [0xA6, 0, 0, 0, 0, 0, 0, 0, 1]);
    }
}
