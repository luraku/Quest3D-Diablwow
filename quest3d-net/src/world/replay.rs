//! TSK-958 -- journal binaire des paquets et relecture. En session, chaque trame recue ou envoyee
//! passe par `noter` (appelee des deux moities de socket) et finit dans `paquets.q3p` avec son
//! horodatage ; `rejouer` relit ce fichier dans un faux `WorldHandle` : les paquets serveur
//! repassent par `dispatch_packet` au rythme d'origine (ou accelere), les commandes du client
//! tombent dans un puits, et les mouvements que le joueur avait envoyes reviennent en
//! `WorldEvent::PositionRejouee` pour replacer l'avatar. Format : magique `Q3P1`, puis des
//! entrees `u8 genre` (0 recu, 1 envoye, 2 connexion), `u32 ms`, `u16 opcode`, `u32 taille`, octets.

use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;
use std::sync::{Mutex, OnceLock};
use quest3d_plateforme::time::Instant;

use super::dispatch::{dispatch_packet, WorldEvent, WorldHandle};
use super::opcodes;
use super::socket::{CharacterSummary, WorldEntryPoint};
use crate::packet::Packet;

pub const MAGIQUE: &[u8; 4] = b"Q3P1";
pub const RECU: u8 = 0;
pub const ENVOYE: u8 = 1;
pub const CONNEXION: u8 = 2;
/// TSK-1003 : la build du protocole enregistre (`u32`), ecrite avant la connexion : 12340 pour 3.3.5.
pub const VERSION: u8 = 3;
pub const BUILD_3_3_5: u32 = 12340;

struct Journal {
    fichier: BufWriter<quest3d_plateforme::fs::File>,
    debut: Instant,
}

static JOURNAL: OnceLock<Mutex<Option<Journal>>> = OnceLock::new();

fn journal() -> &'static Mutex<Option<Journal>> {
    JOURNAL.get_or_init(|| Mutex::new(None))
}

/// Ouvre (ou remplace) le journal ; `None` ferme l'enregistrement.
pub fn definir_le_journal(chemin: Option<&Path>) {
    let nouveau = chemin.and_then(|c| {
        if let Some(d) = c.parent() {
            let _ = quest3d_plateforme::fs::create_dir_all(d);
        }
        let mut f = BufWriter::new(quest3d_plateforme::fs::File::create(c).ok()?);
        f.write_all(MAGIQUE).ok()?;
        Some(Journal { fichier: f, debut: Instant::now() })
    });
    if let Ok(mut j) = journal().lock() {
        *j = nouveau;
    }
}

/// TSK-979 : ecoute en lecture seule des paquets recus, pour les addons (`Quest3D_RegisterPacketListener`).
type Ecoute = (std::collections::HashSet<u16>, std::sync::mpsc::SyncSender<(u16, Vec<u8>)>);

fn ecoute() -> &'static Mutex<Option<Ecoute>> {
    static E: OnceLock<Mutex<Option<Ecoute>>> = OnceLock::new();
    E.get_or_init(|| Mutex::new(None))
}

/// Remplace l'ecoute : seuls les opcodes donnes sont transmis (file bornee a 256, l'excedent est perdu).
pub fn ecouter(opcodes: std::collections::HashSet<u16>) -> std::sync::mpsc::Receiver<(u16, Vec<u8>)> {
    let (envoi, reception) = std::sync::mpsc::sync_channel(256);
    if let Ok(mut e) = ecoute().lock() {
        *e = Some((opcodes, envoi));
    }
    reception
}

pub fn ne_plus_ecouter() {
    if let Ok(mut e) = ecoute().lock() {
        *e = None;
    }
}

fn transmettre_aux_ecouteurs(opcode: u16, donnees: &[u8]) {
    let Ok(e) = ecoute().lock() else { return };
    let Some((opcodes, envoi)) = e.as_ref() else { return };
    if opcodes.contains(&opcode) {
        let _ = envoi.try_send((opcode, donnees.to_vec()));
    }
}

/// TSK-979 : le numero d'un opcode par son nom (`SMSG_MESSAGECHAT`), insensible a la casse.
pub fn numero_de_l_opcode(nom: &str) -> Option<u16> {
    static TABLE: OnceLock<std::collections::HashMap<String, u16>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let source = include_str!("opcodes.rs");
        let mut t = std::collections::HashMap::new();
        for ligne in source.lines() {
            let Some(reste) = ligne.trim().strip_prefix("pub const ") else { continue };
            let Some((nom, valeur)) = reste.split_once(": u16 = ") else { continue };
            let valeur = valeur.trim_end_matches(';').trim();
            if let Some(hex) = valeur.strip_prefix("0x").and_then(|h| u16::from_str_radix(h, 16).ok()) {
                t.insert(nom.to_uppercase(), hex);
            }
        }
        t
    });
    table.get(&nom.trim().to_uppercase()).copied()
}

/// Une entree du journal (sans effet sans journal ouvert).
pub fn noter(genre: u8, opcode: u16, donnees: &[u8]) {
    if genre == RECU {
        transmettre_aux_ecouteurs(opcode, donnees);
    }
    let Ok(mut j) = journal().lock() else { return };
    let Some(j) = j.as_mut() else { return };
    let ms = j.debut.elapsed().as_millis() as u32;
    let _ = ecrire_entree(&mut j.fichier, genre, ms, opcode, donnees);
}

fn ecrire_entree<W: Write>(w: &mut W, genre: u8, ms: u32, opcode: u16, donnees: &[u8]) -> std::io::Result<()> {
    w.write_all(&[genre])?;
    w.write_all(&ms.to_le_bytes())?;
    w.write_all(&opcode.to_le_bytes())?;
    w.write_all(&(donnees.len() as u32).to_le_bytes())?;
    w.write_all(donnees)
}

/// L'entree de connexion : ce que `WorldEvent::Connected` porte (point d'entree, guid, personnage).
/// TSK-1003 : note la build du protocole (une entree `VERSION`), pour qu'un journal se rejoue avec le bon crate.
pub fn noter_la_version(build: u32) {
    noter(VERSION, 0, &build.to_le_bytes());
}

/// La build notee dans un journal, s'il en a une.
pub fn version_du_journal(entrees: &[Entree]) -> Option<u32> {
    entrees.iter().find(|e| e.genre == VERSION).and_then(|e| e.donnees.get(..4)).map(|o| u32::from_le_bytes(o.try_into().unwrap()))
}

pub fn noter_la_connexion(entry: &WorldEntryPoint, player_guid: u64, personnage: Option<&CharacterSummary>) {
    noter_la_version(BUILD_3_3_5);
    let mut p = Packet::new(0);
    p.write_u64(player_guid);
    p.write_u32(entry.map_id);
    for v in [entry.x, entry.y, entry.z, entry.orientation] {
        p.write_f32(v);
    }
    if let Some(c) = personnage {
        p.write_u8(1);
        let texte = serde_json::to_string(c).unwrap_or_default();
        p.write_u32(texte.len() as u32);
        p.write_bytes(texte.as_bytes());
    } else {
        p.write_u8(0);
    }
    noter(CONNEXION, 0, &p.data);
}

/// Une entree relue.
#[derive(Debug, Clone, PartialEq)]
pub struct Entree {
    pub genre: u8,
    pub ms: u32,
    pub opcode: u16,
    pub donnees: Vec<u8>,
}

pub fn lire_le_journal(octets: &[u8]) -> Option<Vec<Entree>> {
    if octets.len() < 4 || &octets[..4] != MAGIQUE {
        return None;
    }
    let mut entrees = Vec::new();
    let mut o = 4usize;
    while o + 11 <= octets.len() {
        let genre = octets[o];
        let ms = u32::from_le_bytes(octets[o + 1..o + 5].try_into().ok()?);
        let opcode = u16::from_le_bytes(octets[o + 5..o + 7].try_into().ok()?);
        let taille = u32::from_le_bytes(octets[o + 7..o + 11].try_into().ok()?) as usize;
        o += 11;
        if o + taille > octets.len() {
            break;
        }
        entrees.push(Entree { genre, ms, opcode, donnees: octets[o..o + taille].to_vec() });
        o += taille;
    }
    Some(entrees)
}

/// L'entree de connexion decodee : (point d'entree, guid, personnage).
pub fn lire_la_connexion(donnees: &[u8]) -> Option<(WorldEntryPoint, u64, Option<CharacterSummary>)> {
    let mut p = Packet::with_data(0, donnees.to_vec());
    if !p.has_remaining(29) {
        return None;
    }
    let player_guid = p.read_u64();
    let map_id = p.read_u32();
    let entry = WorldEntryPoint { map_id, x: p.read_f32(), y: p.read_f32(), z: p.read_f32(), orientation: p.read_f32() };
    let personnage = if p.read_u8() == 1 && p.has_remaining(4) {
        let n = p.read_u32() as usize;
        let texte = p.read_bytes(n);
        serde_json::from_slice(&texte).ok()
    } else {
        None
    };
    Some((entry, player_guid, personnage))
}

/// Les opcodes de mouvement que le joueur envoie et dont la position vaut pour l'avatar.
fn est_un_mouvement_envoye(opcode: u16) -> bool {
    super::dispatch::is_incoming_move_opcode(opcode)
        || matches!(opcode, opcodes::MSG_MOVE_START_ASCEND | opcodes::MSG_MOVE_STOP_ASCEND | opcodes::MSG_MOVE_START_DESCEND | opcodes::CMSG_MOVE_SET_FLY)
}

/// TSK-985 : etat partage de la relecture, lu par l'interface.
#[derive(Debug, Clone, Default)]
pub struct EtatReplay {
    pub position_ms: u32,
    pub duree_ms: u32,
    pub pause: bool,
    pub vitesse: f32,
    /// (horodatage, libelle) : changements de carte, debuts de combat, niveaux.
    pub marqueurs: Vec<(u32, String)>,
    pub termine: bool,
}

/// TSK-985 : ce que l'interface demande au fil de relecture.
#[derive(Debug, Clone, PartialEq)]
pub enum CommandeReplay {
    Pause(bool),
    Vitesse(f32),
    /// Position cible en ms ; en arriere, le journal repart du debut et rattrape sans attente.
    Sauter(u32),
}

/// Les marqueurs d'un journal : (ms, libelle).
pub fn marqueurs(entrees: &[Entree]) -> Vec<(u32, String)> {
    let mut m = Vec::new();
    let mut en_combat = false;
    for e in entrees.iter().filter(|e| e.genre == RECU) {
        match e.opcode {
            opcodes::SMSG_NEW_WORLD => m.push((e.ms, "nouvelle carte".to_string())),
            opcodes::SMSG_ATTACKSTART if !en_combat => {
                en_combat = true;
                m.push((e.ms, "combat".to_string()));
            }
            opcodes::SMSG_ATTACKSTOP => en_combat = false,
            opcodes::SMSG_LEVELUP_INFO => m.push((e.ms, "niveau".to_string())),
            _ => {}
        }
    }
    m
}

/// Nom d'un opcode d'apres `opcodes.rs` (lu a la compilation), sinon l'hexadecimal.
pub fn nom_de_l_opcode(opcode: u16) -> String {
    static TABLE: OnceLock<std::collections::HashMap<u16, &'static str>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let source = include_str!("opcodes.rs");
        let mut t = std::collections::HashMap::new();
        for ligne in source.lines() {
            let Some(reste) = ligne.trim().strip_prefix("pub const ") else { continue };
            let Some((nom, valeur)) = reste.split_once(": u16 = ") else { continue };
            let valeur = valeur.trim_end_matches(';').trim();
            if let Some(hex) = valeur.strip_prefix("0x").and_then(|h| u16::from_str_radix(h, 16).ok()) {
                t.entry(hex).or_insert(nom);
            }
        }
        t
    });
    table.get(&opcode).map(|n| n.to_string()).unwrap_or_else(|| format!("0x{opcode:03X}"))
}

/// `--replay-info` : resume lisible d'un journal (duree, personnage, volumes par opcode).
pub fn resume(chemin: &Path) -> Result<String, String> {
    let octets = quest3d_plateforme::fs::read(chemin).map_err(|e| format!("{} : {e}", chemin.display()))?;
    let entrees = lire_le_journal(&octets).ok_or_else(|| format!("{} n'est pas un journal Q3P1", chemin.display()))?;
    let duree = entrees.last().map(|e| e.ms).unwrap_or(0);
    let mut texte = format!("{} : {} entrees, {:.1} s, {} Ko\n", chemin.display(), entrees.len(), f64::from(duree) / 1000.0, octets.len() / 1024);
    if let Some((entry, guid, perso)) = entrees.iter().find(|e| e.genre == CONNEXION).and_then(|e| lire_la_connexion(&e.donnees)) {
        texte.push_str(&format!(
            "personnage : {} (guid 0x{guid:X}), carte {} a ({:.1}, {:.1}, {:.1})\n",
            perso.map(|p| format!("{} niveau {}", p.name, p.level)).unwrap_or_else(|| "?".into()),
            entry.map_id,
            entry.x,
            entry.y,
            entry.z
        ));
    }
    for (ms, libelle) in marqueurs(&entrees) {
        texte.push_str(&format!("  {:>7.1} s  {libelle}\n", f64::from(ms) / 1000.0));
    }
    let mut par_opcode: std::collections::HashMap<(u8, u16), (usize, usize)> = std::collections::HashMap::new();
    for e in &entrees {
        if e.genre != CONNEXION && e.genre != VERSION {
            let v = par_opcode.entry((e.genre, e.opcode)).or_default();
            v.0 += 1;
            v.1 += e.donnees.len();
        }
    }
    let mut lignes: Vec<_> = par_opcode.into_iter().collect();
    lignes.sort_by_key(|l| std::cmp::Reverse(l.1 .1));
    texte.push_str(&format!("{} opcodes distincts, les 30 plus volumineux :\n", lignes.len()));
    for ((genre, opcode), (n, octets)) in lignes.into_iter().take(30) {
        texte.push_str(&format!("  {} {:<44} {:>7} x {:>10} o\n", if genre == RECU { "<-" } else { "->" }, nom_de_l_opcode(opcode), n, octets));
    }
    Ok(texte)
}

/// Relit un journal dans un faux `WorldHandle`. `vitesse` : 1.0 au rythme d'origine, 0 sans attente.
/// Rend aussi l'etat partage et le canal de commandes (TSK-985).
pub fn rejouer(chemin: PathBuf, vitesse: f32) -> (WorldHandle, std::sync::Arc<Mutex<EtatReplay>>, std::sync::mpsc::Sender<CommandeReplay>) {
    let (events_tx, events_rx) = channel::<WorldEvent>();
    let (commands_tx, commands_rx) = channel();
    let (controle_tx, controle_rx) = channel::<CommandeReplay>();
    let etat = std::sync::Arc::new(Mutex::new(EtatReplay { vitesse, ..Default::default() }));
    let etat_fil = etat.clone();
    // Puits des commandes : comptees, jamais envoyees.
    std::thread::spawn(move || {
        let mut n = 0u64;
        for _ in commands_rx {
            n += 1;
            if n.is_multiple_of(500) {
                tracing::debug!("[replay] {n} commandes absorbees");
            }
        }
    });
    std::thread::spawn(move || {
        let octets = match quest3d_plateforme::fs::read(&chemin) {
            Ok(o) => o,
            Err(e) => {
                let _ = events_tx.send(WorldEvent::ConnectFailed(format!("replay : {} ({e})", chemin.display())));
                return;
            }
        };
        let Some(entrees) = lire_le_journal(&octets) else {
            let _ = events_tx.send(WorldEvent::ConnectFailed(format!("replay : {} n'est pas un journal Q3P1", chemin.display())));
            return;
        };
        tracing::info!("[replay] {} : {} entrees", chemin.display(), entrees.len());
        if let Ok(mut e) = etat_fil.lock() {
            e.duree_ms = entrees.last().map(|e| e.ms).unwrap_or(0);
            e.marqueurs = marqueurs(&entrees);
        }
        let mut vitesse = vitesse;
        let mut connecte = false;
        let mut index = 0usize;
        // Horloge virtuelle : position dans le journal ; `rattrapage` : avancer sans attendre jusqu'a `cible`.
        let mut position_ms = 0u32;
        let mut rattrapage: Option<u32> = None;
        let mut pause = false;
        while index < entrees.len() {
            // Commandes de l'interface.
            while let Ok(c) = controle_rx.try_recv() {
                match c {
                    CommandeReplay::Pause(p) => pause = p,
                    CommandeReplay::Vitesse(v) => vitesse = v.max(0.0),
                    CommandeReplay::Sauter(cible) => {
                        if cible < position_ms {
                            index = 0;
                            connecte = false;
                            position_ms = 0;
                        }
                        rattrapage = Some(cible);
                    }
                }
                if let Ok(mut e) = etat_fil.lock() {
                    e.pause = pause;
                    e.vitesse = vitesse;
                }
            }
            if pause && rattrapage.is_none() {
                std::thread::sleep(quest3d_plateforme::time::Duration::from_millis(50));
                continue;
            }
            let e = &entrees[index];
            let attente_ms = e.ms.saturating_sub(position_ms);
            match rattrapage {
                Some(cible) if e.ms <= cible => {}
                Some(_) => rattrapage = None,
                None => {}
            }
            if rattrapage.is_none() && vitesse > 0.0 && attente_ms > 0 {
                // Par tranches de 100 ms pour rester sensible aux commandes.
                let total = quest3d_plateforme::time::Duration::from_millis((f64::from(attente_ms) / f64::from(vitesse)) as u64);
                let tranche = quest3d_plateforme::time::Duration::from_millis(100);
                if total > tranche {
                    std::thread::sleep(tranche);
                    position_ms += (tranche.as_millis() as f64 * f64::from(vitesse)) as u32;
                    if let Ok(mut et) = etat_fil.lock() {
                        et.position_ms = position_ms;
                    }
                    continue;
                }
                std::thread::sleep(total);
            }
            position_ms = e.ms;
            index += 1;
            if let Ok(mut et) = etat_fil.lock() {
                et.position_ms = position_ms;
            }
            let e = e.clone();
            match e.genre {
                CONNEXION => {
                    if let Some((entry, player_guid, personnage)) = lire_la_connexion(&e.donnees) {
                        let characters = personnage.into_iter().collect();
                        if events_tx.send(WorldEvent::Connected { entry, player_guid, characters }).is_err() {
                            return;
                        }
                        connecte = true;
                    }
                }
                RECU if connecte => {
                    if matches!(e.opcode, opcodes::SMSG_TIME_SYNC_REQ | opcodes::SMSG_PONG) {
                        continue;
                    }
                    for ev in dispatch_packet(Packet::with_data(e.opcode, e.donnees)) {
                        if events_tx.send(ev).is_err() {
                            return;
                        }
                    }
                }
                ENVOYE if connecte && est_un_mouvement_envoye(e.opcode) => {
                    let mut p = Packet::with_data(e.opcode, e.donnees);
                    if let Some((_, position)) = super::update_object::parse_incoming_movement(&mut p) {
                        let ev = WorldEvent::PositionRejouee { x: position.x, y: position.y, z: position.z, orientation: position.orientation };
                        if events_tx.send(ev).is_err() {
                            return;
                        }
                    }
                }
                _ => {}
            }
        }
        tracing::info!("[replay] fin du journal");
        if let Ok(mut e) = etat_fil.lock() {
            e.termine = true;
        }
        let _ = events_tx.send(WorldEvent::Disconnected("fin du replay".to_string()));
    });
    (WorldHandle { events_rx, commands_tx }, etat, controle_tx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn journal_aller_retour() {
        let mut octets = MAGIQUE.to_vec();
        let entry = WorldEntryPoint { map_id: 0, x: 1.0, y: 2.0, z: 3.0, orientation: 0.5 };
        let mut c = Packet::new(0);
        c.write_u64(0x42);
        c.write_u32(0);
        for v in [1.0f32, 2.0, 3.0, 0.5] {
            c.write_f32(v);
        }
        c.write_u8(0);
        ecrire_entree(&mut octets, CONNEXION, 0, 0, &c.data).unwrap();
        ecrire_entree(&mut octets, RECU, 15, 0x1F4, &[1, 2, 3]).unwrap();
        ecrire_entree(&mut octets, ENVOYE, 30, opcodes::MSG_MOVE_HEARTBEAT, &[]).unwrap();
        let e = lire_le_journal(&octets).unwrap();
        assert_eq!(e.len(), 3);
        assert_eq!(version_du_journal(&e), None, "journal sans entree de version");
        assert_eq!((e[1].genre, e[1].ms, e[1].opcode, e[1].donnees.as_slice()), (RECU, 15, 0x1F4, &[1u8, 2, 3][..]));
        let (lu, guid, perso) = lire_la_connexion(&e[0].donnees).unwrap();
        assert_eq!((lu, guid, perso), (entry, 0x42, None));
        assert!(lire_le_journal(b"XXXX").is_none());
        assert_eq!(marqueurs(&e), Vec::<(u32, String)>::new());
        assert_eq!(nom_de_l_opcode(opcodes::MSG_MOVE_HEARTBEAT), "MSG_MOVE_HEARTBEAT");
        assert_eq!(nom_de_l_opcode(0xFFF), "0xFFF");
    }

    /// TSK-985 : marqueurs et resume d'un journal ecrit sur disque.
    #[test]
    fn marqueurs_et_resume() {
        let mut octets = MAGIQUE.to_vec();
        ecrire_entree(&mut octets, RECU, 100, opcodes::SMSG_ATTACKSTART, &[0; 16]).unwrap();
        ecrire_entree(&mut octets, RECU, 200, opcodes::SMSG_ATTACKSTART, &[0; 16]).unwrap();
        ecrire_entree(&mut octets, RECU, 300, opcodes::SMSG_ATTACKSTOP, &[]).unwrap();
        ecrire_entree(&mut octets, RECU, 400, opcodes::SMSG_ATTACKSTART, &[0; 16]).unwrap();
        ecrire_entree(&mut octets, RECU, 900, opcodes::SMSG_NEW_WORLD, &[0; 20]).unwrap();
        let e = lire_le_journal(&octets).unwrap();
        assert_eq!(marqueurs(&e), vec![(100, "combat".into()), (400, "combat".into()), (900, "nouvelle carte".into())]);
        let dir = quest3d_plateforme::env::temp_dir().join(format!("q3p_{}", std::process::id()));
        quest3d_plateforme::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("test.q3p");
        quest3d_plateforme::fs::write(&f, &octets).unwrap();
        let r = resume(&f).unwrap();
        assert!(r.contains("SMSG_ATTACKSTART") && r.contains("nouvelle carte"), "{r}");
        let _ = quest3d_plateforme::fs::remove_dir_all(&dir);
    }

    #[test]
    fn connexion_avec_personnage() {
        let perso = CharacterSummary { guid: 7, name: "Toto".into(), race: 1, class: 1, gender: 0, skin: 0, face: 0, hair_style: 0, hair_color: 0, facial_hair: 0, level: 80, map_id: 0, x: 0.0, y: 0.0, z: 0.0, equipment: [(0, 0); 23], flags: 0, customization: 0 };
        let mut p = Packet::new(0);
        p.write_u64(7);
        p.write_u32(571);
        for v in [0.0f32; 4] {
            p.write_f32(v);
        }
        p.write_u8(1);
        let t = serde_json::to_string(&perso).unwrap();
        p.write_u32(t.len() as u32);
        p.write_bytes(t.as_bytes());
        let (e, g, c) = lire_la_connexion(&p.data).unwrap();
        assert_eq!((e.map_id, g, c.map(|c| c.name)), (571, 7, Some("Toto".into())));
    }
}

#[cfg(test)]
mod tests_tsk979 {
    use super::*;

    #[test]
    fn ecoute_filtree_et_noms_d_opcodes() {
        let smsg_chat = numero_de_l_opcode("SMSG_MESSAGECHAT").expect("opcode connu");
        assert_eq!(nom_de_l_opcode(smsg_chat), "SMSG_MESSAGECHAT");
        assert_eq!(numero_de_l_opcode("smsg_messagechat"), Some(smsg_chat));
        assert_eq!(numero_de_l_opcode("PAS_UN_OPCODE"), None);
        let reception = ecouter([smsg_chat].into_iter().collect());
        noter(RECU, smsg_chat, &[1, 2, 3]);
        noter(RECU, smsg_chat.wrapping_add(1), &[9]);
        noter(ENVOYE, smsg_chat, &[4]);
        assert_eq!(reception.try_recv().ok(), Some((smsg_chat, vec![1, 2, 3])));
        assert!(reception.try_recv().is_err(), "autre opcode et paquet envoye ignores");
        ne_plus_ecouter();
        noter(RECU, smsg_chat, &[5]);
        assert!(reception.try_recv().is_err());
    }
}
