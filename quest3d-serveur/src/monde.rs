//! TSK-984 : serveur monde (port 8085 chez Blizzard). Trames SMSG/CMSG 3.3.5a avec en-tetes
//! chiffres RC4 (cles inverses de celles du client : on dechiffre avec `ENCRYPT_KEY`, on chiffre
//! avec `DECRYPT_KEY`), poignee de main `SMSG_AUTH_CHALLENGE` -> `CMSG_AUTH_SESSION` ->
//! `SMSG_AUTH_RESPONSE`, personnages, entree en jeu (`SMSG_LOGIN_VERIFY_WORLD` puis le bloc de
//! creation du joueur dans `SMSG_UPDATE_OBJECT`), puis une boucle de service minimale : ping,
//! heure, noms, gabarits de creatures et d'objets, mouvements (memorises), chat local renvoye,
//! deconnexion. Etape 2 : les creatures et objets du peuplement a moins de `DISTANCE_DE_VUE` du
//! joueur apparaissent (blocs CREATE), disparaissent (OUT_OF_RANGE) et se deplacent
//! (`SMSG_MONSTER_MOVE`) grace a un thread de simulation par session qui ecrit sur le meme socket.
//! Une session par connexion, sur son propre thread. Pas de visibilite entre joueurs a cette etape.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use quest3d_net::packet::Packet;
use quest3d_net::world::opcodes;
use quest3d_net::world::systeme::ListeDUtilisateurs;
use quest3d_net::world::socket::{hmac_sha1, Rc4, DECRYPT_KEY, ENCRYPT_KEY};
use rand::Rng;
use sha1::{Digest, Sha1};

use crate::auth::Comptes;
use crate::base::{Base, Gabarit, GabaritDObjet};
use crate::personnages::{faction_de_race, modele_de_race, ressource_de_classe, Personnages};
use crate::peuplement::{self, Champs, Peuplement, Simulation, DISTANCE_DE_VUE};
use crate::bots::Bots;
use crate::combat::Combat;
use crate::familier::Familier;
use crate::joueur::{self as jr, Ivresse, Peche};
use crate::objets::{self, Rachat};

/// `EQUIP_ERR_INVENTORY_FULL`.
const INV_ERR_SAC_PLEIN: u8 = 48;
/// TSK-1000 : `CHAT_MSG_IGNORED` et la taille du masque de vol de 3.3.5 (`TaxiMaskSize`).
const CHAT_MSG_IGNORED: u8 = 0x19;
const TAILLE_DU_MASQUE_DE_VOL: usize = 14;
/// TSK-999 : `Plain Letter`, lettre tiree d'un courrier ; `MAIL_MADE_PERMANENT` et `MAIL_ERR_INTERNAL_ERROR`.
const LETTRE: u32 = 8383;
const COURRIER_RENDU_PERMANENT: u32 = 5;
const COURRIER_ERREUR_INTERNE: u32 = 1;
use crate::quetes;
use crate::social::Social;

use quest3d_net::world::opcodes::{CMSG_QUERY_TIME, SMSG_QUERY_TIME_RESPONSE, SMSG_TUTORIAL_FLAGS};
/// Blocs de creation par `SMSG_UPDATE_OBJECT` (paquets courts, en-tete sur 4 octets).
const BLOCS_PAR_PAQUET: usize = 40;
/// Deplacement du joueur au-dela duquel la vue est recalculee (yards).
const PAS_DE_VISIBILITE: f32 = 8.0;
const CADENCE_DE_SIMULATION: Duration = Duration::from_millis(250);
const AUTH_OK: u8 = 0x0C;
const AUTH_UNKNOWN_ACCOUNT: u8 = 0x15;
const AUTH_FAILED: u8 = 0x0D;
const CHAR_CREATE_SUCCESS: u8 = 0x2F;
const CHAR_DELETE_SUCCESS: u8 = 0x47;
const CHAR_LOGIN_NO_CHARACTER: u8 = 0x44;
/// TSK-990 suite : un personnage du meme compte est deja en jeu.
const CHAR_LOGIN_DUPLICATE_CHARACTER: u8 = 0x42;
const CHAT_MSG_SAY: u32 = 1;
const CHAT_MSG_YELL: u32 = 6;
const CHAT_MSG_EMOTE: u32 = 10;
const CHAT_MSG_WHISPER: u32 = 7;
const CHAT_MSG_WHISPER_INFORM: u32 = 9;
const BUILD_ATTENDU: u32 = 12340;

/// Etat partage entre toutes les sessions.
pub struct EtatDuMonde {
    pub comptes: Arc<Comptes>,
    pub personnages: Arc<Mutex<Personnages>>,
    pub base: Option<Arc<Base>>,
    pub peuplement: Arc<Peuplement>,
    pub bots: u32,
    pub arret: Arc<AtomicBool>,
    /// TSK-990 : le monde partage entre les sessions : creatures (vie, combat, cadavres) et
    /// mobiles (positions), avances une fois par tour par `simuler_le_monde`.
    pub creatures: Arc<Mutex<HashMap<u64, crate::combat::EtatDeCreature>>>,
    pub simulation: Arc<Mutex<Simulation>>,
    /// TSK-989 suite : etat courant des objets bascules (porte ouverte, coffre ouvert), partage
    /// entre les sessions et repris quand l'objet revient dans une vue.
    pub etats_d_objets: Mutex<HashMap<u64, u8>>,
    /// Sessions en jeu, par guid de personnage : pour se voir et se diffuser les paquets visibles.
    sessions: Mutex<HashMap<u64, SessionEnLigne>>,
}

impl EtatDuMonde {
    pub fn nouveau(comptes: Arc<Comptes>, personnages: Arc<Mutex<Personnages>>, base: Option<Arc<Base>>, peuplement: Arc<Peuplement>, bots: u32, arret: Arc<AtomicBool>) -> Self {
        let sol_du_monde = peuplement.sol.clone();
        Self {
            comptes,
            personnages,
            base,
            peuplement,
            bots,
            arret,
            creatures: Arc::new(Mutex::new(HashMap::new())),
            simulation: Arc::new(Mutex::new(Simulation::avec_le_sol(sol_du_monde))),
            etats_d_objets: Mutex::new(HashMap::new()),
            sessions: Mutex::new(HashMap::new()),
        }
    }

    /// Guids des personnages en jeu.
    pub fn joueurs_en_ligne(&self) -> Vec<u64> {
        self.sessions.lock().unwrap_or_else(|e| e.into_inner()).keys().copied().collect()
    }

    /// TSK-607 : coupe brutalement le socket de la session en jeu de `guid` (panne reseau simulee,
    /// sans `SMSG_LOGOUT_COMPLETE`). Rend faux si ce personnage n'est pas en jeu.
    pub fn couper_la_session(&self, guid: u64) -> bool {
        let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let Some(session) = sessions.get(&guid) else { return false };
        let ecrivain = session.ecrivain.lock().unwrap_or_else(|e| e.into_inner());
        ecrivain.stream.shutdown(std::net::Shutdown::Both).is_ok()
    }
}

/// TSK-990 : une session en jeu vue des autres : de quoi lui ecrire et lire ce qu'elle voit.
struct SessionEnLigne {
    ecrivain: Arc<Mutex<Ecrivain>>,
    vue: Arc<Mutex<Vue>>,
}

/// TSK-990 : les paquets d'une session que les autres sessions doivent voir (ce qui touche le
/// monde : creatures, coups, sorts, deplacements, morts) ; le reste (butin, experience, messages
/// systeme, refus) reste prive.
fn visible_par_les_autres(opcode: u16) -> bool {
    matches!(
        opcode,
        opcodes::SMSG_UPDATE_OBJECT
            | opcodes::SMSG_MONSTER_MOVE
            | opcodes::SMSG_GAMEOBJECT_CUSTOM_ANIM
            | opcodes::SMSG_DISMOUNT
            | opcodes::SMSG_ATTACKSTART
            | opcodes::SMSG_ATTACKSTOP
            | opcodes::SMSG_ATTACKERSTATEUPDATE
            | opcodes::SMSG_SPELL_START
            | opcodes::SMSG_SPELL_GO
            | opcodes::SMSG_SPELLNONMELEEDAMAGELOG
            | opcodes::SMSG_AI_REACTION
            | opcodes::SMSG_PARTYKILLLOG
            | opcodes::SMSG_SPELL_FAILURE
            | opcodes::SMSG_SPELL_DELAYED
            | opcodes::SMSG_EMOTE
            | opcodes::SMSG_PLAY_SPELL_VISUAL
            | opcodes::SMSG_DESTROY_OBJECT
            | opcodes::SMSG_MESSAGECHAT
            | opcodes::SMSG_MOUNTSPECIAL_ANIM
    )
}

/// Envoie aux autres sessions les paquets visibles ; une session injoignable est ignoree.
fn diffuser(etat: &EtatDuMonde, de: Option<u64>, envois: &[(u16, Vec<u8>)]) {
    if envois.iter().all(|(op, _)| !visible_par_les_autres(*op)) {
        return;
    }
    let sessions = etat.sessions.lock().unwrap_or_else(|e| e.into_inner());
    for (guid, session) in sessions.iter() {
        if Some(*guid) == de {
            continue;
        }
        let mut e = session.ecrivain.lock().unwrap_or_else(|e| e.into_inner());
        for (op, corps) in envois.iter().filter(|(op, _)| visible_par_les_autres(*op)) {
            let _ = e.envoyer(*op, corps);
        }
    }
}

/// Envoie un paquet tel quel aux autres sessions (mouvements du joueur, relayes avec leur guid).
/// TSK-1000 : comme `diffuser_brut`, aux sessions qui surveillent `canal` (constant) ou en sont membres.
fn diffuser_le_roster(etat: &EtatDuMonde, de: Option<u64>, canal: &str, constant: bool, opcode: u16, corps: &[u8]) {
    let sessions = etat.sessions.lock().unwrap_or_else(|e| e.into_inner());
    for (guid, session) in sessions.iter() {
        if Some(*guid) == de {
            continue;
        }
        let concerne = {
            let vue = session.vue.lock().unwrap_or_else(|e| e.into_inner());
            if constant {
                vue.social.canal_surveille.as_deref().is_some_and(|c| c.eq_ignore_ascii_case(canal))
            } else {
                vue.social.canaux.keys().any(|c| c.eq_ignore_ascii_case(canal))
            }
        };
        if concerne {
            let _ = session.ecrivain.lock().unwrap_or_else(|e| e.into_inner()).envoyer(opcode, corps);
        }
    }
}

/// TSK-1000 : envoie un paquet a la session d'un autre joueur en ligne.
fn envoyer_a(etat: &EtatDuMonde, guid: u64, opcode: u16, corps: &[u8]) -> bool {
    let sessions = etat.sessions.lock().unwrap_or_else(|e| e.into_inner());
    match sessions.get(&guid) {
        Some(s) => {
            let _ = s.ecrivain.lock().unwrap_or_else(|e| e.into_inner()).envoyer(opcode, corps);
            true
        }
        None => false,
    }
}

fn diffuser_brut(etat: &EtatDuMonde, de: Option<u64>, opcode: u16, corps: &[u8]) {
    let sessions = etat.sessions.lock().unwrap_or_else(|e| e.into_inner());
    for (guid, session) in sessions.iter() {
        if Some(*guid) == de {
            continue;
        }
        let _ = session.ecrivain.lock().unwrap_or_else(|e| e.into_inner()).envoyer(opcode, corps);
    }
}

/// TSK-993 suite 3 : le nom du canal d'un `CMSG_JOIN_CHANNEL` (id, u8, u8, nom) ou `CMSG_LEAVE_CHANNEL` (id, nom).
fn canal_du_paquet(opcode: u16, p: &mut Packet) -> Option<(u32, String)> {
    let id = p.read_u32();
    if opcode == opcodes::CMSG_JOIN_CHANNEL {
        let _ = p.read_u8();
        let _ = p.read_u8();
    }
    let nom = p.read_string();
    (!p.tronque && !nom.is_empty()).then_some((id, nom))
}

/// TSK-1000 : un canal de `ChatChannels.dbc` (General, Trade...) est « constant » : son roster ne va
/// qu'aux sessions qui le surveillent (`Channel::JoinNotify` d'AzerothCore) ; un canal libre
/// l'envoie a tous ses membres.
fn canal_constant(id: u32) -> bool {
    id != 0 && id < 100
}

/// TSK-993 suite 3 : chuchotement a un autre joueur en jeu : `SMSG_CHAT_WRONG_FACTION` s'il est de
/// l'autre camp, sinon le message lui parvient et l'emetteur en recoit l'echo. `None` : inconnu.
fn chuchoter_a_un_joueur(etat: &EtatDuMonde, de: &crate::personnages::Personnage, cible: &str, langue: u32, texte: &str) -> Option<Vec<(u16, Vec<u8>)>> {
    let en_ligne = etat.joueurs_en_ligne();
    let destinataire = {
        let personnages = etat.personnages.lock().unwrap_or_else(|e| e.into_inner());
        en_ligne.iter().filter_map(|g| personnages.par_guid(*g)).find(|p| p.nom.eq_ignore_ascii_case(cible.trim()) && p.guid != de.guid).map(|p| (p.guid, p.race))
    };
    let (guid, race) = destinataire?;
    if faction_de_race(race) != faction_de_race(de.race) {
        return Some(vec![(opcodes::SMSG_CHAT_WRONG_FACTION, Vec::new())]);
    }
    let mut p = Packet::new(0);
    p.write_u8(CHAT_MSG_WHISPER as u8);
    p.write_u32(langue);
    p.write_u64(de.guid);
    p.write_u32(0);
    p.write_u64(de.guid);
    p.write_u32(texte.len() as u32 + 1);
    p.write_string(texte);
    p.write_u8(0);
    {
        let sessions = etat.sessions.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(s) = sessions.get(&guid) {
            let _ = s.ecrivain.lock().unwrap_or_else(|e| e.into_inner()).envoyer(opcodes::SMSG_MESSAGECHAT, &p.data);
        }
    }
    let mut echo = Packet::new(0);
    echo.write_u8(CHAT_MSG_WHISPER_INFORM as u8);
    echo.write_u32(langue);
    echo.write_u64(guid);
    echo.write_u32(0);
    echo.write_u64(guid);
    echo.write_u32(texte.len() as u32 + 1);
    echo.write_string(texte);
    echo.write_u8(0);
    Some(vec![(opcodes::SMSG_MESSAGECHAT, echo.data)])
}

/// TSK-994 suite 3 : `SMSG_BUY_FAILED` (marchand, objet, raison).
fn paquet_d_achat_refuse(marchand: u64, entree: u32, raison: u8) -> (u16, Vec<u8>) {
    let mut p = Packet::new(0);
    p.write_u64(marchand);
    p.write_u32(entree);
    p.write_u8(raison);
    (opcodes::SMSG_BUY_FAILED, p.data)
}

/// `SMSG_DESTROY_OBJECT` d'un joueur qui quitte le monde.
fn paquet_de_destruction(guid: u64) -> (u16, Vec<u8>) {
    let mut p = Packet::new(0);
    p.write_u64(guid);
    p.write_u8(0);
    (opcodes::SMSG_DESTROY_OBJECT, p.data)
}

/// TSK-990 : retire la session du monde et l'annonce aux autres.
fn quitter_le_monde(etat: &EtatDuMonde, guid: u64) {
    // TSK-990 suite 2 : les creatures qui le visaient le lachent.
    Combat::oublier_le_joueur(&mut etat.creatures.lock().unwrap_or_else(|e| e.into_inner()), guid);
    let retire = etat.sessions.lock().unwrap_or_else(|e| e.into_inner()).remove(&guid);
    if let Some(session) = retire {
        // TSK-992 : son familier disparait avec lui.
        let familier = session.vue.lock().unwrap_or_else(|e| e.into_inner()).familier.take();
        if let Some(f) = familier {
            let (op, corps) = f.destruction();
            diffuser_brut(etat, Some(guid), op, &corps);
        }
        let (op, corps) = paquet_de_destruction(guid);
        diffuser_brut(etat, Some(guid), op, &corps);
    }
}

pub fn servir(listener: TcpListener, etat: Arc<EtatDuMonde>) {
    for connexion in listener.incoming() {
        if etat.arret.load(Ordering::SeqCst) {
            return;
        }
        if let Ok(stream) = connexion {
            let etat = etat.clone();
            std::thread::spawn(move || {
                let Ok(clone) = stream.try_clone() else { return };
                let ecrivain = Arc::new(Mutex::new(Ecrivain { stream: clone, chiffre: None }));
                let vue = Arc::new(Mutex::new(Vue::default()));
                let mut session = Session { stream, derniere_activite: Instant::now(), ecrivain, dechiffre: None, joueur: None, nom_du_compte: String::new(), vue, etat_partage: etat.clone() };
                let _ = session.servir(&etat);
                session.sauver(&etat);
                if let Some(guid) = session.joueur {
                    quitter_le_monde(&etat, guid);
                }
                session.vue.lock().unwrap_or_else(|e| e.into_inner()).terminee = true;
            });
        }
    }
}

/// Moitie ecriture du socket, partagee entre le lecteur et le thread de simulation.
struct Ecrivain {
    stream: TcpStream,
    chiffre: Option<Rc4>,
}

impl Ecrivain {
    fn envoyer(&mut self, opcode: u16, corps: &[u8]) -> std::io::Result<()> {
        let taille = corps.len() + 2;
        let mut en_tete = Vec::with_capacity(5);
        if taille > 0x7FFF {
            en_tete.push(0x80 | ((taille >> 16) & 0xFF) as u8);
        }
        en_tete.push(((taille >> 8) & 0xFF) as u8);
        en_tete.push((taille & 0xFF) as u8);
        en_tete.push((opcode & 0xFF) as u8);
        en_tete.push((opcode >> 8) as u8);
        if let Some(rc4) = self.chiffre.as_mut() {
            rc4.process(&mut en_tete);
        }
        self.stream.write_all(&en_tete)?;
        self.stream.write_all(corps)
    }
}

/// Ce que la session voit : position du joueur, entites apparues, simulation des mobiles.
struct Vue {
    joueur: Option<(u32, f32, f32, f32)>,
    niveau: u8,
    derniere_position: Option<(f32, f32)>,
    creatures_vues: HashSet<u64>,
    objets_vus: HashSet<u64>,
    combat: Combat,
    bots: Bots,
    social: Social,
    /// TSK-992 : le compagnon du chasseur, tant qu'il n'est pas renvoye.
    familier: Option<Familier>,
    /// TSK-995 suite 3 : monture (modele), ligne a l'eau, ivresse.
    monture: Option<u32>,
    peche: Option<Peche>,
    ivresse: Ivresse,
    /// TSK-994 suite 3 : objets vendus (anneau de rachat) et achats remboursables (guid, prix, quand).
    rachats: Vec<Rachat>,
    achats: Vec<(u64, u32, Instant)>,
    /// Le joueur etait-il mort au tour precedent (usure a la mort).
    etait_mort: bool,
    terminee: bool,
    /// TSK-1044 C02 : partie de survie en cours (`.survie`).
    survie: Option<Box<crate::survie::session::PartieEnCours>>,
    /// TSK-1190 : zone de survie choisie (`.survie zone <n>`) pour la prochaine partie.
    survie_zone: Option<u32>,
    /// TSK-1427 : changement de carte en cours (`SMSG_NEW_WORLD` envoye) : les paquets a envoyer a
    /// l'accuse `MSG_MOVE_WORLDPORT_ACK` du client. Pendant l'attente, ni vue ni partie de survie n'avancent.
    transfert: Option<Vec<quetes::Envoi>>,
}

impl Default for Vue {
    fn default() -> Self {
        Self {
            joueur: None,
            niveau: 1,
            derniere_position: None,
            creatures_vues: HashSet::new(),
            objets_vus: HashSet::new(),
            combat: Combat::nouveau(crate::personnages::vie_du_joueur(1)),
            bots: Bots::default(),
            social: Social::new(),
            familier: None,
            monture: None,
            peche: None,
            ivresse: Ivresse::default(),
            rachats: Vec::new(),
            achats: Vec::new(),
            etait_mort: false,
            terminee: false,
            survie: None,
            survie_zone: None,
            transfert: None,
        }
    }
}

/// TSK-993 suite 3 : une session sans paquet depuis ce delai est renvoyee (`SMSG_KICK_REASON`).
const DELAI_D_INACTIVITE: Duration = Duration::from_secs(30 * 60);
const SONDE_D_INACTIVITE: Duration = Duration::from_secs(60);
const RAISON_INACTIF: u8 = 0;

struct Session {
    stream: TcpStream,
    /// Dernier paquet recu, pour le renvoi d'inactivite.
    derniere_activite: Instant,
    ecrivain: Arc<Mutex<Ecrivain>>,
    dechiffre: Option<Rc4>,
    /// Guid du personnage en jeu, s'il y en a un.
    joueur: Option<u64>,
    nom_du_compte: String,
    vue: Arc<Mutex<Vue>>,
    etat_partage: Arc<EtatDuMonde>,
}

fn horodatage() -> u32 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as u32).unwrap_or(0)
}

/// Heure condensee de `SMSG_LOGIN_SETTIMESPEED` (annee, mois, jour, jour de semaine, heure, minute).
fn heure_condensee() -> u32 {
    let secondes = horodatage() as u64;
    let jours = secondes / 86_400;
    let heure = ((secondes % 86_400) / 3600) as u32;
    let minute = ((secondes % 3600) / 60) as u32;
    let jour_de_semaine = ((jours + 4) % 7) as u32;
    // Date civile depuis le nombre de jours (algorithme d'Howard Hinnant).
    let z = jours as i64 + 719_468;
    let ere = z.div_euclid(146_097);
    let jour_de_l_ere = z - ere * 146_097;
    let annee_de_l_ere = (jour_de_l_ere - jour_de_l_ere / 1460 + jour_de_l_ere / 36_524 - jour_de_l_ere / 146_096) / 365;
    let jour_de_l_annee = jour_de_l_ere - (365 * annee_de_l_ere + annee_de_l_ere / 4 - annee_de_l_ere / 100);
    let mp = (5 * jour_de_l_annee + 2) / 153;
    let jour = (jour_de_l_annee - (153 * mp + 2) / 5 + 1) as u32;
    let mois = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let annee = (annee_de_l_ere + ere * 400 + if mois <= 2 { 1 } else { 0 }) as u32;
    minute | (heure << 6) | (jour_de_semaine << 11) | ((jour - 1) << 14) | ((mois - 1) << 20) | ((annee.saturating_sub(2000)) << 24)
}

fn est_un_mouvement(opcode: u16) -> bool {
    (opcodes::MSG_MOVE_START_FORWARD..=0xCB).contains(&opcode)
        || matches!(opcode, opcodes::MSG_MOVE_SET_FACING | opcodes::MSG_MOVE_SET_PITCH | opcodes::MSG_MOVE_HEARTBEAT | opcodes::CMSG_MOVE_FALL_RESET | opcodes::CMSG_MOVE_CHNG_TRANSPORT)
}

impl Session {
    fn envoyer(&mut self, opcode: u16, corps: &[u8]) -> std::io::Result<()> {
        self.ecrivain.lock().unwrap_or_else(|e| e.into_inner()).envoyer(opcode, corps)
    }

    fn recevoir(&mut self) -> std::io::Result<Packet> {
        let mut en_tete = [0u8; 6];
        self.stream.read_exact(&mut en_tete)?;
        if let Some(rc4) = self.dechiffre.as_mut() {
            rc4.process(&mut en_tete);
        }
        let taille = u16::from_be_bytes([en_tete[0], en_tete[1]]) as usize;
        let opcode = u32::from_le_bytes([en_tete[2], en_tete[3], en_tete[4], en_tete[5]]);
        if !(4..=0x1_0000).contains(&taille) || opcode > 0xFFFF {
            return Err(std::io::Error::other("en-tete CMSG invalide (chiffrement desynchronise ?)"));
        }
        let mut corps = vec![0u8; taille - 4];
        self.stream.read_exact(&mut corps)?;
        Ok(Packet::with_data(opcode as u16, corps))
    }

    fn servir(&mut self, etat: &EtatDuMonde) -> std::io::Result<()> {
        self.stream.set_nodelay(true)?;
        let mut graine = [0u8; 32];
        rand::rng().fill_bytes(&mut graine);
        let graine_serveur = u32::from_le_bytes([graine[0], graine[1], graine[2], graine[3]]) ^ horodatage();
        let mut defi = Packet::new(0);
        defi.write_u32(1);
        defi.write_u32(graine_serveur);
        defi.write_bytes(&graine);
        self.envoyer(opcodes::SMSG_AUTH_CHALLENGE, &defi.data)?;

        let mut session = self.recevoir()?;
        if session.opcode != opcodes::CMSG_AUTH_SESSION {
            return Ok(());
        }
        let build = session.read_u32();
        let _serveur_de_connexion = session.read_u32();
        let compte = session.read_string();
        let _type_de_serveur = session.read_u32();
        let graine_client = session.read_u32();
        let _region = session.read_u32();
        let _groupe = session.read_u32();
        let _royaume = session.read_u32();
        let _dos = session.read_u64();
        let empreinte = session.read_bytes(20);

        let Some(cle) = etat.comptes.cle_de_session(&compte) else {
            self.envoyer(opcodes::SMSG_AUTH_RESPONSE, &[AUTH_UNKNOWN_ACCOUNT])?;
            return Ok(());
        };
        let mut attendu = Vec::new();
        attendu.extend_from_slice(compte.to_uppercase().as_bytes());
        attendu.extend_from_slice(&[0, 0, 0, 0]);
        attendu.extend_from_slice(&graine_client.to_le_bytes());
        attendu.extend_from_slice(&graine_serveur.to_le_bytes());
        attendu.extend_from_slice(&cle);
        let attendu: [u8; 20] = Sha1::digest(&attendu).into();
        // Le client chiffre des l'envoi de CMSG_AUTH_SESSION : tout ce qui suit est chiffre.
        self.dechiffre = Some(Rc4::new(&hmac_sha1(&ENCRYPT_KEY, &cle)));
        self.ecrivain.lock().unwrap_or_else(|e| e.into_inner()).chiffre = Some(Rc4::new(&hmac_sha1(&DECRYPT_KEY, &cle)));
        if empreinte != attendu || build != BUILD_ATTENDU {
            self.envoyer(opcodes::SMSG_AUTH_RESPONSE, &[AUTH_FAILED])?;
            return Ok(());
        }
        self.nom_du_compte = compte.to_uppercase();
        let mut reponse = Packet::new(0);
        reponse.write_u8(AUTH_OK);
        reponse.write_u32(0); // facturation : temps restant
        reponse.write_u8(0); // facturation : drapeaux
        reponse.write_u32(0); // facturation : repos
        reponse.write_u8(2); // extension : WotLK
        self.envoyer(opcodes::SMSG_AUTH_RESPONSE, &reponse.data)?;
        // TSK-993 suite 3 : la lecture se reveille toutes les minutes pour mesurer l'inactivite.
        let _ = self.stream.set_read_timeout(Some(SONDE_D_INACTIVITE));
        self.derniere_activite = Instant::now();

        loop {
            let mut paquet = match self.recevoir() {
                Ok(p) => {
                    self.derniere_activite = Instant::now();
                    p
                }
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                    if self.derniere_activite.elapsed() >= DELAI_D_INACTIVITE {
                        let r = quest3d_net::world::systeme::build_kick_reason(RAISON_INACTIF, "");
                        let _ = self.envoyer(r.opcode, &r.data);
                        return Ok(());
                    }
                    continue;
                }
                Err(_) => return Ok(()),
            };
            match paquet.opcode {
                opcodes::CMSG_CHAR_ENUM => {
                    let corps = etat.personnages.lock().unwrap_or_else(|e| e.into_inner()).char_enum_du_compte(&self.nom_du_compte);
                    self.envoyer(opcodes::SMSG_CHAR_ENUM, &corps)?;
                }
                opcodes::CMSG_CHAR_CREATE => {
                    let nom = paquet.read_string();
                    let race = paquet.read_u8();
                    let classe = paquet.read_u8();
                    let genre = paquet.read_u8();
                    let mut apparence = [0u8; 5];
                    for a in apparence.iter_mut() {
                        *a = paquet.read_u8();
                    }
                    let resultat = etat.personnages.lock().unwrap_or_else(|e| e.into_inner()).creer_pour(&self.nom_du_compte, &nom, race, classe, genre, apparence);
                    let code = match resultat {
                        Ok(_) => CHAR_CREATE_SUCCESS,
                        Err(code) => code,
                    };
                    self.envoyer(opcodes::SMSG_CHAR_CREATE, &[code])?;
                }
                // TSK-998 : services de personnage a la selection ; demandes par les commandes
                // `.rename`, `.customize`, `.changefaction`, `.changerace` dites en jeu.
                opcodes::CMSG_CHAR_RENAME => {
                    let guid = paquet.read_u64();
                    let nom = paquet.read_string();
                    let resultat = etat.personnages.lock().unwrap_or_else(|e| e.into_inner()).renommer(&self.nom_du_compte, guid, &nom);
                    let r = match &resultat {
                        Ok(nom) => quest3d_net::world::personnage::build_char_rename_response(0, Some((guid, nom))),
                        Err(code) => quest3d_net::world::personnage::build_char_rename_response(*code, None),
                    };
                    if resultat.is_ok() {
                        let _ = etat.personnages.lock().unwrap_or_else(|e| e.into_inner()).sauver();
                    }
                    self.envoyer(r.opcode, &r.data)?;
                }
                opcodes::CMSG_CHAR_CUSTOMIZE => {
                    let Some((guid, nom, a)) = quest3d_net::world::personnage::lire_char_customize(&mut paquet) else { continue };
                    let resultat = etat.personnages.lock().unwrap_or_else(|e| e.into_inner()).personnaliser(&self.nom_du_compte, guid, &nom, [a.sexe, a.peau, a.visage, a.coiffure, a.couleur, a.pilosite]);
                    let r = match &resultat {
                        Ok(nom) => quest3d_net::world::personnage::build_char_customize_response(0, Some((guid, nom, &a))),
                        Err(code) => quest3d_net::world::personnage::build_char_customize_response(*code, None),
                    };
                    if resultat.is_ok() {
                        let _ = etat.personnages.lock().unwrap_or_else(|e| e.into_inner()).sauver();
                    }
                    self.envoyer(r.opcode, &r.data)?;
                }
                opcodes::CMSG_CHAR_FACTION_CHANGE | opcodes::CMSG_CHAR_RACE_CHANGE => {
                    let faction = paquet.opcode == opcodes::CMSG_CHAR_FACTION_CHANGE;
                    let Some((guid, nom, a, race)) = quest3d_net::world::personnage::lire_char_faction_or_race_change(&mut paquet) else { continue };
                    let resultat = etat.personnages.lock().unwrap_or_else(|e| e.into_inner()).changer_de_race(&self.nom_du_compte, guid, faction, &nom, [a.sexe, a.peau, a.visage, a.coiffure, a.couleur, a.pilosite], race);
                    let r = match &resultat {
                        Ok(nom) => quest3d_net::world::personnage::build_char_faction_change_response(0, Some((guid, nom, &a, race))),
                        Err(code) => quest3d_net::world::personnage::build_char_faction_change_response(*code, None),
                    };
                    if resultat.is_ok() {
                        let _ = etat.personnages.lock().unwrap_or_else(|e| e.into_inner()).sauver();
                    }
                    self.envoyer(r.opcode, &r.data)?;
                }
                opcodes::CMSG_SET_PLAYER_DECLINED_NAMES => {
                    let Some((guid, noms)) = quest3d_net::world::personnage::lire_set_player_declined_names(&mut paquet) else { continue };
                    let accepte = self.joueur == Some(guid) && noms.iter().all(|n| n.chars().count() <= 12 && n.chars().all(|c| c.is_alphabetic() || c == '\''));
                    if accepte {
                        let mut personnages = etat.personnages.lock().unwrap_or_else(|e| e.into_inner());
                        if let Some(p) = personnages.par_guid_mut(guid) {
                            p.noms_declines = noms;
                            let _ = personnages.sauver();
                        }
                    }
                    let r = quest3d_net::world::personnage::build_set_player_declined_names_result(if accepte { 0 } else { 1 }, guid);
                    self.envoyer(r.opcode, &r.data)?;
                }
                opcodes::CMSG_CHAR_DELETE => {
                    let guid = paquet.read_u64();
                    let supprime = etat.personnages.lock().unwrap_or_else(|e| e.into_inner()).supprimer(guid);
                    self.envoyer(opcodes::SMSG_CHAR_DELETE, &[if supprime { CHAR_DELETE_SUCCESS } else { 0x48 }])?;
                }
                opcodes::CMSG_PLAYER_LOGIN => {
                    let guid = paquet.read_u64();
                    // TSK-990 : un personnage d'un autre compte, ou deja en jeu, est refuse ; un autre
                    // personnage du meme compte deja en jeu aussi (TSK-990 suite).
                    let en_ligne = etat.joueurs_en_ligne();
                    let (du_compte, compte_en_jeu) = {
                        let personnages = etat.personnages.lock().unwrap_or_else(|e| e.into_inner());
                        let mut du_compte = false;
                        let mut compte_en_jeu = false;
                        for p in personnages.du_compte(&self.nom_du_compte) {
                            du_compte |= p.guid == guid;
                            compte_en_jeu |= en_ligne.contains(&p.guid);
                        }
                        (du_compte, compte_en_jeu)
                    };
                    if !du_compte {
                        self.envoyer(opcodes::SMSG_CHARACTER_LOGIN_FAILED, &[CHAR_LOGIN_NO_CHARACTER])?;
                        continue;
                    }
                    if compte_en_jeu {
                        self.envoyer(opcodes::SMSG_CHARACTER_LOGIN_FAILED, &[CHAR_LOGIN_DUPLICATE_CHARACTER])?;
                        continue;
                    }
                    self.entrer_en_jeu(etat, guid)?;
                }
                opcodes::CMSG_PING => {
                    let compteur = paquet.read_u32();
                    self.envoyer(opcodes::SMSG_PONG, &compteur.to_le_bytes())?;
                }
                CMSG_QUERY_TIME => {
                    let mut p = Packet::new(0);
                    p.write_u32(horodatage());
                    p.write_u32(86_400 - horodatage() % 86_400);
                    self.envoyer(SMSG_QUERY_TIME_RESPONSE, &p.data)?;
                }
                // TSK-993 : pas de separation de royaume.
                opcodes::CMSG_REALM_SPLIT => {
                    let _decision = paquet.read_u32();
                    let r = quest3d_net::world::systeme::build_realm_split_response(0, "01/01/01");
                    self.envoyer(r.opcode, &r.data)?;
                }
                opcodes::CMSG_READY_FOR_ACCOUNT_DATA_TIMES => {
                    self.envoyer_les_horodatages_du_compte()?;
                }
                opcodes::CMSG_NAME_QUERY => {
                    let guid = paquet.read_u64();
                    let bot = self.vue.lock().unwrap_or_else(|e| e.into_inner()).bots.par_guid(guid).map(|b| b.perso.clone());
                    let personnage = bot.or_else(|| etat.personnages.lock().unwrap_or_else(|e| e.into_inner()).par_guid(guid).cloned());
                    let mut p = Packet::new(0);
                    p.write_packed_guid(guid);
                    match personnage {
                        Some(perso) => {
                            p.write_u8(0);
                            p.write_string(&perso.nom);
                            p.write_u8(0); // royaume
                            p.write_u8(perso.race);
                            p.write_u8(perso.genre);
                            p.write_u8(perso.classe);
                            p.write_u8(0); // pas de declinaisons
                        }
                        None => p.write_u8(1),
                    }
                    self.envoyer(opcodes::SMSG_NAME_QUERY_RESPONSE, &p.data)?;
                }
                opcodes::CMSG_CREATURE_QUERY => {
                    let entree = paquet.read_u32();
                    let gabarit = etat.base.as_ref().and_then(|b| b.gabarit(entree));
                    let corps = reponse_de_gabarit(entree, gabarit.as_ref());
                    self.envoyer(opcodes::SMSG_CREATURE_QUERY_RESPONSE, &corps)?;
                }
                opcodes::CMSG_GAMEOBJECT_QUERY => {
                    let entree = paquet.read_u32();
                    let gabarit = etat.base.as_ref().and_then(|b| b.gabarit_d_objet(entree));
                    let corps = reponse_de_gabarit_d_objet(entree, gabarit.as_ref());
                    self.envoyer(opcodes::SMSG_GAMEOBJECT_QUERY_RESPONSE, &corps)?;
                }
                // TSK-994 : vente a un marchand, nom d'objet, usage d'un objet (recharge, potion consommee).
                opcodes::CMSG_SELL_ITEM => {
                    let marchand = paquet.read_u64();
                    let guid = paquet.read_u64();
                    let nombre = paquet.read_u32();
                    let gabarits = etat.peuplement.butins.gabarits.clone();
                    // TSK-994 suite 3 : l'objet vendu entre dans l'anneau de rachat.
                    let avant = self.personnage(etat).and_then(|p| objets::case_du_guid(&p, guid).map(|c| (p.sac[c].entree, p.sac[c].nombre)));
                    let mut vendu = None;
                    self.modifier_le_personnage(etat, |perso| {
                        let (code, envois) = objets::vendre(perso, marchand, guid, nombre, &gabarits);
                        if code == quest3d_net::world::inventaire::VENTE_OK {
                            if let Some((entree, en_sac)) = avant {
                                let vendus = if nombre == 0 { en_sac } else { nombre.min(en_sac) };
                                let prix = gabarits.get(&entree).map_or(0, |g| g.prix_de_vente.saturating_mul(vendus));
                                vendu = Some((entree, vendus, prix));
                            }
                        }
                        envois
                    })?;
                    if let Some((entree, nombre, prix)) = vendu {
                        let durabilite = gabarits.get(&entree).map_or(0, |g| g.durabilite);
                        let (creneau, sorti, rachats) = {
                            let mut vue = self.vue.lock().unwrap_or_else(|e| e.into_inner());
                            let (creneau, sorti) = objets::ajouter_au_rachat(&mut vue.rachats, Rachat { entree, nombre, prix, quand: Instant::now() });
                            (creneau, sorti, vue.rachats.clone())
                        };
                        if let Some(perso) = self.personnage(etat) {
                            let mut envois = Vec::new();
                            if sorti.is_some() {
                                // L'anneau a tourne : les objets des creneaux sont recrees a leur nouvelle place.
                                for (i, r) in rachats.iter().enumerate() {
                                    let d = gabarits.get(&r.entree).map_or(0, |g| g.durabilite);
                                    envois.push(objets::paquet_d_objet_de_rachat(&perso, i, r, d));
                                }
                            } else {
                                envois.push(objets::paquet_d_objet_de_rachat(&perso, creneau, &rachats[creneau], durabilite));
                            }
                            let mut c = Champs::nouveau();
                            objets::poser_les_rachats(&mut c, &perso, &rachats, horodatage());
                            envois.push((opcodes::SMSG_UPDATE_OBJECT, peuplement::paquet_de_valeurs(perso.guid, &c)));
                            self.envoyer_tout(envois)?;
                        }
                    }
                }
                // TSK-994 suite 3 : catalogue, achat, rachat, remboursement.
                opcodes::CMSG_LIST_INVENTORY => {
                    let marchand = paquet.read_u64();
                    let catalogue = objets::catalogue(&etat.peuplement.butins.gabarits);
                    let (op, corps) = objets::paquet_de_catalogue(marchand, &catalogue);
                    self.envoyer(op, &corps)?;
                }
                opcodes::CMSG_BUY_ITEM | opcodes::CMSG_BUY_ITEM_IN_SLOT => {
                    let marchand = paquet.read_u64();
                    let entree = paquet.read_u32();
                    let creneau = paquet.read_u32();
                    let nombre = if paquet.opcode == opcodes::CMSG_BUY_ITEM {
                        paquet.read_u32()
                    } else {
                        let _sac = paquet.read_u64();
                        let _case = paquet.read_u8();
                        paquet.read_u32()
                    };
                    let nombre = nombre.max(1);
                    let gabarit = objets::catalogue(&etat.peuplement.butins.gabarits).into_iter().find(|g| g.entree == entree);
                    let Some(g) = gabarit else {
                        self.envoyer_tout(vec![paquet_d_achat_refuse(marchand, entree, objets::ACHAT_INTROUVABLE)])?;
                        continue;
                    };
                    let prix = g.prix_d_achat.saturating_mul(nombre);
                    let assez = self.personnage(etat).is_some_and(|p| p.argent >= prix);
                    if !assez {
                        self.envoyer_tout(vec![paquet_d_achat_refuse(marchand, entree, objets::ACHAT_PAS_ASSEZ_D_ARGENT)])?;
                        continue;
                    }
                    self.modifier_le_personnage(etat, |perso| {
                        perso.argent -= prix;
                        let mut c = Champs::nouveau();
                        c.poser(PLAYER_FIELD_COINAGE, perso.argent);
                        let mut p = Packet::new(0);
                        p.write_u64(marchand);
                        p.write_u32(creneau);
                        p.write_u32(0xFFFF_FFFF);
                        p.write_u32(nombre);
                        vec![(opcodes::SMSG_UPDATE_OBJECT, peuplement::paquet_de_valeurs(perso.guid, &c)), (opcodes::SMSG_BUY_ITEM, p.data)]
                    })?;
                    if let Some(case) = self.donner_l_objet(etat, entree, nombre, g.empilable.max(1), g.durabilite)? {
                        if let Some(perso) = self.personnage(etat) {
                            let guid = objets::guid_d_objet_du_sac(&perso, case);
                            let mut vue = self.vue.lock().unwrap_or_else(|e| e.into_inner());
                            vue.achats.retain(|(g, ..)| *g != guid);
                            vue.achats.push((guid, prix, Instant::now()));
                        }
                    }
                }
                opcodes::CMSG_BUYBACK_ITEM => {
                    let marchand = paquet.read_u64();
                    let creneau = paquet.read_u32().wrapping_sub(objets::PREMIER_CRENEAU_DE_RACHAT) as usize;
                    let rachat = self.vue.lock().unwrap_or_else(|e| e.into_inner()).rachats.get(creneau).cloned();
                    let Some(r) = rachat else {
                        self.envoyer_tout(vec![paquet_d_achat_refuse(marchand, 0, objets::ACHAT_INTROUVABLE)])?;
                        continue;
                    };
                    if !self.personnage(etat).is_some_and(|p| p.argent >= r.prix) {
                        self.envoyer_tout(vec![paquet_d_achat_refuse(marchand, r.entree, objets::ACHAT_PAS_ASSEZ_D_ARGENT)])?;
                        continue;
                    }
                    let rachats = {
                        let mut vue = self.vue.lock().unwrap_or_else(|e| e.into_inner());
                        vue.rachats.remove(creneau);
                        vue.rachats.clone()
                    };
                    let gabarits = &etat.peuplement.butins.gabarits;
                    self.modifier_le_personnage(etat, |perso| {
                        perso.argent -= r.prix;
                        let mut envois = Vec::new();
                        // Les objets de l'anneau sont detruits puis recrees dans leur nouvel ordre.
                        for i in 0..objets::CRENEAUX_DE_RACHAT {
                            let mut p = Packet::new(0);
                            p.write_u64(objets::guid_de_rachat(perso, i));
                            p.write_u8(0);
                            envois.push((opcodes::SMSG_DESTROY_OBJECT, p.data));
                        }
                        for (i, r) in rachats.iter().enumerate() {
                            envois.push(objets::paquet_d_objet_de_rachat(perso, i, r, gabarits.get(&r.entree).map_or(0, |g| g.durabilite)));
                        }
                        let mut c = Champs::nouveau();
                        c.poser(PLAYER_FIELD_COINAGE, perso.argent);
                        objets::poser_les_rachats(&mut c, perso, &rachats, horodatage());
                        envois.push((opcodes::SMSG_UPDATE_OBJECT, peuplement::paquet_de_valeurs(perso.guid, &c)));
                        envois
                    })?;
                    let (empilable, durabilite) = gabarits.get(&r.entree).map_or((1, 0), |g| (g.empilable.max(1), g.durabilite));
                    self.donner_l_objet(etat, r.entree, r.nombre, empilable, durabilite)?;
                }
                opcodes::CMSG_ITEM_REFUND_INFO => {
                    let guid = paquet.read_u64();
                    let achat = self.vue.lock().unwrap_or_else(|e| e.into_inner()).achats.iter().find(|(g, ..)| *g == guid).copied();
                    // Comme AzerothCore, un objet non remboursable reste sans reponse.
                    if let Some((_, prix, quand)) = achat.filter(|(_, _, q)| q.elapsed() < objets::DELAI_DE_REMBOURSEMENT) {
                        let restant = objets::DELAI_DE_REMBOURSEMENT.saturating_sub(quand.elapsed());
                        let (op, corps) = objets::paquet_de_remboursement(opcodes::SMSG_ITEM_REFUND_INFO_RESPONSE, guid, prix, restant);
                        self.envoyer(op, &corps)?;
                    }
                }
                opcodes::CMSG_ITEM_REFUND => {
                    let guid = paquet.read_u64();
                    let achat = {
                        let mut vue = self.vue.lock().unwrap_or_else(|e| e.into_inner());
                        let trouve = vue.achats.iter().position(|(g, _, q)| *g == guid && q.elapsed() < objets::DELAI_DE_REMBOURSEMENT);
                        trouve.map(|i| vue.achats.remove(i))
                    };
                    match achat {
                        Some((_, prix, quand)) => {
                            let restant = objets::DELAI_DE_REMBOURSEMENT.saturating_sub(quand.elapsed());
                            self.modifier_le_personnage(etat, |perso| {
                                let Some((_, _, mut envois)) = objets::retirer(perso, guid) else {
                                    let mut p = Packet::new(0);
                                    p.write_u64(guid);
                                    p.write_u8(objets::REMBOURSEMENT_REFUSE);
                                    return vec![(opcodes::SMSG_ITEM_REFUND_RESULT, p.data)];
                                };
                                perso.argent = perso.argent.saturating_add(prix);
                                let mut c = Champs::nouveau();
                                c.poser(PLAYER_FIELD_COINAGE, perso.argent);
                                envois.push((opcodes::SMSG_UPDATE_OBJECT, peuplement::paquet_de_valeurs(perso.guid, &c)));
                                envois.push(objets::paquet_de_remboursement(opcodes::SMSG_ITEM_REFUND_RESULT, guid, prix, restant));
                                envois
                            })?;
                        }
                        None => {
                            let mut p = Packet::new(0);
                            p.write_u64(guid);
                            p.write_u8(objets::REMBOURSEMENT_REFUSE);
                            self.envoyer(opcodes::SMSG_ITEM_REFUND_RESULT, &p.data)?;
                        }
                    }
                }
                opcodes::CMSG_ITEM_NAME_QUERY => {
                    let entree = paquet.read_u32();
                    let gabarit = etat.peuplement.butins.gabarits.get(&entree).cloned().or_else(|| etat.base.as_ref().and_then(|b| b.gabarit_d_item(entree)));
                    let (nom, type_d_inventaire) = gabarit.map(|g| (g.nom, g.type_d_inventaire)).unwrap_or_else(|| (format!("Objet {entree}"), 0));
                    let r = quest3d_net::world::inventaire::build_item_name_query_response(entree, &nom, type_d_inventaire);
                    self.envoyer(r.opcode, &r.data)?;
                }
                opcodes::CMSG_USE_ITEM => {
                    let _sac = paquet.read_u8();
                    let _case = paquet.read_u8();
                    let _compteur = paquet.read_u8();
                    let sort = paquet.read_u32();
                    let guid = paquet.read_u64();
                    if !paquet.tronque {
                        let gabarits = etat.peuplement.butins.gabarits.clone();
                        // TSK-995 suite 3 : une boisson alcoolisee enivre.
                        let bu = self.personnage(etat).and_then(|p| crate::objets::case_du_guid(&p, guid).map(|c| p.sac[c].entree)).and_then(|entree| gabarits.get(&entree).filter(|g| jr::est_alcoolise(g.classe, &g.nom)).map(|_| entree));
                        self.modifier_le_personnage(etat, |perso| crate::objets::utiliser(perso, guid, sort, &gabarits))?;
                        if let (Some(joueur), Some(entree)) = (self.joueur, bu) {
                            let envois = self.vue.lock().unwrap_or_else(|e| e.into_inner()).ivresse.boire(joueur, entree, Instant::now());
                            self.envoyer_tout(envois)?;
                        }
                    }
                }
                // TSK-1000 : chuchotement ignore relaye a son auteur, dialogue de quete ferme, journal
                // reordonne, menu du maitre de vol, deconnexion annulee, cadavre sur la carte,
                // teleportation en libre-service.
                opcodes::CMSG_CHAT_IGNORED => {
                    let ignore = paquet.read_u64();
                    if let Some(perso) = self.personnage(etat) {
                        let mut p = Packet::new(0);
                        p.write_u8(CHAT_MSG_IGNORED);
                        p.write_u32(0);
                        p.write_u64(perso.guid);
                        p.write_u32(0);
                        p.write_u64(perso.guid);
                        p.write_u32(perso.nom.len() as u32 + 1);
                        p.write_string(&perso.nom);
                        p.write_u8(0);
                        envoyer_a(etat, ignore, opcodes::SMSG_MESSAGECHAT, &p.data);
                    }
                }
                opcodes::CMSG_QUESTGIVER_CANCEL => {
                    self.envoyer(opcodes::SMSG_GOSSIP_COMPLETE, &[])?;
                }
                opcodes::CMSG_QUESTLOG_SWAP_QUEST => {
                    let (premier, second) = (paquet.read_u8() as usize, paquet.read_u8() as usize);
                    self.modifier_le_personnage(etat, |perso| quetes::echanger(perso, premier, second))?;
                }
                opcodes::CMSG_TAXIQUERYAVAILABLENODES | opcodes::CMSG_ENABLETAXI => {
                    // Un maitre de vol sans aucune route connue : le menu, vide.
                    let pnj = paquet.read_u64();
                    let mut p = Packet::new(0);
                    p.write_u32(1);
                    p.write_u64(pnj);
                    p.write_u32(0);
                    for _ in 0..TAILLE_DU_MASQUE_DE_VOL {
                        p.write_u32(0);
                    }
                    self.envoyer(opcodes::SMSG_SHOWTAXINODES, &p.data)?;
                }
                opcodes::CMSG_LOGOUT_CANCEL => {
                    self.envoyer(opcodes::SMSG_LOGOUT_CANCEL_ACK, &[])?;
                }
                opcodes::CMSG_CORPSE_MAP_POSITION_QUERY => {
                    let lieu = self.vue.lock().unwrap_or_else(|e| e.into_inner()).combat.lieu_de_la_mort;
                    let (x, y, z) = lieu.unwrap_or((0.0, 0.0, 0.0));
                    let mut p = Packet::new(0);
                    p.write_f32(x);
                    p.write_f32(y);
                    p.write_f32(z);
                    p.write_f32(0.0);
                    self.envoyer(opcodes::SMSG_CORPSE_MAP_POSITION_QUERY_RESPONSE, &p.data)?;
                }
                opcodes::CMSG_WORLD_TELEPORT => {
                    if let (Some(joueur), Some((carte, position, orientation))) = (self.joueur, quest3d_net::world::requetes::lire_world_teleport(&mut paquet)) {
                        // Libre-service : la carte reste celle du joueur, la position change.
                        let compteur = {
                            let mut vue = self.vue.lock().unwrap_or_else(|e| e.into_inner());
                            vue.combat.teleportations = vue.combat.teleportations.wrapping_add(1);
                            vue.combat.teleportations
                        };
                        self.modifier_le_personnage(etat, |perso| {
                            if carte == perso.carte {
                                perso.x = position.0;
                                perso.y = position.1;
                                perso.z = position.2;
                                perso.orientation = orientation;
                                vec![crate::joueur::paquet_de_teleportation(joueur, compteur, position, orientation)]
                            } else {
                                vec![crate::combat::message_systeme("Le serveur local ne change pas de carte.")]
                            }
                        })?;
                    }
                }
                // TSK-999 : ouverture d'un cadeau, emballage, munitions, lettre d'un courrier, usage
                // rapporte d'un focalisateur ; les emplacements portes et la banque n'existent pas sur
                // le serveur local, qui refuse ces deplacements (`ITEM_DOESNT_GO_TO_SLOT`).
                opcodes::CMSG_OPEN_ITEM => {
                    let (sac, case) = (paquet.read_u8(), paquet.read_u8());
                    self.geste_d_inventaire(etat, crate::objets::case_du_client(sac, case).map(|c| (c, 0)), |perso, (c, _)| crate::objets::ouvrir(perso, c))?;
                }
                opcodes::CMSG_WRAP_ITEM => {
                    let (sp, cp, s, c) = (paquet.read_u8(), paquet.read_u8(), paquet.read_u8(), paquet.read_u8());
                    let cases = crate::objets::case_du_client(sp, cp).zip(crate::objets::case_du_client(s, c));
                    self.geste_d_inventaire(etat, cases, |perso, (papier, cible)| crate::objets::emballer(perso, papier, cible))?;
                }
                opcodes::CMSG_SET_AMMO => {
                    let entree = paquet.read_u32();
                    let gabarits = etat.peuplement.butins.gabarits.clone();
                    self.geste_d_inventaire(etat, Some(entree), |perso, entree| crate::objets::choisir_les_munitions(perso, entree, &gabarits))?;
                }
                opcodes::CMSG_MAIL_CREATE_TEXT_ITEM => {
                    let _boite = paquet.read_u64();
                    let courrier = paquet.read_u32();
                    let existe = self.personnage(etat).is_some_and(|p| p.courriers.iter().any(|c| c.id == courrier));
                    if existe {
                        // Une lettre (`Plain Letter`, 8383) portant le texte du courrier.
                        self.donner_l_objet(etat, LETTRE, 1, 1, 0)?;
                        self.envoyer_tout(vec![crate::social::resultat_de_courrier(courrier, COURRIER_RENDU_PERMANENT, 0)])?;
                    } else {
                        self.envoyer_tout(vec![crate::social::resultat_de_courrier(courrier, COURRIER_RENDU_PERMANENT, COURRIER_ERREUR_INTERNE)])?;
                    }
                }
                opcodes::CMSG_GAMEOBJ_REPORT_USE => {
                    let guid = paquet.read_u64();
                    eprintln!("[monde] usage rapporte de l'objet du monde 0x{guid:X}");
                }
                // TSK-1082 : deplacements dans le sac 255 (sac a dos 23..38, banque 39..66, sacs de banque 67..73).
                opcodes::CMSG_SWAP_INV_ITEM => {
                    // `HandleSwapInvItemOpcode` : case d'arrivee puis case de depart.
                    let (vers, de) = (paquet.read_u8(), paquet.read_u8());
                    let gabarits = etat.peuplement.butins.gabarits.clone();
                    self.geste_d_inventaire(etat, (!paquet.tronque).then_some((de, vers)), |perso, (de, vers)| crate::banque::deplacer(perso, de, vers, &gabarits))?;
                }
                opcodes::CMSG_SWAP_ITEM => {
                    let (sac_d_arrivee, vers, sac_de_depart, de) = (paquet.read_u8(), paquet.read_u8(), paquet.read_u8(), paquet.read_u8());
                    if sac_d_arrivee != 255 || sac_de_depart != 255 {
                        self.envoyer_tout(vec![quetes::message_systeme_d_inventaire(crate::objets::INV_ERR_MAUVAIS_EMPLACEMENT)])?;
                        continue;
                    }
                    let gabarits = etat.peuplement.butins.gabarits.clone();
                    self.geste_d_inventaire(etat, Some((de, vers)), |perso, (de, vers)| crate::banque::deplacer(perso, de, vers, &gabarits))?;
                }
                // TSK-1082 : de la banque vers le sac a dos (`HandleAutoStoreBankItemOpcode`).
                opcodes::CMSG_AUTOSTORE_BANK_ITEM => {
                    let (sac, case) = (paquet.read_u8(), paquet.read_u8());
                    let gabarits = etat.peuplement.butins.gabarits.clone();
                    self.geste_d_inventaire(etat, (sac == 255).then_some(case), |perso, case| crate::banque::retirer(perso, case, &gabarits))?;
                }
                // TSK-1082 : achat de l'emplacement de sac de banque suivant.
                opcodes::CMSG_BUY_BANK_SLOT => {
                    let guid = paquet.read_u64();
                    let banquier = etat.peuplement.creature(guid).is_some_and(|c| c.drapeaux_pnj & 0x20000 != 0);
                    let prix = etat.peuplement.prix_de_banque.clone();
                    self.modifier_le_personnage(etat, |perso| crate::banque::acheter_un_emplacement(perso, &prix, banquier).1)?;
                }
                opcodes::CMSG_AUTOEQUIP_ITEM_SLOT | opcodes::CMSG_STORE_LOOT_IN_SLOT => {
                    self.envoyer_tout(vec![quetes::message_systeme_d_inventaire(crate::objets::INV_ERR_MAUVAIS_EMPLACEMENT)])?;
                }
                opcodes::CMSG_AUTOSTORE_BAG_ITEM => {
                    let (_sac, _case, sac_d_arrivee) = (paquet.read_u8(), paquet.read_u8(), paquet.read_u8());
                    if sac_d_arrivee != 255 {
                        self.envoyer_tout(vec![quetes::message_systeme_d_inventaire(crate::objets::INV_ERR_MAUVAIS_EMPLACEMENT)])?;
                    }
                }
                // TSK-984 suite 3 : gabarit d'un objet d'inventaire (`item_template` si exportee).
                opcodes::CMSG_ITEM_QUERY_SINGLE => {
                    let entree = paquet.read_u32();
                    let gabarit = etat.peuplement.butins.gabarits.get(&entree).cloned().or_else(|| etat.base.as_ref().and_then(|b| b.gabarit_d_item(entree)));
                    let (op, corps) = crate::objets::paquet_de_gabarit_d_item(entree, gabarit.as_ref());
                    self.envoyer(op, &corps)?;
                }
                // TSK-984 suite 3 : un objet du butin range dans le sac.
                opcodes::CMSG_AUTOSTORE_LOOT_ITEM => {
                    let case = paquet.read_u8();
                    let pris = {
                        let mut vue = self.vue.lock().unwrap_or_else(|e| e.into_inner());
                        vue.combat.cadavre_a_piller().and_then(|g| vue.combat.prendre_l_objet(g, case))
                    };
                    if let Some(((entree, nombre), retire)) = pris {
                        let (empilable, durabilite) = etat.peuplement.butins.gabarits.get(&entree).map_or((1, 0), |g| (g.empilable, g.durabilite));
                        self.envoyer_tout(vec![retire])?;
                        self.donner_l_objet(etat, entree, nombre, empilable, durabilite)?;
                    }
                }
                // TSK-995 : experience d'exploration a la premiere visite d'une aire, cadavre, cabrage.
                opcodes::CMSG_ZONEUPDATE => {
                    let aire = paquet.read_u32();
                    if aire != 0 && !paquet.tronque {
                        self.vue.lock().unwrap_or_else(|e| e.into_inner()).social.zone = aire;
                        self.modifier_le_personnage(etat, |perso| {
                            if perso.aires_explorees.contains(&aire) {
                                return Vec::new();
                            }
                            perso.aires_explorees.push(aire);
                            perso.zone = aire;
                            let xp = 10 * perso.niveau as u32 + 10;
                            let niveaux = perso.gagner_de_l_xp(xp);
                            let mut envois = Vec::new();
                            let e = quest3d_net::world::joueur::build_exploration_experience(aire, xp);
                            envois.push((e.opcode, e.data));
                            for niveau in &niveaux {
                                envois.push(quetes::paquet_de_montee(*niveau));
                            }
                            envois.push((opcodes::SMSG_UPDATE_OBJECT, peuplement::paquet_de_valeurs(perso.guid, &quetes::champs_de_progression(perso, &niveaux))));
                            envois
                        })?;
                    }
                }
                opcodes::MSG_CORPSE_QUERY => {
                    let cadavre = {
                        let vue = self.vue.lock().unwrap_or_else(|e| e.into_inner());
                        match (vue.combat.mort_du_joueur, vue.combat.lieu_de_la_mort, vue.joueur) {
                            (Some(_), Some((x, y, z)), Some((carte, ..))) => Some((carte, x, y, z, carte)),
                            _ => None,
                        }
                    };
                    let r = quest3d_net::world::joueur::build_corpse_query_response(cadavre);
                    self.envoyer(r.opcode, &r.data)?;
                }
                // TSK-995 suite 3 : liberation d'esprit, reprise du corps, descente de monture.
                opcodes::CMSG_REPOP_REQUEST => {
                    if let Some(joueur) = self.joueur {
                        let envois = {
                            let mut vue = self.vue.lock().unwrap_or_else(|e| e.into_inner());
                            let mut envois = jr::descendre(joueur, &mut vue.monture);
                            envois.extend(vue.combat.liberer_l_esprit(joueur, Instant::now()));
                            if envois.iter().any(|(op, _)| *op == opcodes::MSG_MOVE_TELEPORT_ACK) {
                                let (carte, x, y, z) = jr::CIMETIERE;
                                vue.joueur = Some((carte, x, y, z));
                                vue.derniere_position = None;
                            }
                            envois
                        };
                        diffuser(etat, Some(joueur), &envois);
                        self.envoyer_tout(envois)?;
                    }
                }
                opcodes::CMSG_RECLAIM_CORPSE => {
                    if let Some(joueur) = self.joueur {
                        let reprise = {
                            let mut vue = self.vue.lock().unwrap_or_else(|e| e.into_inner());
                            let cadavre = vue.combat.lieu_de_la_mort;
                            let reprise = vue.combat.reprendre_le_corps(joueur, Instant::now());
                            if let (Ok(_), Some((x, y, z)), Some((carte, ..))) = (&reprise, cadavre, vue.joueur) {
                                vue.joueur = Some((carte, x, y, z));
                                vue.derniere_position = None;
                            }
                            reprise
                        };
                        match reprise {
                            Ok(envois) => {
                                diffuser(etat, Some(joueur), &envois);
                                self.envoyer_tout(envois)?;
                            }
                            Err(restant) => {
                                let r = quest3d_net::world::joueur::build_corpse_reclaim_delay(restant);
                                self.envoyer(r.opcode, &r.data)?;
                            }
                        }
                    }
                }
                opcodes::CMSG_CANCEL_MOUNT_AURA => {
                    if let Some(joueur) = self.joueur {
                        let envois = jr::descendre(joueur, &mut self.vue.lock().unwrap_or_else(|e| e.into_inner()).monture);
                        diffuser(etat, Some(joueur), &envois);
                        self.envoyer_tout(envois)?;
                    }
                }
                // L'accuse de teleportation du client : la position suit deja.
                opcodes::MSG_MOVE_TELEPORT_ACK => {}
                // TSK-1427 : le client est arrive sur la nouvelle carte : ce qui attendait part, puis la vue.
                opcodes::MSG_MOVE_WORLDPORT_ACK => {
                    let apres = {
                        let mut v = self.vue.lock().unwrap_or_else(|e| e.into_inner());
                        v.derniere_position = None;
                        v.transfert.take()
                    };
                    if let Some(apres) = apres {
                        self.envoyer_tout(apres)?;
                    }
                    rafraichir_la_vue(&self.vue, &self.ecrivain, &etat.peuplement, &etat.simulation, &etat.etats_d_objets)?;
                }
                opcodes::CMSG_MOUNTSPECIAL_ANIM => {
                    if let Some(guid) = self.joueur {
                        let a = quest3d_net::world::joueur::build_mountspecial_anim(guid);
                        diffuser_brut(etat, Some(guid), a.opcode, &a.data);
                    }
                }
                opcodes::CMSG_SET_SELECTION => {
                    let guid = paquet.read_u64();
                    self.vue.lock().unwrap_or_else(|e| e.into_inner()).combat.cible = if guid == 0 { None } else { Some(guid) };
                }
                // TSK-989 : une porte, un coffre, un levier s'ouvre ou se ferme a l'usage.
                opcodes::CMSG_GAMEOBJ_USE => {
                    let guid = paquet.read_u64();
                    // TSK-995 suite 3 : le flotteur se releve ; un poisson si la ligne a mordu.
                    let releve = {
                        let mut vue = self.vue.lock().unwrap_or_else(|e| e.into_inner());
                        match vue.peche.as_ref() {
                            Some(p) if p.guid() == guid => vue.peche.take().map(|p| p.relever()),
                            _ => None,
                        }
                    };
                    // TSK-1189 C01 : un coffre de la partie de survie.
                    let coffre = self.vue.lock().unwrap_or_else(|e| e.into_inner()).survie.as_mut().and_then(|p| p.adaptateur.ouvrir_le_coffre(guid));
                    if let Some(envois) = coffre {
                        diffuser(etat, self.joueur, &envois);
                        self.envoyer_tout(envois)?;
                        continue;
                    }
                    if let Some((poisson, envois)) = releve {
                        diffuser(etat, self.joueur, &envois);
                        self.envoyer_tout(envois)?;
                        if let Some(entree) = poisson {
                            let empilable = etat.peuplement.butins.gabarits.get(&entree).map_or(20, |g| g.empilable.max(1));
                            self.donner_l_objet(etat, entree, 1, empilable, 0)?;
                        }
                        continue;
                    }
                    let envoi = etat.peuplement.objets.iter().find(|o| peuplement::guid_d_objet(o) == guid).and_then(|o| {
                        let mut etats = etat.etats_d_objets.lock().unwrap_or_else(|e| e.into_inner());
                        let courant = etats.get(&guid).copied().unwrap_or(o.etat);
                        let (nouvel_etat, envoi) = peuplement::bascule_d_etat(o, courant)?;
                        etats.insert(guid, nouvel_etat);
                        Some(envoi)
                    });
                    if let Some((op, corps)) = envoi {
                        diffuser(etat, self.joueur, std::slice::from_ref(&(op, corps.clone())));
                        self.envoyer(op, &corps)?;
                    }
                }
                opcodes::CMSG_ATTACKSWING => {
                    let guid = paquet.read_u64();
                    if let (Some(joueur), Some(c)) = (self.joueur, etat.peuplement.creature(guid)) {
                        let envois = {
                            let mut vue = self.vue.lock().unwrap_or_else(|e| e.into_inner());
                            let position = etat.simulation.lock().unwrap_or_else(|e| e.into_inner()).position_de(c);
                            vue.combat.commencer(joueur, c, position, Instant::now())
                        };
                        diffuser(etat, self.joueur, &envois);
                        self.envoyer_tout(envois)?;
                    }
                }
                opcodes::CMSG_ATTACKSTOP => {
                    if let Some(joueur) = self.joueur {
                        let envois = self.vue.lock().unwrap_or_else(|e| e.into_inner()).combat.arreter(joueur);
                        self.envoyer_tout(envois)?;
                    }
                }
                // TSK-984 suite : seuls les sorts a repetition (tir automatique, baguette, lancer) sont joues.
                opcodes::CMSG_CAST_SPELL => {
                    if let (Some(joueur), Some((_, sort, cible))) = (self.joueur, quest3d_net::world::spell::parse_cast_spell(&mut paquet)) {
                        // TSK-992 suite 2 : Apprivoiser une bete.
                        if sort == crate::familier::SORT_APPRIVOISER {
                            self.apprivoiser(etat, joueur, cible)?;
                            continue;
                        }
                        // TSK-995 suite 3 : montures et peche.
                        let hors_combat = {
                            let mut vue = self.vue.lock().unwrap_or_else(|e| e.into_inner());
                            if vue.combat.mort_du_joueur.is_some() {
                                None
                            } else if jr::modele_de_monture(sort).is_some() {
                                jr::monter(joueur, sort, &mut vue.monture)
                            } else if jr::SORTS_DE_PECHE.contains(&sort) {
                                match (vue.joueur, vue.peche.is_some()) {
                                    (Some((carte, x, y, z)), false) => {
                                        let orientation = self.personnage(etat).map_or(0.0, |p| p.orientation);
                                        let (peche, envois) = Peche::lancer(joueur, carte, (x, y, z), orientation, sort, Instant::now());
                                        vue.peche = Some(peche);
                                        Some(envois)
                                    }
                                    _ => Some(Vec::new()),
                                }
                            } else {
                                None
                            }
                        };
                        if let Some(envois) = hors_combat {
                            diffuser(etat, Some(joueur), &envois);
                            self.envoyer_tout(envois)?;
                            continue;
                        }
                        let creature = etat.peuplement.creature(cible).map(|c| (c, etat.simulation.lock().unwrap_or_else(|e| e.into_inner()).position_de(c)));
                        let maintenant = Instant::now();
                        let envois = {
                            let mut vue = self.vue.lock().unwrap_or_else(|e| e.into_inner());
                            if crate::combat::SORTS_A_REPETITION.contains(&sort) {
                                // Tir automatique, baguette, lancer : une creature, sinon « sort inconnu ».
                                creature.and_then(|(c, position)| vue.combat.commencer_le_tir(joueur, sort, c, position, maintenant)).ok_or(63u8)
                            } else {
                                // TSK-1063 : tout autre sort du joueur, d'apres les tables du client.
                                let position = vue.joueur.map(|(_, x, y, z)| (x, y, z)).unwrap_or_default();
                                let fiche = etat.peuplement.sorts.fiche(sort);
                                vue.combat.lancer_un_sort(joueur, sort, fiche, creature, position, maintenant)
                            }
                        };
                        match envois {
                            Ok(envois) => self.envoyer_tout(envois)?,
                            Err(raison) => self.envoyer_tout(vec![crate::combat::paquet_d_echec_de_lancement(sort, raison)])?,
                        }
                    }
                }
                // TSK-1063 : le joueur annule son incantation (mouvement, Echap).
                opcodes::CMSG_CANCEL_CAST => {
                    if let Some(joueur) = self.joueur {
                        let envois = self.vue.lock().unwrap_or_else(|e| e.into_inner()).combat.annuler_l_incantation(joueur);
                        self.envoyer_tout(envois)?;
                    }
                }
                opcodes::CMSG_CANCEL_AUTO_REPEAT_SPELL => {
                    if let Some(joueur) = self.joueur {
                        let envois = self.vue.lock().unwrap_or_else(|e| e.into_inner()).combat.arreter_le_tir(joueur);
                        self.envoyer_tout(envois)?;
                    }
                }
                opcodes::CMSG_LOOT => {
                    let guid = paquet.read_u64();
                    let butin = self.vue.lock().unwrap_or_else(|e| e.into_inner()).combat.piller(guid);
                    if let Some((opcode, corps)) = butin {
                        self.envoyer(opcode, &corps)?;
                    }
                }
                opcodes::CMSG_LOOT_MONEY => {
                    let guid = self.vue.lock().unwrap_or_else(|e| e.into_inner()).combat.cible;
                    let cadavres: Vec<u64> = {
                        let vue = self.vue.lock().unwrap_or_else(|e| e.into_inner());
                        vue.combat.cadavres_avec_argent()
                    };
                    // Le butin ouvert est la cible, sinon le seul cadavre pillable.
                    let ouvert = guid.filter(|g| cadavres.contains(g)).or_else(|| cadavres.first().copied());
                    if let Some(ouvert) = ouvert {
                        let (argent, envois) = self.vue.lock().unwrap_or_else(|e| e.into_inner()).combat.prendre_l_argent(ouvert);
                        self.envoyer_tout(envois)?;
                        if argent > 0 {
                            self.modifier_le_personnage(etat, |perso| {
                                perso.argent = perso.argent.saturating_add(argent);
                                vec![(opcodes::SMSG_UPDATE_OBJECT, peuplement::paquet_de_valeurs(perso.guid, &quetes::champs_de_progression(perso, &[])))]
                            })?;
                        }
                    }
                }
                opcodes::CMSG_LOOT_RELEASE => {
                    let guid = paquet.read_u64();
                    let envois = self.vue.lock().unwrap_or_else(|e| e.into_inner()).combat.relacher(guid);
                    diffuser(etat, self.joueur, &envois);
                    self.envoyer_tout(envois)?;
                }
                opcodes::CMSG_BANKER_ACTIVATE => {
                    let guid = paquet.read_u64();
                    self.envoyer(opcodes::SMSG_SHOW_BANK, &guid.to_le_bytes())?;
                }
                opcodes::CMSG_GOSSIP_HELLO | opcodes::CMSG_QUESTGIVER_HELLO => {
                    let guid = paquet.read_u64();
                    self.dialoguer(etat, guid, None)?;
                }
                opcodes::CMSG_GOSSIP_SELECT_OPTION => {
                    let guid = paquet.read_u64();
                    let menu = paquet.read_u32();
                    let option = paquet.read_u32();
                    let choisie = etat.base.as_ref().and_then(|b| b.menu(menu)).and_then(|(_, options)| options.into_iter().find(|o| o.id == option));
                    // TSK-995 suite 3 : l'option a point d'interet le montre sur la carte, avant son sous-menu.
                    if let Some(o) = choisie.as_ref().filter(|o| o.poi != 0) {
                        let depuis = match (etat.peuplement.creature(guid), self.vue.lock().unwrap_or_else(|e| e.into_inner()).joueur) {
                            (Some(c), _) => Some((c.carte, (c.x, c.y))),
                            (None, Some((carte, x, y, _))) => Some((carte, (x, y))),
                            _ => None,
                        };
                        if let Some((carte, depuis)) = depuis {
                            let poi = jr::point_d_interet(&etat.peuplement, carte, depuis, &o.texte);
                            self.envoyer(poi.0, &poi.1)?;
                        }
                    }
                    // Banque : l'option a bourse (icone 6) d'un banquier (`UNIT_NPC_FLAG_BANKER`) ouvre la banque.
                    let banquier = etat.peuplement.creature(guid).is_some_and(|c| c.drapeaux_pnj & 0x20000 != 0);
                    if banquier && choisie.as_ref().is_some_and(|o| o.icone == 6 && o.sous_menu == 0) {
                        self.envoyer(opcodes::SMSG_GOSSIP_COMPLETE, &[])?;
                        self.envoyer(opcodes::SMSG_SHOW_BANK, &guid.to_le_bytes())?;
                        continue;
                    }
                    let sous_menu = choisie.as_ref().map_or(0, |o| o.sous_menu);
                    if sous_menu != 0 {
                        self.dialoguer(etat, guid, Some(sous_menu))?;
                    } else {
                        self.envoyer(opcodes::SMSG_GOSSIP_COMPLETE, &[])?;
                    }
                }
                opcodes::CMSG_NPC_TEXT_QUERY => {
                    let id = paquet.read_u32();
                    if let (Some(base), Some(perso)) = (etat.base.as_ref(), self.personnage(etat)) {
                        let (opcode, corps) = quetes::paquet_de_texte(base, id, &perso);
                        self.envoyer(opcode, &corps)?;
                    }
                }
                opcodes::CMSG_QUESTGIVER_STATUS_QUERY => {
                    let guid = paquet.read_u64();
                    if let (Some(base), Some(perso)) = (etat.base.as_ref(), self.personnage(etat)) {
                        let statut = quetes::statut_de(base, &etat.peuplement, guid, &perso);
                        let (opcode, corps) = quetes::paquet_de_statut(guid, statut);
                        self.envoyer(opcode, &corps)?;
                    }
                }
                opcodes::CMSG_QUESTGIVER_STATUS_MULTIPLE_QUERY => {
                    if let (Some(base), Some(perso)) = (etat.base.as_ref(), self.personnage(etat)) {
                        let vus: Vec<u64> = self.vue.lock().unwrap_or_else(|e| e.into_inner()).creatures_vues.iter().copied().collect();
                        let statuts: Vec<(u64, u8)> = vus
                            .into_iter()
                            .map(|guid| (guid, quetes::statut_de(base, &etat.peuplement, guid, &perso)))
                            .filter(|(_, statut)| *statut != quetes::DIALOG_STATUS_NONE)
                            .collect();
                        let (opcode, corps) = quetes::paquet_de_statuts(&statuts);
                        self.envoyer(opcode, &corps)?;
                    }
                }
                opcodes::CMSG_QUESTGIVER_QUERY_QUEST => {
                    let guid = paquet.read_u64();
                    let quete = paquet.read_u32();
                    if let (Some(q), Some(perso)) = (etat.base.as_ref().and_then(|b| b.quete(quete)), self.personnage(etat)) {
                        let (opcode, corps) = quetes::paquet_de_details(guid, &q, &perso);
                        self.envoyer(opcode, &corps)?;
                    }
                }
                opcodes::CMSG_QUEST_QUERY => {
                    let quete = paquet.read_u32();
                    if let (Some(q), Some(perso)) = (etat.base.as_ref().and_then(|b| b.quete(quete)), self.personnage(etat)) {
                        let (opcode, corps) = quetes::paquet_de_fiche(&q, &perso);
                        self.envoyer(opcode, &corps)?;
                    }
                }
                opcodes::CMSG_QUESTGIVER_ACCEPT_QUEST => {
                    let _guid = paquet.read_u64();
                    let quete = paquet.read_u32();
                    if let Some(q) = etat.base.as_ref().and_then(|b| b.quete(quete)) {
                        self.modifier_le_personnage(etat, |perso| quetes::accepter(perso, &q))?;
                    }
                }
                opcodes::CMSG_QUESTGIVER_COMPLETE_QUEST | opcodes::CMSG_QUESTGIVER_REQUEST_REWARD => {
                    let guid = paquet.read_u64();
                    let quete = paquet.read_u32();
                    if let (Some(q), Some(perso)) = (etat.base.as_ref().and_then(|b| b.quete(quete)), self.personnage(etat)) {
                        let terminee = perso.quetes.iter().any(|e| e.id == quete && e.terminee);
                        let (opcode, corps) = if terminee {
                            quetes::paquet_d_offre_de_recompense(guid, &q, &perso)
                        } else {
                            quetes::paquet_de_demande(guid, &q, &perso, false)
                        };
                        self.envoyer(opcode, &corps)?;
                    }
                }
                opcodes::CMSG_QUESTGIVER_CHOOSE_REWARD => {
                    let guid = paquet.read_u64();
                    let quete = paquet.read_u32();
                    if let Some(q) = etat.base.as_ref().and_then(|b| b.quete(quete)) {
                        self.modifier_le_personnage(etat, |perso| quetes::rendre(perso, &q))?;
                        // Comme AzerothCore : la quete suivante est proposee aussitot si ce PNJ la donne.
                        if q.suivante != 0 {
                            if let (Some(base), Some(perso), Some(c)) = (etat.base.as_ref(), self.personnage(etat), etat.peuplement.creature(guid)) {
                                let offre = quetes::offre_de(base, c.entree, &perso);
                                if let Some(suivante) = offre.proposees.iter().find(|s| s.id == q.suivante) {
                                    let (opcode, corps) = quetes::paquet_de_details(guid, suivante, &perso);
                                    self.envoyer(opcode, &corps)?;
                                }
                            }
                        }
                    }
                }
                opcodes::CMSG_QUESTLOG_REMOVE_QUEST => {
                    let emplacement = paquet.read_u8() as usize;
                    self.modifier_le_personnage(etat, |perso| quetes::abandonner(perso, emplacement))?;
                }
                opcodes::CMSG_QUERY_QUESTS_COMPLETED => {
                    if let Some(perso) = self.personnage(etat) {
                        let mut p = Packet::new(0);
                        p.write_u32(perso.quetes_terminees.len() as u32);
                        for id in &perso.quetes_terminees {
                            p.write_u32(*id);
                        }
                        self.envoyer(opcodes::SMSG_QUERY_QUESTS_COMPLETED_RESPONSE, &p.data)?;
                    }
                }
                opcodes::CMSG_MESSAGECHAT => {
                    let genre = paquet.read_u32();
                    let langue = paquet.read_u32();
                    if let Some(perso) = self.personnage(etat) {
                        let copie = paquet.clone();
                        let social = {
                            let mut vue = self.vue.lock().unwrap_or_else(|e| e.into_inner());
                            let Vue { social, bots, .. } = &mut *vue;
                            social.discuter(genre, langue, &mut paquet, &perso, bots)
                        };
                        if let Some(envois) = social {
                            // TSK-993 suite 3 / TSK-990 : le chuchotement vise peut-etre un autre joueur en jeu.
                            let pas_un_bot = genre == CHAT_MSG_WHISPER && envois.iter().any(|(op, _)| *op == opcodes::SMSG_CHAT_PLAYER_NOT_FOUND);
                            if pas_un_bot {
                                let mut p = copie;
                                let cible = p.read_string();
                                let texte = p.read_string();
                                if let Some(envois) = chuchoter_a_un_joueur(etat, &perso, &cible, langue, &texte) {
                                    self.envoyer_tout(envois)?;
                                    continue;
                                }
                            }
                            self.envoyer_tout(envois)?;
                            continue;
                        }
                    }
                    if matches!(genre, CHAT_MSG_SAY | CHAT_MSG_YELL | CHAT_MSG_EMOTE) {
                        let texte = paquet.read_string();
                        // TSK-998 : les commandes « . » du serveur local ne sont pas dites.
                        if texte.starts_with('.') {
                            let reponse = self.commande(etat, texte.trim());
                            // TSK-1157 : une commande qui a deja tout envoye (`.survie objets`) ne repond rien.
                            if !reponse.is_empty() {
                                self.envoyer_tout(vec![crate::combat::message_systeme(&reponse)])?;
                            }
                            continue;
                        }
                        if let Some(guid) = self.joueur {
                            let mut p = Packet::new(0);
                            p.write_u8(genre as u8);
                            p.write_u32(langue);
                            p.write_u64(guid);
                            p.write_u32(0);
                            p.write_u64(guid);
                            p.write_u32(texte.len() as u32 + 1);
                            p.write_string(&texte);
                            p.write_u8(0);
                            // TSK-990 : les autres joueurs l'entendent.
                            diffuser_brut(etat, Some(guid), opcodes::SMSG_MESSAGECHAT, &p.data);
                            self.envoyer(opcodes::SMSG_MESSAGECHAT, &p.data)?;
                        }
                    }
                }
                opcodes::CMSG_LOGOUT_REQUEST => {
                    let mut p = Packet::new(0);
                    p.write_u32(0);
                    p.write_u8(1); // immediat
                    self.envoyer(opcodes::SMSG_LOGOUT_RESPONSE, &p.data)?;
                    self.sauver(etat);
                    if let Some(guid) = self.joueur.take() {
                        quitter_le_monde(etat, guid);
                    }
                    {
                        let mut vue = self.vue.lock().unwrap_or_else(|e| e.into_inner());
                        vue.joueur = None;
                        vue.derniere_position = None;
                        vue.creatures_vues.clear();
                        vue.objets_vus.clear();
                        vue.bots = Bots::default();
                        let session = vue.social.connexion.elapsed().as_secs() as u32;
                        vue.social = Social::new();
                        drop(vue);
                        self.modifier_le_personnage(etat, |perso| {
                            perso.temps_joue = perso.temps_joue.saturating_add(session);
                            Vec::new()
                        })?;
                    }
                    self.envoyer(opcodes::SMSG_LOGOUT_COMPLETE, &[])?;
                }
                opcodes::CMSG_SET_ACTIVE_MOVER => {}
                // TSK-1001 : temps saute rediffuse aux autres, canalisation interrompue, resurrection
                // propre, unite pilotee relachee (la banque : TSK-1082).
                opcodes::CMSG_MOVE_TIME_SKIPPED => {
                    if let Some((guid, millisecondes)) = quest3d_net::world::secondaires::lire_move_time_skipped(&mut paquet) {
                        let r = quest3d_net::world::secondaires::build_msg_move_time_skipped(guid, millisecondes);
                        diffuser_brut(etat, self.joueur, r.opcode, &r.data);
                    }
                }
                opcodes::CMSG_CANCEL_CHANNELLING => {
                    let _sort = paquet.read_u32();
                    if let Some(joueur) = self.joueur {
                        let mut p = Packet::new(0);
                        p.write_packed_guid(joueur);
                        p.write_u32(0);
                        self.envoyer(opcodes::MSG_CHANNEL_UPDATE, &p.data)?;
                    }
                }
                opcodes::CMSG_SELF_RES => {
                    if let Some(joueur) = self.joueur {
                        let envois = {
                            let mut vue = self.vue.lock().unwrap_or_else(|e| e.into_inner());
                            vue.combat.auto_resurrection(joueur)
                        };
                        self.envoyer_tout(envois)?;
                    }
                }
                // TSK-1082 : du sac a dos vers la premiere case de banque libre.
                opcodes::CMSG_AUTOBANK_ITEM => {
                    let (sac, case) = (paquet.read_u8(), paquet.read_u8());
                    let gabarits = etat.peuplement.butins.gabarits.clone();
                    self.geste_d_inventaire(etat, (sac == 255).then_some(case), |perso, case| crate::banque::deposer(perso, case, &gabarits))?;
                }
                opcodes::CMSG_MOVE_NOT_ACTIVE_MOVER => {}
                // TSK-992 : le familier (nom, renommage, ordres, renvoi).
                opcodes::CMSG_PET_NAME_QUERY => {
                    let reponse = self.vue.lock().unwrap_or_else(|e| e.into_inner()).familier.as_ref().and_then(|f| f.repondre_au_nom(&mut paquet));
                    if let Some((op, corps)) = reponse {
                        self.envoyer(op, &corps)?;
                    }
                }
                opcodes::CMSG_PET_RENAME => {
                    let Some(guid) = self.joueur else { continue };
                    let (envois, nom) = {
                        let mut vue = self.vue.lock().unwrap_or_else(|e| e.into_inner());
                        let Some(f) = vue.familier.as_mut() else { continue };
                        (f.renommer(&mut paquet, guid), f.nom.clone())
                    };
                    // TSK-992 suite : le nom accepte est sauve avec le personnage.
                    if envois.iter().any(|(op, _)| *op == opcodes::SMSG_PET_NAME_QUERY_RESPONSE) {
                        let mut personnages = etat.personnages.lock().unwrap_or_else(|e| e.into_inner());
                        if let Some(perso) = personnages.par_guid_mut(guid) {
                            perso.nom_du_familier = nom;
                            let _ = personnages.sauver();
                        }
                    }
                    // Le nouveau nom se propage : les autres clients redemandent le nom sur `UNIT_FIELD_PETNUMBER`.
                    diffuser(etat, Some(guid), &envois);
                    self.envoyer_tout(envois)?;
                }
                opcodes::CMSG_PET_ACTION => {
                    let Some(guid) = self.joueur else { continue };
                    let envois = {
                        let mut vue = self.vue.lock().unwrap_or_else(|e| e.into_inner());
                        let Vue { familier, combat, creatures_vues, .. } = &mut *vue;
                        let Some(f) = familier.as_mut() else { continue };
                        let creatures = combat.creatures();
                        f.ordonner(&mut paquet, |cible| match creatures.get(&cible) {
                            Some(c) => Some(c.morte_depuis.is_none()),
                            None => creatures_vues.contains(&cible).then_some(true),
                        })
                    };
                    diffuser(etat, Some(guid), &envois);
                    self.envoyer_tout(envois)?;
                }
                // TSK-997 : barre du familier reorganisee, arret d'attaque, infos redemandees, refus de butin.
                opcodes::CMSG_PET_SET_ACTION => {
                    let envois = self.vue.lock().unwrap_or_else(|e| e.into_inner()).familier.as_mut().map(|f| f.placer(&mut paquet)).unwrap_or_default();
                    self.envoyer_tout(envois)?;
                }
                opcodes::CMSG_PET_STOP_ATTACK => {
                    let Some(guid) = self.joueur else { continue };
                    let pet = paquet.read_u64();
                    let envois = self.vue.lock().unwrap_or_else(|e| e.into_inner()).familier.as_mut().filter(|f| f.guid == pet).map(|f| f.arreter()).unwrap_or_default();
                    diffuser(etat, Some(guid), &envois);
                    self.envoyer_tout(envois)?;
                }
                opcodes::CMSG_REQUEST_PET_INFO => {
                    let envois = self.vue.lock().unwrap_or_else(|e| e.into_inner()).familier.as_ref().map(|f| vec![f.barre(), f.mode()]).unwrap_or_default();
                    self.envoyer_tout(envois)?;
                }
                opcodes::CMSG_OPT_OUT_OF_LOOT | opcodes::CMSG_TOTEM_DESTROYED | opcodes::CMSG_UNLEARN_SPELL | opcodes::CMSG_PET_UNLEARN | opcodes::CMSG_PET_UNLEARN_TALENTS => {
                    // Pas de butin de groupe, de totem ni de desapprentissage sur le serveur local : accuses sans effet.
                }
                opcodes::CMSG_PET_ABANDON => {
                    let Some(guid) = self.joueur else { continue };
                    let envois = self.vue.lock().unwrap_or_else(|e| e.into_inner()).familier.take().map(|f| f.abandonner(guid)).unwrap_or_default();
                    // TSK-992 suite 2 : la bete apprivoisee renvoyee ne revient pas (ni son nom) ; le loup de
                    // depart reprendra sa place, avec le nom qu'on lui avait donne.
                    if !envois.is_empty() {
                        let mut personnages = etat.personnages.lock().unwrap_or_else(|e| e.into_inner());
                        if let Some(perso) = personnages.par_guid_mut(guid).filter(|p| p.familier_entree != 0) {
                            perso.familier_entree = 0;
                            perso.familier_modele = 0;
                            perso.nom_du_familier.clear();
                            let _ = personnages.sauver();
                        }
                    }
                    diffuser(etat, Some(guid), &envois);
                    self.envoyer_tout(envois)?;
                }
                opcode if crate::social::concerne(opcode) => {
                    let Some(guid) = self.joueur else { continue };
                    let copie = paquet.clone();
                    let envois = {
                        let mut personnages = etat.personnages.lock().unwrap_or_else(|e| e.into_inner());
                        let Some(perso) = personnages.par_guid_mut(guid) else { continue };
                        let mut vue = self.vue.lock().unwrap_or_else(|e| e.into_inner());
                        let Vue { social, bots, .. } = &mut *vue;
                        let envois = social.traiter(opcode, &mut paquet, perso, bots);
                        drop(vue);
                        let _ = personnages.sauver();
                        envois
                    };
                    // TSK-993 suite 3 : l'arrivee ou le depart d'un canal se diffuse (`USERLIST_*`).
                    if let (Some(guid), opcodes::CMSG_JOIN_CHANNEL | opcodes::CMSG_LEAVE_CHANNEL) = (self.joueur, opcode) {
                        let canal = canal_du_paquet(opcode, &mut copie.clone());
                        if let Some((id, canal)) = canal {
                            let membres = etat.joueurs_en_ligne().len() as u32;
                            let genre = if opcode == opcodes::CMSG_JOIN_CHANNEL { ListeDUtilisateurs::Ajoute } else { ListeDUtilisateurs::Retire };
                            let l = quest3d_net::world::systeme::build_userlist(genre, guid, 0, 0, membres, &canal);
                            // TSK-1000 : un canal constant ne va qu'aux sessions qui le surveillent
                            // (`CMSG_SET_CHANNEL_WATCH`), un canal libre a tous ses membres.
                            diffuser_le_roster(etat, Some(guid), &canal, canal_constant(id), l.opcode, &l.data);
                        }
                    }
                    self.envoyer_tout(envois)?;
                }
                opcode if est_un_mouvement(opcode) => {
                    let guid = paquet.read_packed_guid();
                    let _drapeaux = paquet.read_u32();
                    let _drapeaux_2 = paquet.read_u16();
                    let _temps = paquet.read_u32();
                    let x = paquet.read_f32();
                    let y = paquet.read_f32();
                    let z = paquet.read_f32();
                    let orientation = paquet.read_f32();
                    if Some(guid) == self.joueur && !paquet.tronque {
                        let mut personnages = etat.personnages.lock().unwrap_or_else(|e| e.into_inner());
                        if let Some(perso) = personnages.par_guid_mut(guid) {
                            perso.x = x;
                            perso.y = y;
                            perso.z = z;
                            perso.orientation = orientation;
                            let carte = perso.carte;
                            drop(personnages);
                            self.vue.lock().unwrap_or_else(|e| e.into_inner()).joueur = Some((carte, x, y, z));
                            // TSK-990 : les autres sessions voient le joueur bouger (meme paquet, son guid).
                            diffuser_brut(etat, Some(guid), opcode, &paquet.data);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// TSK-992 suite 2 : Apprivoiser une bete (`CMSG_CAST_SPELL` 1515) sur `cible` : la bete quitte le
    /// monde pour tous, devient le familier (cree chez tous, barre et mode chez le maitre) et est
    /// sauvee avec le personnage ; sinon `SMSG_PET_TAME_FAILURE`.
    fn apprivoiser(&mut self, etat: &EtatDuMonde, joueur: u64, cible: u64) -> std::io::Result<()> {
        let Some(perso) = self.personnage(etat) else { return Ok(()) };
        let Some(c) = etat.peuplement.creature(cible) else {
            let (op, corps) = Familier::paquet_d_echec_d_apprivoisement(crate::familier::APPRIVOISEMENT_PAS_APPRIVOISABLE);
            return self.envoyer(op, &corps);
        };
        let nom = etat.base.as_ref().and_then(|b| b.gabarit(c.entree)).map(|g| g.nom).unwrap_or_default();
        let resultat = {
            let vue = self.vue.lock().unwrap_or_else(|e| e.into_inner());
            let vivante = vue.combat.creatures().get(&cible).is_none_or(|e| e.morte_depuis.is_none());
            Familier::apprivoiser(&perso, c, &nom, vue.familier.is_some(), vivante)
        };
        let familier = match resultat {
            Ok(f) => f,
            Err(raison) => {
                let (op, corps) = Familier::paquet_d_echec_d_apprivoisement(raison);
                return self.envoyer(op, &corps);
            }
        };
        // La bete quitte le monde : retiree de la simulation et de toutes les vues.
        {
            let mut vue = self.vue.lock().unwrap_or_else(|e| e.into_inner());
            let mut simulation = etat.simulation.lock().unwrap_or_else(|e| e.into_inner());
            let position = simulation.position_de(c);
            vue.combat.retirer_la_creature(c, position, &mut simulation, Instant::now());
        }
        let destruction = peuplement::paquet_hors_de_portee(&[cible]);
        {
            let sessions = etat.sessions.lock().unwrap_or_else(|e| e.into_inner());
            for s in sessions.values() {
                s.vue.lock().unwrap_or_else(|e| e.into_inner()).creatures_vues.remove(&cible);
            }
        }
        diffuser_brut(etat, Some(joueur), opcodes::SMSG_UPDATE_OBJECT, &destruction);
        self.vue.lock().unwrap_or_else(|e| e.into_inner()).creatures_vues.remove(&cible);
        self.envoyer(opcodes::SMSG_UPDATE_OBJECT, &destruction)?;
        // Le familier apparait pour tous, sa barre pour le maitre ; sauve avec le personnage.
        diffuser_brut(etat, Some(joueur), opcodes::SMSG_UPDATE_OBJECT, &familier.bloc_de_creation(joueur));
        self.envoyer_tout(familier.a_l_entree(joueur))?;
        {
            let mut personnages = etat.personnages.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(p) = personnages.par_guid_mut(joueur) {
                p.familier_entree = familier.entree;
                p.familier_modele = familier.modele;
                p.nom_du_familier = familier.nom.clone();
                let _ = personnages.sauver();
            }
        }
        self.vue.lock().unwrap_or_else(|e| e.into_inner()).familier = Some(familier);
        Ok(())
    }

    /// TSK-998 : commandes « . » du serveur local (libre-service, sans MJ) : `.rename`,
    /// `.customize`, `.changefaction`, `.changerace` marquent le personnage pour la prochaine
    /// selection ; la reponse est un message systeme.
    fn commande(&mut self, etat: &EtatDuMonde, texte: &str) -> String {
        use crate::personnages::{A_LA_CONNEXION_FACTION, A_LA_CONNEXION_PERSONNALISER, A_LA_CONNEXION_RACE, A_LA_CONNEXION_RENOMMER};
        let mut mots = texte.split_whitespace();
        let nom = mots.next().unwrap_or("").to_ascii_lowercase();
        // TSK-1044 C02 : `.survie` lance une partie de survie autour du joueur, `.survie carte <n>`
        // choisit une carte proposee, `.survie stop` l'arrete.
        if nom == ".survie" {
            let sous = mots.next().unwrap_or("").to_ascii_lowercase();
            // TSK-1047 : `.survie evenement <json>` garde le reste de la ligne tel quel.
            let reste = texte
                .trim_start()
                .split_once(char::is_whitespace)
                .and_then(|(_, r)| r.trim_start().split_once(char::is_whitespace))
                .map_or("", |(_, r)| r.trim())
                .to_string();
            let n = mots.next().and_then(|m| m.parse::<usize>().ok());
            return self.commande_de_survie(etat, &sous, n, &reste);
        }
        // TSK-999 : `.additem <entree> [nombre]`, comme la commande MJ d'AzerothCore.
        if nom == ".additem" {
            let entree = mots.next().and_then(|m| m.parse::<u32>().ok()).filter(|e| *e != 0);
            let nombre = mots.next().and_then(|m| m.parse::<u32>().ok()).unwrap_or(1).max(1);
            let Some(entree) = entree else { return "Usage : .additem <entree> [nombre]".into() };
            if self.joueur.is_none() {
                return "Entrez en jeu d'abord.".into();
            }
            let gabarit = etat.peuplement.butins.gabarits.get(&entree).cloned().or_else(|| etat.base.as_ref().and_then(|b| b.gabarit_d_item(entree)));
            let (empilable, durabilite) = gabarit.as_ref().map_or((nombre.max(1), 0), |g| (g.empilable, g.durabilite));
            return match self.donner_l_objet(etat, entree, nombre, empilable.max(nombre), durabilite) {
                Ok(Some(_)) => format!("{nombre} x objet {entree} ajoute(s) au sac."),
                Ok(None) => "Sac plein.".into(),
                Err(e) => format!("Echec : {e}"),
            };
        }
        let (service, libelle) = match nom.as_str() {
            ".rename" => (A_LA_CONNEXION_RENOMMER, "renommage"),
            ".customize" => (A_LA_CONNEXION_PERSONNALISER, "personnalisation"),
            ".changefaction" => (A_LA_CONNEXION_FACTION, "changement de faction"),
            ".changerace" => (A_LA_CONNEXION_RACE, "changement de race"),
            _ => return "Commande inconnue. Commandes : .rename, .customize, .changefaction, .changerace, .additem, .survie".into(),
        };
        let Some(guid) = self.joueur else { return "Entrez en jeu d'abord.".into() };
        let mut personnages = etat.personnages.lock().unwrap_or_else(|e| e.into_inner());
        match personnages.par_guid_mut(guid) {
            Some(p) => {
                p.a_la_connexion |= service;
                let _ = personnages.sauver();
                format!("Le {libelle} sera propose a la prochaine selection de personnage : deconnectez-vous.")
            }
            None => "Personnage introuvable.".into(),
        }
    }

    /// TSK-999 : un geste d'inventaire sur le personnage ; `Err(code)` devient
    /// `SMSG_INVENTORY_CHANGE_FAILURE`, un argument absent le code « objet introuvable ».
    fn geste_d_inventaire<A>(
        &mut self,
        etat: &EtatDuMonde,
        argument: Option<A>,
        geste: impl FnOnce(&mut crate::personnages::Personnage, A) -> Result<Vec<quetes::Envoi>, u8>,
    ) -> std::io::Result<()> {
        let Some(argument) = argument else {
            return self.envoyer_tout(vec![quetes::message_systeme_d_inventaire(crate::objets::INV_ERR_OBJET_INTROUVABLE)]);
        };
        self.modifier_le_personnage(etat, |perso| match geste(perso, argument) {
            Ok(envois) => envois,
            Err(code) => vec![quetes::message_systeme_d_inventaire(code)],
        })
    }

    /// Range `nombre` objets `entree` dans le sac du joueur et l'annonce (creation ou pile,
    /// `SMSG_ITEM_PUSH_RESULT`) ; sac plein : le message d'inventaire.
    fn donner_l_objet(&mut self, etat: &EtatDuMonde, entree: u32, nombre: u32, empilable: u32, durabilite: u32) -> std::io::Result<Option<usize>> {
        let mut rangee = None;
        self.modifier_le_personnage(etat, |perso| {
            let Some((case, nouvelle, total)) = crate::objets::ranger(perso, entree, nombre, empilable) else {
                return vec![quetes::message_systeme_d_inventaire(INV_ERR_SAC_PLEIN)];
            };
            rangee = Some(case);
            let mut envois = Vec::new();
            if nouvelle {
                envois.push(crate::objets::paquet_d_objet_du_sac(perso, case, durabilite));
                let mut champs = Champs::nouveau();
                crate::objets::poser_le_sac(&mut champs, perso);
                envois.push((opcodes::SMSG_UPDATE_OBJECT, peuplement::paquet_de_valeurs(perso.guid, &champs)));
            } else {
                let mut champs = Champs::nouveau();
                champs.poser(ITEM_FIELD_STACK_COUNT, perso.sac[case].nombre);
                envois.push((opcodes::SMSG_UPDATE_OBJECT, peuplement::paquet_de_valeurs(crate::objets::guid_d_objet_du_sac(perso, case), &champs)));
            }
            envois.push(crate::objets::paquet_d_objet_recu(perso, case, entree, nombre, total));
            envois
        })?;
        Ok(rangee)
    }

    /// TSK-1044 C02 : sous-commandes de `.survie` ; la reponse est un message systeme.
    fn commande_de_survie(&mut self, etat: &EtatDuMonde, sous: &str, n: Option<usize>, reste: &str) -> String {
        let Some(guid) = self.joueur else { return "Entrez en jeu d'abord.".into() };
        // TSK-1157 : `.survie archetype <n>` lance la partie avec un archetype (classe et apparence).
        let archetype = match sous {
            "archetype" | "heros" => match n.and_then(|n| crate::survie::archetypes::archetype(n as u32)) {
                Some(a) => Some(a),
                None => return format!("Usage : .survie archetype <1 a {}>", crate::survie::archetypes::ARCHETYPES.len()),
            },
            _ => None,
        };
        let chemin_du_profil = etat.personnages.lock().unwrap_or_else(|e| e.into_inner()).chemin_du_profil_de_survie();
        match sous {
            "" | "start" | "lancer" | "archetype" | "heros" => {
                let Some(perso) = self.personnage(etat) else { return "Personnage introuvable.".into() };
                let mut v = self.vue.lock().unwrap_or_else(|e| e.into_inner());
                if v.survie.is_some() {
                    return "Une partie est deja en cours (.survie stop pour l'arreter).".into();
                }
                if v.transfert.is_some() {
                    return "[Survie] Changement de carte en cours : reessayez une fois arrive.".into();
                }
                let Some(origine) = v.joueur else { return "Position inconnue.".into() };
                let mut position = origine;
                let mut envois_de_depart = Vec::new();
                // TSK-1157 Q3 : la zone choisie doit etre ouverte pour le compte (deja verifie par
                // `.survie zone`, reverifie ici : le profil a pu changer).
                let profil = crate::survie::profil::Profil::charger(&chemin_du_profil);
                let mut zone_choisie = match v.survie_zone.map(|n| crate::survie::zones::choisir(n, &profil.zones_terminees)) {
                    Some(Err(e)) => return e,
                    Some(Ok(zc)) => Some(zc),
                    None => None,
                };
                // TSK-1046 : pas de partie en ville ni au village (ni en instance hors des zones de survie).
                // Sans zone choisie, la partie part de la premiere zone ouverte de cette carte, sinon
                // (TSK-1427) de la premiere zone ouverte du compte, ou le joueur est teleporte.
                if zone_choisie.is_none() {
                    let zone_annoncee = (v.social.zone != 0).then_some(v.social.zone);
                    if let Some(raison) = etat.peuplement.sol.as_ref().and_then(|s| s.lieu_interdit_a_la_survie(position.0, position.1, position.2, zone_annoncee)) {
                        let ouvertes = || crate::survie::zones::ZONES.iter().filter(|z| profil.zone_ouverte(z.n));
                        match ouvertes().find(|z| z.carte == position.0).or_else(|| ouvertes().next()) {
                            Some(zc) => {
                                envois_de_depart.push(crate::combat::message_systeme(&format!("[Survie] Ici, {raison}. La partie part de {}.", zc.nom)));
                                zone_choisie = Some(zc);
                            }
                            None => return format!("[Survie] Impossible ici : {raison} (aucune zone ouverte : .survie zone <n>)."),
                        }
                    }
                }
                // TSK-1427 : le joueur est teleporte au depart de la zone choisie, sur sa carte (changement
                // de carte compris) ; la fin de partie le ramenera a `origine`.
                if let Some(zc) = zone_choisie {
                    let (x, y, z) = zc.depart;
                    // TSK-1046 : le depart de la fiche, deplace hors des lieux habites et pose au sol (sol des
                    // WMO dans une instance, TSK-1427).
                    let (x, y, z) = match etat.peuplement.sol.as_ref().and_then(|s| s.depart_de_survie(zc.carte, zc.depart)) {
                        Some((x, y, h)) => (x, y, h + 0.5),
                        None => (x, y, etat.peuplement.sol.as_ref().and_then(|s| s.hauteur_pres(zc.carte, x, y, z)).map_or(z, |h| h + 0.5)),
                    };
                    position = (zc.carte, x, y, z);
                }
                let graine = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1);
                // TSK-1047 : les evenements de la zone du joueur (`QUEST3D_SURVIE_EVENEMENTS`, sinon le fichier livre).
                let evenements = match crate::survie::evenements::Evenements::charger() {
                    Ok(ev) => ev.pour_la_zone(v.social.zone),
                    Err(e) => return e,
                };
                let classe = archetype.map_or(perso.classe, |a| a.classe);
                // TSK-1046 : dans une zone choisie, les ennemis sont ceux de la zone (niveau de zone ~ 3 x sa
                // difficulte), pas ceux que le niveau du heros autoriserait (aucun a Tranchecolline au niveau 1).
                let niveau_des_ennemis = zone_choisie.map_or(v.niveau, |zc| v.niveau.max(crate::survie::zones::niveau_des_ennemis(zc)));
                // TSK-1427 : les creatures de la carte de la zone : celles du peuplement si c'est sa carte,
                // sinon celles que la base a pour cette carte ; sans aucune (base d'une seule zone),
                // les ennemis de remplacement sont ceux des environs du joueur.
                let carte_du_peuplement = etat.peuplement.creatures.first().map(|c| c.carte);
                let ailleurs = (position.0 != origine.0 && carte_du_peuplement != Some(position.0)).then(|| {
                    let mut p = crate::peuplement::Peuplement::vide();
                    p.creatures = etat.base.as_ref().map(|b| b.creatures_de_la_carte(position.0)).unwrap_or_default();
                    p.sol = etat.peuplement.sol.clone();
                    p.sorts = etat.peuplement.sorts.clone();
                    p
                });
                let peuplement_de_la_carte = ailleurs.as_ref().unwrap_or(&etat.peuplement);
                // TSK-1427 : dans une instance, l'aire praticable atteinte a pied depuis le depart.
                // TSK-1427 suite (base complete) : les ennemis communs sont les creatures de l'instance
                // posees dans cette aire (les boss de la zone restent cherches sur toute la carte).
                // TSK-1427 suite (« Oui contourner ») : et sa grille de navigation (chemins autour des murs).
                let (aire, grille) = match (zone_choisie.filter(|zc| zc.instance()), etat.peuplement.sol.as_ref()) {
                    (Some(_), Some(sol)) => sol.grille_de_jeu(position.0, (position.1, position.2, position.3), crate::survie::regles::Regles::default().rayon_aire).unzip(),
                    _ => (None, None),
                };
                let aire = aire.unwrap_or_default();
                let dans_l_aire = (!aire.is_empty()).then(|| crate::survie::session::creatures_dans_l_aire(&peuplement_de_la_carte.creatures, position.0, &aire)).filter(|c| !c.is_empty()).map(|creatures| {
                    let mut p = crate::peuplement::Peuplement::vide();
                    p.creatures = creatures;
                    p.sol = etat.peuplement.sol.clone();
                    p.sorts = etat.peuplement.sorts.clone();
                    p
                });
                let peuplement_de_partie = dans_l_aire.as_ref().unwrap_or(peuplement_de_la_carte);
                let secours = Some((&*etat.peuplement, origine.0, (origine.1, origine.2)));
                match crate::survie::session::PartieEnCours::lancer_avec_secours(peuplement_de_partie, secours, etat.base.as_deref(), guid, classe, niveau_des_ennemis, position, graine, evenements) {
                    Ok((mut partie, envois_de_partie)) => {
                        let mut envois = envois_de_partie;
                        partie.zone = zone_choisie.map(|zc| zc.n);
                        if let Some(zc) = zone_choisie {
                            // TSK-1157 Q3 : la difficulte croit de zone en zone (palier = rang de la zone).
                            partie.partie.zone.palier = crate::survie::zones::palier(zc);
                            let retenus = partie.prendre_les_boss_de_la_zone(peuplement_de_la_carte, zc.boss);
                            partie.charger_les_sorts_des_boss(etat.base.as_deref());
                            if !retenus.is_empty() {
                                envois.push(crate::combat::message_systeme(&format!("[Survie] Boss de la zone {} : {:?}.", zc.nom, retenus)));
                            }
                            // TSK-1427 : dans une instance, les apparitions se posent sur le sol praticable
                            // atteint a pied depuis le depart.
                            if !aire.is_empty() {
                                let n = dans_l_aire.as_ref().map_or(0, |p| p.creatures.len());
                                envois.push(crate::combat::message_systeme(&format!("[Survie] {} : {} points d'apparition sur le sol de l'instance ; {n} creature(s) de l'instance dans l'aire.", zc.nom, aire.len())));
                                partie.poser_l_aire(aire);
                                if let Some(g) = grille {
                                    partie.poser_la_grille(g);
                                }
                            }
                        }
                        partie.suivre_le_profil(chemin_du_profil);
                        if let Some(a) = archetype {
                            envois.push(partie.habiller(a, modele_de_race(perso.race, perso.genre)));
                        }
                        partie.archetype = archetype.map_or(0, |a| a.id);
                        envois.extend(partie.appliquer_l_equipement());
                        envois.push(partie.debut(partie.archetype));
                        // TSK-1157 Q1 : puis l'arbre du heros (Second souffle compte sur la vie equipee), apres
                        // `debut` qui remet l'interface a zero (la ligne `relances` doit la suivre).
                        envois.extend(partie.appliquer_l_arbre());
                        let teleporte = position != origine;
                        if teleporte {
                            partie.origine = Some((origine.0, origine.1, origine.2, origine.3, perso.orientation));
                            if let Some(zc) = zone_choisie {
                                envois_de_depart.push(crate::combat::message_systeme(&format!("[Survie] Teleportation vers {} (carte {}).", zc.nom, zc.carte)));
                            }
                            // La partie part apres l'arrivee : sur une autre carte, a l'accuse du client.
                            envois_de_depart.extend(teleporter_la_vue(&mut v, guid, position, 0.0, envois));
                        } else {
                            envois_de_depart.extend(envois);
                        }
                        v.survie = Some(Box::new(partie));
                        drop(v);
                        if teleporte {
                            placer_le_personnage(etat, guid, position, 0.0);
                        }
                        let _ = self.envoyer_tout(envois_de_depart);
                        "[Survie] C'est parti.".into()
                    }
                    Err(e) => e,
                }
            }
            // TSK-1190 : `.survie zone <n>` : la prochaine partie part de la zone n (TSK-1427 : 1 a 28, instances comprises).
            // TSK-1157 Q3 : refusee si elle n'est pas ouverte pour le compte ; aucun critere sur le heros.
            "zone" => {
                let profil = crate::survie::profil::Profil::charger(&chemin_du_profil);
                match crate::survie::zones::choisir(n.unwrap_or(0) as u32, &profil.zones_terminees) {
                    Ok(zc) => {
                        self.vue.lock().unwrap_or_else(|e| e.into_inner()).survie_zone = Some(zc.n);
                        format!("[Survie] Zone {} : {} (difficulte {}).", zc.n, zc.nom, zc.difficulte)
                    }
                    Err(e) => e,
                }
            }
            // TSK-1157 Q3 : zones ouvertes et finies du compte, pour le selecteur de zone du client.
            "zones" => {
                let profil = crate::survie::profil::Profil::charger(&chemin_du_profil);
                let _ = self.envoyer_tout(vec![crate::survie::session::PartieEnCours::ligne_des_zones(&profil)]);
                String::new()
            }
            "carte" => {
                let mut v = self.vue.lock().unwrap_or_else(|e| e.into_inner());
                let Some(p) = v.survie.as_mut() else { return "Aucune partie en cours.".into() };
                match n.and_then(|n| Some((n, p.choisir(n)?))) {
                    Some((n, fermer)) => {
                        drop(v);
                        let _ = self.envoyer_tout(vec![fermer]);
                        format!("[Survie] Carte {n} choisie.")
                    }
                    None => "Aucune carte a choisir sous ce numero.".into(),
                }
            }
            // TSK-1157 Q1 : Relance (noeud de l'arbre) : de nouvelles cartes, une fois par partie.
            "relance" | "relancer" => {
                let mut v = self.vue.lock().unwrap_or_else(|e| e.into_inner());
                let Some(p) = v.survie.as_mut() else { return "Aucune partie en cours.".into() };
                match p.relancer() {
                    Some(envois) => {
                        drop(v);
                        let _ = self.envoyer_tout(envois);
                        "[Survie] Cartes relancees.".into()
                    }
                    None => "[Survie] Aucune relance disponible (noeud Relance de l'arbre, une par partie, pendant un choix de cartes).".into(),
                }
            }
            // TSK-1157 Q1 : `.survie arbre <archetype>` : l'arbre du heros (solde, noeuds) pour l'interface.
            "arbre" => {
                let Some(a) = n.and_then(|a| crate::survie::archetypes::archetype(a as u32)) else { return "Usage : .survie arbre <archetype>".into() };
                let profil = crate::survie::profil::Profil::charger(&chemin_du_profil);
                let pa = profil.archetypes.get(&a.id).cloned().unwrap_or_default();
                let _ = self.envoyer_tout(vec![crate::combat::message_systeme(&crate::survie::interface::ecrire(&crate::survie::interface::ligne_d_arbre(a.id, &pa)))]);
                String::new()
            }
            // TSK-1157 Q1 : `.survie bonus <archetype> <noeud>` achete un noeud de l'arbre (codes m0, e0, a0..,
            // h1 h2 h3) ; `.survie rembourser <archetype>` rend tous les eclats depenses, entre les parties.
            "bonus" | "rembourser" => {
                let Some(a) = n.and_then(|a| crate::survie::archetypes::archetype(a as u32)) else { return format!("Usage : .survie {sous} <archetype>{}", if sous == "bonus" { " <noeud>" } else { "" }) };
                let en_partie = self.vue.lock().unwrap_or_else(|e| e.into_inner()).survie.is_some();
                let mut profil = crate::survie::profil::Profil::charger(&chemin_du_profil);
                let branches = crate::survie::arbre::sorts_des_branches(&crate::survie::session::modele_de_classe(a.classe)).len();
                let pa = profil.archetypes.entry(a.id).or_default();
                let reponse = if sous == "bonus" {
                    let Some(noeud) = reste.split_whitespace().nth(1).and_then(crate::survie::arbre::Noeud::lire) else {
                        return "Usage : .survie bonus <archetype> <noeud> (m0.. maitrise, e0.. eveil, a0.. apogee, h1 choix, h2 relance, h3 second souffle)".into();
                    };
                    match pa.acheter(noeud, branches) {
                        Ok(solde) => format!("[Survie] {} acquis ({} eclats) ; reste {solde}.{}", noeud.nom(), noeud.cout(), if en_partie { " Effet a la prochaine partie." } else { "" }),
                        Err(e) => return format!("[Survie] {e}"),
                    }
                } else {
                    if en_partie {
                        return "[Survie] Le remboursement se fait entre les parties.".into();
                    }
                    format!("[Survie] Arbre rembourse : {} eclats rendus.", pa.rembourser())
                };
                let ligne = crate::survie::interface::ligne_d_arbre(a.id, pa);
                if let Err(e) = profil.enregistrer(&chemin_du_profil) {
                    return format!("[Survie] Profil non enregistre : {e}");
                }
                let _ = self.envoyer_tout(vec![crate::combat::message_systeme(&crate::survie::interface::ecrire(&ligne))]);
                reponse
            }
            "stop" | "arreter" => {
                let mut v = self.vue.lock().unwrap_or_else(|e| e.into_inner());
                let Some(mut p) = v.survie.take() else { return "Aucune partie en cours.".into() };
                let mut envois = p.abandonner();
                envois.push(retour_de_la_vie(guid, &v.combat));
                // TSK-1427 : retour au point d'origine si la partie avait teleporte le joueur.
                let (envois, placement) = finir_la_partie(&mut v, guid, p.origine, envois);
                drop(v);
                if let Some((vers, o)) = placement {
                    placer_le_personnage(etat, guid, vers, o);
                }
                let _ = self.envoyer_tout(envois);
                "[Survie] Partie arretee.".into()
            }
            // TSK-1188 : banc des sorts (heros invulnerable, cartes choisies seules), bascule.
            "banc" => {
                let mut v = self.vue.lock().unwrap_or_else(|e| e.into_inner());
                let Some(p) = v.survie.as_mut() else { return "Aucune partie en cours.".into() };
                p.partie.banc = !p.partie.banc;
                format!("[Survie] Banc des sorts {}.", if p.partie.banc { "actif : heros invulnerable, cartes choisies seules" } else { "coupe" })
            }
            // TSK-1043 : charge de mesure de performance.
            "charge" => {
                let mut v = self.vue.lock().unwrap_or_else(|e| e.into_inner());
                let Some(p) = v.survie.as_mut() else { return "Aucune partie en cours.".into() };
                match n {
                    Some(n) if (1..=2000).contains(&n) => {
                        p.charge(n as u32);
                        format!("[Survie] Charge : {n} ennemis.")
                    }
                    _ => "Usage : .survie charge <1 a 2000>".into(),
                }
            }
            "evenement" => {
                let mut v = self.vue.lock().unwrap_or_else(|e| e.into_inner());
                let Some(p) = v.survie.as_mut() else { return "Aucune partie en cours.".into() };
                match p.ajouter_evenement(&etat.peuplement, reste) {
                    Ok(resume) => format!("[Survie] Evenement ajoute : {resume}."),
                    Err(e) => e,
                }
            }
            // TSK-1157 : profil, reserve, objets de la partie et catalogue, pour la page des objets.
            "objets" => {
                let profil = crate::survie::profil::Profil::charger(&chemin_du_profil);
                let v = self.vue.lock().unwrap_or_else(|e| e.into_inner());
                let envois = crate::survie::session::PartieEnCours::lignes_d_objets(v.survie.as_ref().map(|p| &p.partie), &profil, n.map(|n| n as u32));
                drop(v);
                let _ = self.envoyer_tout(envois);
                String::new()
            }
            // TSK-1446 C01 : l'armurerie ouverte met la partie en pause ; sa fermeture la reprend.
            "pause" | "reprendre" => {
                let mut v = self.vue.lock().unwrap_or_else(|e| e.into_inner());
                let Some(p) = v.survie.as_mut() else { return "Aucune partie en cours.".into() };
                p.pause = sous == "pause";
                if p.pause { "[Survie] Pause." } else { "[Survie] Reprise." }.into()
            }
            // TSK-1189 C04 : `.survie equiper <archetype> <n>` (n-ieme objet du coffre), `.survie retirer
            // <archetype> <n>` (n-ieme objet equipe). TSK-1446 C04 : en partie aussi, pour le heros joue, dont
            // les caracteristiques sont recalculees aussitot.
            "equiper" | "retirer" => {
                let i = reste.split_whitespace().nth(1).and_then(|m| m.parse::<usize>().ok());
                let (Some(a), Some(i)) = (n, i) else { return format!("Usage : .survie {sous} <archetype> <n>") };
                let joue = self.vue.lock().unwrap_or_else(|e| e.into_inner()).survie.as_ref().map(|p| p.archetype);
                if joue.is_some_and(|j| j != a as u32) {
                    return "[Survie] En partie, seul l'equipement du heros joue se change.".into();
                }
                let mut profil = crate::survie::profil::Profil::charger(&chemin_du_profil);
                let pa = profil.archetypes.entry(a as u32).or_default();
                let avant = pa.equipe.clone();
                let r = if sous == "equiper" { pa.equiper(i) } else { pa.retirer(i) }.map(|o| format!("{:?}", o.emplacement));
                let apres = pa.equipe.clone();
                match r {
                    Ok(emplacement) => {
                        if let Err(e) = profil.enregistrer(&chemin_du_profil) {
                            return format!("[Survie] Profil non enregistre : {e}");
                        }
                        let envois = self.vue.lock().unwrap_or_else(|e| e.into_inner()).survie.as_mut().map(|p| p.reequiper(&avant, &apres));
                        if let Some(envois) = envois {
                            let _ = self.envoyer_tout(envois);
                        }
                        format!("[Survie] {} : {emplacement}.", if sous == "equiper" { "Equipe" } else { "Retire" })
                    }
                    Err(e) => format!("[Survie] {e}"),
                }
            }
            _ => "Usage : .survie [archetype <n> | zone <n> | stop | carte <n> | relance | objets [archetype] | equiper <a> <n> | retirer <a> <n> | pause | reprendre | arbre <a> | bonus <a> <noeud> | rembourser <a> | banc | charge <n> | evenement <json>]".into(),
        }
    }

    fn envoyer_tout(&mut self, envois: Vec<quetes::Envoi>) -> std::io::Result<()> {
        for (opcode, corps) in envois {
            self.envoyer(opcode, &corps)?;
        }
        Ok(())
    }

    /// Copie du personnage en jeu.
    fn personnage(&self, etat: &EtatDuMonde) -> Option<crate::personnages::Personnage> {
        let guid = self.joueur?;
        etat.personnages.lock().unwrap_or_else(|e| e.into_inner()).par_guid(guid).cloned()
    }

    /// Modifie le personnage en jeu sous verrou, sauvegarde, puis envoie les paquets produits.
    fn modifier_le_personnage(
        &mut self,
        etat: &EtatDuMonde,
        action: impl FnOnce(&mut crate::personnages::Personnage) -> Vec<quetes::Envoi>,
    ) -> std::io::Result<()> {
        let Some(guid) = self.joueur else { return Ok(()) };
        let envois = {
            let mut personnages = etat.personnages.lock().unwrap_or_else(|e| e.into_inner());
            let Some(perso) = personnages.par_guid_mut(guid) else { return Ok(()) };
            let envois = action(perso);
            if !envois.is_empty() {
                let _ = personnages.sauver();
            }
            envois
        };
        for (opcode, corps) in envois {
            self.envoyer(opcode, &corps)?;
        }
        Ok(())
    }

    /// Dialogue avec une creature : son menu (ou le sous-menu demande) avec ses quetes, sinon la
    /// seule liste de quetes, sinon rien a dire.
    fn dialoguer(&mut self, etat: &EtatDuMonde, guid: u64, sous_menu: Option<u32>) -> std::io::Result<()> {
        let (Some(base), Some(perso), Some(c)) = (etat.base.as_ref(), self.personnage(etat), etat.peuplement.creature(guid)) else {
            return self.envoyer(opcodes::SMSG_GOSSIP_COMPLETE, &[]);
        };
        let offre = quetes::offre_de(base, c.entree, &perso);
        let menu = sous_menu.unwrap_or(c.menu);
        if menu != 0 {
            if let Some((opcode, corps)) = quetes::paquet_de_menu(base, guid, menu, &offre) {
                return self.envoyer(opcode, &corps);
            }
        }
        if offre.proposees.is_empty() && offre.a_rendre.is_empty() && offre.en_cours.is_empty() {
            return self.envoyer(opcodes::SMSG_GOSSIP_COMPLETE, &[]);
        }
        let (opcode, corps) = quetes::paquet_de_liste(guid, &offre);
        self.envoyer(opcode, &corps)
    }

    fn envoyer_les_horodatages_du_compte(&mut self) -> std::io::Result<()> {
        let mut p = Packet::new(0);
        p.write_u32(horodatage());
        p.write_u8(1);
        p.write_u32(0x15); // masque des donnees globales
        for _ in 0..3 {
            p.write_u32(0);
        }
        self.envoyer(opcodes::SMSG_ACCOUNT_DATA_TIMES, &p.data)
    }

    fn entrer_en_jeu(&mut self, etat: &EtatDuMonde, guid: u64) -> std::io::Result<()> {
        let personnage = etat.personnages.lock().unwrap_or_else(|e| e.into_inner()).par_guid(guid).cloned();
        let Some(perso) = personnage else {
            return self.envoyer(opcodes::SMSG_CHARACTER_LOGIN_FAILED, &[CHAR_LOGIN_NO_CHARACTER]);
        };
        self.joueur = Some(guid);

        let mut p = Packet::new(0);
        p.write_u32(perso.carte);
        p.write_f32(perso.x);
        p.write_f32(perso.y);
        p.write_f32(perso.z);
        p.write_f32(perso.orientation);
        self.envoyer(opcodes::SMSG_LOGIN_VERIFY_WORLD, &p.data)?;

        self.envoyer_les_horodatages_du_compte()?;
        // TSK-993 : tutoriels vus du personnage, message du jour, fonctions, version du cache.
        let tutoriels = quest3d_net::world::systeme::build_tutorial_flags(&perso.tutoriels);
        self.envoyer(SMSG_TUTORIAL_FLAGS, &tutoriels.data)?;
        let motd = quest3d_net::world::systeme::build_motd(&["Bienvenue sur Quest3D, serveur local.", "Les bots repondent aux invitations, aux echanges et aux tickets."]);
        self.envoyer(motd.opcode, &motd.data)?;
        let fonctions = quest3d_net::world::systeme::build_feature_system_status(2, false);
        self.envoyer(fonctions.opcode, &fonctions.data)?;
        let cache = quest3d_net::world::systeme::build_clientcache_version(12340);
        self.envoyer(cache.opcode, &cache.data)?;

        let mut p = Packet::new(0);
        p.write_u32(heure_condensee());
        p.write_f32(1.0 / 60.0);
        p.write_u32(0);
        self.envoyer(opcodes::SMSG_LOGIN_SETTIMESPEED, &p.data)?;

        let corps = bloc_de_creation_du_joueur(&perso);
        self.envoyer(opcodes::SMSG_UPDATE_OBJECT, &corps)?;
        self.envoyer(opcodes::SMSG_TIME_SYNC_REQ, &0u32.to_le_bytes())?;
        // TSK-990 : les joueurs deja en jeu apparaissent au nouveau, qui apparait aux autres.
        {
            let autres = etat.joueurs_en_ligne();
            let personnages = etat.personnages.lock().unwrap_or_else(|e| e.into_inner());
            let autres: Vec<_> = autres.iter().filter(|g| **g != guid).filter_map(|g| personnages.par_guid(*g).cloned()).collect();
            drop(personnages);
            if !autres.is_empty() {
                let mut p = Packet::new(0);
                p.write_u32(autres.len() as u32);
                for autre in &autres {
                    ecrire_le_joueur(&mut p, autre, false);
                }
                self.envoyer(opcodes::SMSG_UPDATE_OBJECT, &p.data)?;
                // TSK-992 : leurs familiers aussi.
                let vues: Vec<(u64, Arc<Mutex<Vue>>)> = {
                    let s = etat.sessions.lock().unwrap_or_else(|e| e.into_inner());
                    autres.iter().filter_map(|a| s.get(&a.guid).map(|se| (a.guid, se.vue.clone()))).collect()
                };
                for (maitre, vue) in vues {
                    let bloc = vue.lock().unwrap_or_else(|e| e.into_inner()).familier.as_ref().map(|f| f.bloc_de_creation(maitre));
                    if let Some(bloc) = bloc {
                        self.envoyer(opcodes::SMSG_UPDATE_OBJECT, &bloc)?;
                    }
                }
            }
            let mut p = Packet::new(0);
            p.write_u32(1);
            ecrire_le_joueur(&mut p, &perso, false);
            diffuser_brut(etat, Some(guid), opcodes::SMSG_UPDATE_OBJECT, &p.data);
            etat.sessions.lock().unwrap_or_else(|e| e.into_inner()).insert(guid, SessionEnLigne { ecrivain: self.ecrivain.clone(), vue: self.vue.clone() });
        }
        if etat.bots > 0 {
            let bots = Bots::autour_de_sur(etat.bots, &perso, Instant::now(), etat.peuplement.sol.clone());
            let mut p = Packet::new(0);
            p.write_u32(bots.liste.len() as u32);
            for bot in &bots.liste {
                ecrire_le_joueur(&mut p, &bot.perso, false);
            }
            self.envoyer(opcodes::SMSG_UPDATE_OBJECT, &p.data)?;
            self.vue.lock().unwrap_or_else(|e| e.into_inner()).bots = bots;
        }
        let a_l_entree = {
            let mut vue = self.vue.lock().unwrap_or_else(|e| e.into_inner());
            vue.social = Social::new();
            vue.social.a_l_entree(&perso)
        };
        self.envoyer_tout(a_l_entree)?;
        // TSK-992 : le chasseur entre avec son loup, que les autres voient aussi.
        if let Some(familier) = Familier::pour(&perso) {
            diffuser_brut(etat, Some(guid), opcodes::SMSG_UPDATE_OBJECT, &familier.bloc_de_creation(guid));
            self.envoyer_tout(familier.a_l_entree(guid))?;
            self.vue.lock().unwrap_or_else(|e| e.into_inner()).familier = Some(familier);
        }

        {
            let mut vue = self.vue.lock().unwrap_or_else(|e| e.into_inner());
            vue.joueur = Some((perso.carte, perso.x, perso.y, perso.z));
            vue.niveau = perso.niveau;
            vue.combat = Combat::partage(crate::personnages::vie_du_joueur(perso.niveau), etat.creatures.clone());
            vue.combat.classe_du_joueur = perso.classe;
            vue.derniere_position = None;
        }
        rafraichir_la_vue(&self.vue, &self.ecrivain, &etat.peuplement, &etat.simulation, &etat.etats_d_objets)?;
        let (vue, ecrivain, etat_partage) = (self.vue.clone(), self.ecrivain.clone(), self.etat_partage.clone());
        std::thread::spawn(move || simuler(vue, ecrivain, etat_partage, guid));
        Ok(())
    }

    fn sauver(&self, etat: &EtatDuMonde) {
        if let Some(joueur) = self.joueur {
            // TSK-1427 : une deconnexion pendant une partie qui avait teleporte le joueur l'arrete (profil
            // clos) et le personnage est sauve a son point d'origine, pas dans la zone de la partie.
            let origine = {
                let mut v = self.vue.lock().unwrap_or_else(|e| e.into_inner());
                let origine = v.survie.as_ref().and_then(|p| p.origine);
                if origine.is_some() {
                    if let Some(mut p) = v.survie.take() {
                        p.arreter();
                    }
                    v.transfert = None;
                }
                origine
            };
            if let Some((c, x, y, z, o)) = origine {
                placer_le_personnage(etat, joueur, (c, x, y, z), o);
            }
            let _ = etat.personnages.lock().unwrap_or_else(|e| e.into_inner()).sauver();
        }
    }
}

/// Recalcule ce que le joueur voit : nouvelles entites (blocs CREATE par paquets de
/// `BLOCS_PAR_PAQUET`), entites sorties (OUT_OF_RANGE). Sans effet si le joueur n'a pas bouge de
/// `PAS_DE_VISIBILITE` depuis le dernier calcul.
fn rafraichir_la_vue(vue: &Arc<Mutex<Vue>>, ecrivain: &Arc<Mutex<Ecrivain>>, peuplement: &Peuplement, simulation: &Arc<Mutex<Simulation>>, etats_d_objets: &Mutex<HashMap<u64, u8>>) -> std::io::Result<()> {
    let mut vue = vue.lock().unwrap_or_else(|e| e.into_inner());
    // TSK-1427 : rien a montrer tant que le client n'a pas fini de changer de carte.
    if vue.transfert.is_some() {
        return Ok(());
    }
    let Some((carte, x, y, _z)) = vue.joueur else { return Ok(()) };
    if let Some((dx, dy)) = vue.derniere_position {
        if ((x - dx).powi(2) + (y - dy).powi(2)).sqrt() < PAS_DE_VISIBILITE {
            return Ok(());
        }
    }
    vue.derniere_position = Some((x, y));
    let maintenant = Instant::now();
    let portee = DISTANCE_DE_VUE * DISTANCE_DE_VUE;

    let mut sortis = Vec::new();
    let mut paquet = Packet::new(0);
    let mut blocs = 0u32;
    let mut paquets: Vec<(u32, Vec<u8>)> = Vec::new();

    let mut creatures_proches = HashSet::new();
    // TSK-990 : la simulation est celle du monde ; une creature suivie par une session l'est pour
    // toutes (une sortie de vue ne l'arrete pas).
    let mut simulation = simulation.lock().unwrap_or_else(|e| e.into_inner());
    for c in peuplement.creatures.iter().filter(|c| c.carte == carte) {
        let (cx, cy, cz) = simulation.position_de(c);
        if (cx - x).powi(2) + (cy - y).powi(2) > portee {
            continue;
        }
        let guid = peuplement::guid_de_creature(c);
        creatures_proches.insert(guid);
        if vue.creatures_vues.insert(guid) {
            simulation.suivre(c, maintenant);
            let vie = vue.combat.vie_de(guid);
            peuplement::ecrire_la_creature(&mut paquet, c, (cx, cy, cz, c.orientation), vie);
            blocs += 1;
            if blocs as usize == BLOCS_PAR_PAQUET {
                paquets.push((blocs, std::mem::replace(&mut paquet, Packet::new(0)).data));
                blocs = 0;
            }
        }
    }
    let mut objets_proches = HashSet::new();
    for o in peuplement.objets.iter().filter(|o| o.carte == carte) {
        if (o.x - x).powi(2) + (o.y - y).powi(2) > portee {
            continue;
        }
        let guid = peuplement::guid_d_objet(o);
        objets_proches.insert(guid);
        if vue.objets_vus.insert(guid) {
            // TSK-989 suite : un objet bascule revient dans la vue dans son etat courant.
            let etat_courant = etats_d_objets.lock().unwrap_or_else(|e| e.into_inner()).get(&guid).copied().unwrap_or(o.etat);
            peuplement::ecrire_l_objet(&mut paquet, o, etat_courant);
            blocs += 1;
            if blocs as usize == BLOCS_PAR_PAQUET {
                paquets.push((blocs, std::mem::replace(&mut paquet, Packet::new(0)).data));
                blocs = 0;
            }
        }
    }
    if blocs > 0 {
        paquets.push((blocs, paquet.data));
    }
    for guid in vue.creatures_vues.iter().filter(|g| !creatures_proches.contains(g)) {
        sortis.push(*guid);
    }
    for guid in vue.objets_vus.iter().filter(|g| !objets_proches.contains(g)) {
        sortis.push(*guid);
    }
    drop(simulation);
    for guid in &sortis {
        vue.creatures_vues.remove(guid);
        vue.objets_vus.remove(guid);
    }
    drop(vue);

    let mut ecrivain = ecrivain.lock().unwrap_or_else(|e| e.into_inner());
    if !sortis.is_empty() {
        ecrivain.envoyer(opcodes::SMSG_UPDATE_OBJECT, &peuplement::paquet_hors_de_portee(&sortis))?;
    }
    for (nombre, corps) in paquets {
        let mut complet = Vec::with_capacity(corps.len() + 4);
        complet.extend_from_slice(&nombre.to_le_bytes());
        complet.extend_from_slice(&corps);
        ecrivain.envoyer(opcodes::SMSG_UPDATE_OBJECT, &complet)?;
    }
    Ok(())
}

/// TSK-1044 C02 : a la fin d'une partie de survie, le joueur retrouve la vie du monde.
fn retour_de_la_vie(joueur: u64, combat: &Combat) -> quetes::Envoi {
    let mut champs = Champs::nouveau();
    champs.poser(UNIT_FIELD_HEALTH, combat.vie_du_joueur);
    champs.poser(UNIT_FIELD_MAXHEALTH, combat.vie_max_du_joueur);
    (opcodes::SMSG_UPDATE_OBJECT, peuplement::paquet_de_valeurs(joueur, &champs))
}

/// TSK-1427 : teleporte le joueur de la session (vue deja verrouillee) vers `vers` (carte, x, y, z) et
/// rend les paquets a envoyer tout de suite. Meme carte : `MSG_MOVE_TELEPORT_ACK` puis `apres`. Autre
/// carte : `SMSG_TRANSFER_PENDING` et `SMSG_NEW_WORLD` ; le client oublie tout ce qu'il voyait, la vue
/// aussi, et `apres` attend l'accuse `MSG_MOVE_WORLDPORT_ACK`. Le personnage est a placer par l'appelant
/// (`placer_le_personnage`), hors du verrou de la vue.
fn teleporter_la_vue(v: &mut Vue, joueur: u64, vers: (u32, f32, f32, f32), orientation: f32, apres: Vec<quetes::Envoi>) -> Vec<quetes::Envoi> {
    let depuis = v.joueur.map_or(vers.0, |p| p.0);
    v.combat.teleportations = v.combat.teleportations.wrapping_add(1);
    let mut envois = jr::paquets_de_teleportation_vers(joueur, v.combat.teleportations, depuis, vers, orientation);
    v.joueur = Some(vers);
    v.derniere_position = None;
    if depuis == vers.0 {
        envois.extend(apres);
    } else {
        v.creatures_vues.clear();
        v.objets_vus.clear();
        v.transfert = Some(apres);
    }
    envois
}

/// TSK-1427 : un placement du personnage : (carte, x, y, z) et orientation.
type Placement = ((u32, f32, f32, f32), f32);

/// TSK-1427 : le personnage suit la teleportation (carte comprise) : les mouvements du client portent sa
/// carte, et la sauvegarde sa position.
fn placer_le_personnage(etat: &EtatDuMonde, joueur: u64, vers: (u32, f32, f32, f32), orientation: f32) {
    let mut personnages = etat.personnages.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(p) = personnages.par_guid_mut(joueur) {
        (p.carte, p.x, p.y, p.z, p.orientation) = (vers.0, vers.1, vers.2, vers.3, orientation);
    }
}

/// TSK-1427 : le joueur joue une partie de survie sur une autre carte que celle de son origine (ou
/// sont ses bots et son familier).
fn loin_des_compagnons(v: &Vue) -> bool {
    match (v.survie.as_ref().and_then(|p| p.origine), v.joueur) {
        (Some(o), Some(j)) => o.0 != j.0,
        _ => false,
    }
}

/// TSK-1427 : de retour sur la carte de ses bots et de son familier, le client les revoit (il les a
/// oublies en changeant de carte).
fn recreer_les_compagnons(v: &Vue, joueur: u64) -> Vec<quetes::Envoi> {
    let mut envois = Vec::new();
    if !v.bots.liste.is_empty() {
        let mut p = Packet::new(0);
        p.write_u32(v.bots.liste.len() as u32);
        for bot in &v.bots.liste {
            let mut perso = bot.perso.clone();
            (perso.x, perso.y, perso.z) = bot.position;
            ecrire_le_joueur(&mut p, &perso, false);
        }
        envois.push((opcodes::SMSG_UPDATE_OBJECT, p.data));
    }
    if let Some(f) = v.familier.as_ref() {
        envois.push((opcodes::SMSG_UPDATE_OBJECT, f.bloc_de_creation(joueur)));
    }
    envois
}

/// TSK-1427 : fin d'une partie de survie (victoire, defaite, abandon) : `envois` (fin de partie, vie du
/// monde) puis, si la partie avait teleporte le joueur, le retour a son origine. Sur un changement de
/// carte, les mises a jour d'objets attendent l'accuse du client (il vide sa file en changeant de carte),
/// avec ses bots et son familier. Rend les paquets et le placement du personnage a faire hors du verrou.
fn finir_la_partie(v: &mut Vue, joueur: u64, origine: Option<(u32, f32, f32, f32, f32)>, envois: Vec<quetes::Envoi>) -> (Vec<quetes::Envoi>, Option<Placement>) {
    let Some((carte, x, y, z, o)) = origine else { return (envois, None) };
    let vers = (carte, x, y, z);
    if v.joueur.map(|p| p.0) == Some(carte) {
        let mut tout = envois;
        tout.extend(teleporter_la_vue(v, joueur, vers, o, Vec::new()));
        return (tout, Some((vers, o)));
    }
    let (objets, autres): (Vec<_>, Vec<_>) = envois.into_iter().partition(|(op, _)| *op == opcodes::SMSG_UPDATE_OBJECT);
    let mut tout = autres;
    tout.extend(teleporter_la_vue(v, joueur, vers, o, objets));
    // Les compagnons sont sur la carte d'origine : recrees apres l'accuse (la vue est deja sur `vers`).
    let compagnons = recreer_les_compagnons(v, joueur);
    if let Some(apres) = v.transfert.as_mut() {
        apres.extend(compagnons);
    }
    (tout, Some((vers, o)))
}

/// Thread de simulation d'une session : vue recalculee quand le joueur bouge, mobiles avances,
/// combat joue, victoires creditees (experience, quetes), cadavres reapparus.
fn simuler(vue: Arc<Mutex<Vue>>, ecrivain: Arc<Mutex<Ecrivain>>, etat: Arc<EtatDuMonde>, joueur: u64) {
    let peuplement = etat.peuplement.clone();
    loop {
        std::thread::sleep(CADENCE_DE_SIMULATION);
        if etat.arret.load(Ordering::SeqCst) {
            return;
        }
        {
            let v = vue.lock().unwrap_or_else(|e| e.into_inner());
            if v.terminee {
                return;
            }
            if v.joueur.is_none() {
                continue;
            }
        }
        if rafraichir_la_vue(&vue, &ecrivain, &peuplement, &etat.simulation, &etat.etats_d_objets).is_err() {
            return;
        }
        let maintenant = Instant::now();
        // TSK-990 : les mobiles avancent dans `simuler_le_monde`, une fois pour tout le monde.

        // Bots et reponses sociales differees ; TSK-992 : le familier suit son maitre (vu de tous).
        let envois_des_bots = {
            let mut v = vue.lock().unwrap_or_else(|e| e.into_inner());
            // TSK-1427 : les bots et le familier restent sur la carte d'origine pendant une partie ailleurs.
            let ailleurs = loin_des_compagnons(&v);
            let mut envois = match v.joueur {
                Some((_, x, y, z)) if !ailleurs => v.bots.avancer((x, y, z), maintenant, CADENCE_DE_SIMULATION),
                _ => Vec::new(),
            };
            envois.extend(v.social.a_envoyer(maintenant));
            // TSK-995 suite 3 : la ligne a l'eau et la decrue de l'ivresse.
            if let Some(p) = v.peche.as_mut() {
                let (e, finie) = p.avancer(maintenant);
                if finie {
                    v.peche = None;
                }
                if !e.is_empty() {
                    diffuser(&etat, Some(joueur), &e);
                    envois.extend(e);
                }
            }
            envois.extend(v.ivresse.avancer(joueur, maintenant));
            let suivi = match (v.joueur, v.familier.as_mut()) {
                (Some((_, x, y, z)), Some(f)) if !ailleurs => f.suivre((x, y, z), maintenant),
                _ => None,
            };
            drop(v);
            if let Some(envoi) = suivi {
                diffuser(&etat, Some(joueur), std::slice::from_ref(&envoi));
                envois.push(envoi);
            }
            envois
        };
        if !envois_des_bots.is_empty() {
            let mut e = ecrivain.lock().unwrap_or_else(|e| e.into_inner());
            for (opcode, corps) in envois_des_bots {
                if e.envoyer(opcode, &corps).is_err() {
                    return;
                }
            }
        }

        // TSK-1044 C02 : la partie de survie avance au rythme de la session.
        // TSK-1427 : rien pendant un changement de carte ; a la fin, retour au point d'origine.
        let (envois_de_survie, placement) = {
            let mut v = vue.lock().unwrap_or_else(|e| e.into_inner());
            let transfert = v.transfert.is_some();
            match (v.joueur, v.survie.as_mut()) {
                (Some((_, x, y, _)), Some(p)) if !transfert => {
                    let (mut envois, finie) = p.pas((x, y), CADENCE_DE_SIMULATION.as_secs_f32());
                    if finie {
                        let origine = p.origine;
                        v.survie = None;
                        envois.push(retour_de_la_vie(joueur, &v.combat));
                        finir_la_partie(&mut v, joueur, origine, envois)
                    } else {
                        (envois, None)
                    }
                }
                _ => (Vec::new(), None),
            }
        };
        if let Some((vers, o)) = placement {
            placer_le_personnage(&etat, joueur, vers, o);
        }
        if !envois_de_survie.is_empty() {
            let mut e = ecrivain.lock().unwrap_or_else(|e| e.into_inner());
            for (opcode, corps) in envois_de_survie {
                if e.envoyer(opcode, &corps).is_err() {
                    return;
                }
            }
        }

        // Combat.
        let (envois, victoires, reapparitions) = {
            let mut v = vue.lock().unwrap_or_else(|e| e.into_inner());
            let Some((_, x, y, z)) = v.joueur else { continue };
            let niveau = v.niveau;
            let mut simulation = etat.simulation.lock().unwrap_or_else(|e| e.into_inner());
            let (mut envois, mut victoires, reapparitions) = v.combat.avancer(joueur, niveau, (x, y, z), &peuplement, &mut simulation, maintenant);
            // TSK-992 suite : le familier court vers sa cible et la mord ; les autres clients voient tout.
            let Vue { combat, familier, .. } = &mut *v;
            if let Some(f) = familier.as_mut() {
                let (e, vi) = combat.coup_du_familier(joueur, f, &peuplement, &mut simulation, maintenant);
                if !e.is_empty() {
                    diffuser(&etat, Some(joueur), &e);
                }
                envois.extend(e);
                victoires.extend(vi);
            }
            (envois, victoires, reapparitions)
        };
        // TSK-994 suite 3 : a la mort, l'equipement s'use.
        let vient_de_mourir = {
            let mut v = vue.lock().unwrap_or_else(|e| e.into_inner());
            let mort = v.combat.mort_du_joueur.is_some();
            let transition = mort && !v.etait_mort;
            v.etait_mort = mort;
            transition
        };
        if vient_de_mourir {
            let usure = {
                let mut personnages = etat.personnages.lock().unwrap_or_else(|e| e.into_inner());
                let usure = personnages.par_guid_mut(joueur).map(|p| objets::user_a_la_mort(p, &peuplement.butins.gabarits)).unwrap_or_default();
                if !usure.is_empty() {
                    let _ = personnages.sauver();
                }
                usure
            };
            let mut e = ecrivain.lock().unwrap_or_else(|e| e.into_inner());
            for (opcode, corps) in usure {
                if e.envoyer(opcode, &corps).is_err() {
                    return;
                }
            }
        }
        if !reapparitions.is_empty() {
            {
                let mut simulation = etat.simulation.lock().unwrap_or_else(|e| e.into_inner());
                for guid in &reapparitions {
                    simulation.oublier(*guid);
                }
            }
            // TSK-990 : chaque session qui voyait le cadavre le retire, la creature reapparait.
            #[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
            let sessions: Vec<(u64, Arc<Mutex<Vue>>, Arc<Mutex<Ecrivain>>)> = {
                let s = etat.sessions.lock().unwrap_or_else(|e| e.into_inner());
                s.iter().map(|(g, se)| (*g, se.vue.clone(), se.ecrivain.clone())).collect()
            };
            let moi_aussi = sessions.iter().any(|(g, _, _)| *g == joueur);
            let hors = peuplement::paquet_hors_de_portee(&reapparitions);
            for (_, autre_vue, autre_ecrivain) in &sessions {
                let mut v = autre_vue.lock().unwrap_or_else(|e| e.into_inner());
                for guid in &reapparitions {
                    v.creatures_vues.remove(guid);
                }
                v.derniere_position = None;
                drop(v);
                let _ = autre_ecrivain.lock().unwrap_or_else(|e| e.into_inner()).envoyer(opcodes::SMSG_UPDATE_OBJECT, &hors);
            }
            if !moi_aussi {
                let mut v = vue.lock().unwrap_or_else(|e| e.into_inner());
                for guid in &reapparitions {
                    v.creatures_vues.remove(guid);
                }
                v.derniere_position = None;
                drop(v);
                if ecrivain.lock().unwrap_or_else(|e| e.into_inner()).envoyer(opcodes::SMSG_UPDATE_OBJECT, &hors).is_err() {
                    return;
                }
            }
        }
        // TSK-990 : coups, sorts, poursuites et morts sont visibles des autres sessions.
        diffuser(&etat, Some(joueur), &envois);
        let mut envois = envois;
        for victoire in victoires {
            let quetes_du_journal: Vec<_> = {
                let personnages = etat.personnages.lock().unwrap_or_else(|e| e.into_inner());
                match (personnages.par_guid(joueur), etat.base.as_ref()) {
                    (Some(perso), Some(base)) => perso.quetes.iter().filter_map(|q| base.quete(q.id)).collect(),
                    _ => Vec::new(),
                }
            };
            let mut personnages = etat.personnages.lock().unwrap_or_else(|e| e.into_inner());
            let Some(perso) = personnages.par_guid_mut(joueur) else { continue };
            envois.extend(quetes::noter_une_cible(perso, &quetes_du_journal, victoire.entree, victoire.guid));
            let xp = crate::combat::xp_de_la_victoire(perso.niveau, victoire.niveau);
            if xp > 0 {
                let niveaux = perso.gagner_de_l_xp(xp);
                envois.push(crate::combat::paquet_d_xp_de_combat(victoire.guid, xp));
                for niveau in &niveaux {
                    envois.push(quetes::paquet_de_montee(*niveau));
                }
                envois.push((opcodes::SMSG_UPDATE_OBJECT, peuplement::paquet_de_valeurs(joueur, &quetes::champs_de_progression(perso, &niveaux))));
                if !niveaux.is_empty() {
                    let niveau = perso.niveau;
                    let mut v = vue.lock().unwrap_or_else(|e| e.into_inner());
                    v.niveau = niveau;
                    v.combat.soigner(crate::personnages::vie_du_joueur(niveau));
                    envois.extend(v.social.apres_montee(perso));
                }
            }
            let _ = personnages.sauver();
        }
        if envois.is_empty() {
            continue;
        }
        let mut e = ecrivain.lock().unwrap_or_else(|e| e.into_inner());
        for (opcode, corps) in envois {
            if e.envoyer(opcode, &corps).is_err() {
                return;
            }
        }
    }
}

/// TSK-990 : thread du monde : les mobiles suivis avancent une fois par tour, et chaque session
/// recoit les deplacements des creatures qu'elle voit. La simulation est relachee avant de toucher
/// aux vues (les sessions verrouillent vue puis simulation).
pub fn simuler_le_monde(etat: Arc<EtatDuMonde>) {
    let peuplement = etat.peuplement.clone();
    loop {
        std::thread::sleep(CADENCE_DE_SIMULATION);
        if etat.arret.load(Ordering::SeqCst) {
            return;
        }
        let maintenant = Instant::now();
        let deplacements: Vec<(u64, Vec<u8>)> = {
            let mut simulation = etat.simulation.lock().unwrap_or_else(|e| e.into_inner());
            if simulation.mobiles.is_empty() {
                continue;
            }
            let suivis: Vec<&crate::base::CreaturePosee> =
                peuplement.creatures.iter().filter(|c| simulation.mobiles.contains_key(&peuplement::guid_de_creature(c))).collect();
            suivis
                .into_iter()
                .filter_map(|c| simulation.avancer(c, &peuplement.chemins, maintenant).map(|d| (peuplement::guid_de_creature(c), d.paquet)))
                .collect()
        };
        if deplacements.is_empty() {
            continue;
        }
        #[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
        let sessions: Vec<(Arc<Mutex<Vue>>, Arc<Mutex<Ecrivain>>)> = {
            let s = etat.sessions.lock().unwrap_or_else(|e| e.into_inner());
            s.values().map(|se| (se.vue.clone(), se.ecrivain.clone())).collect()
        };
        for (vue, ecrivain) in sessions {
            let visibles: Vec<&Vec<u8>> = {
                let v = vue.lock().unwrap_or_else(|e| e.into_inner());
                deplacements.iter().filter(|(g, _)| v.creatures_vues.contains(g)).map(|(_, p)| p).collect()
            };
            if visibles.is_empty() {
                continue;
            }
            let mut e = ecrivain.lock().unwrap_or_else(|e| e.into_inner());
            for paquet in visibles {
                let _ = e.envoyer(opcodes::SMSG_MONSTER_MOVE, paquet);
            }
        }
    }
}

/// `SMSG_GAMEOBJECT_QUERY_RESPONSE` ; une entree inconnue renvoie `entree | 0x8000_0000` seul.
fn reponse_de_gabarit_d_objet(entree: u32, gabarit: Option<&GabaritDObjet>) -> Vec<u8> {
    let mut p = Packet::new(0);
    let Some(g) = gabarit else {
        p.write_u32(entree | 0x8000_0000);
        return p.data;
    };
    p.write_u32(g.entree);
    p.write_u32(g.genre);
    p.write_u32(g.modele);
    p.write_string(&g.nom);
    p.write_u8(0);
    p.write_u8(0);
    p.write_u8(0);
    p.write_string(&g.icone);
    p.write_string(&g.legende);
    p.write_u8(0);
    for d in g.donnees {
        p.write_u32(d);
    }
    p.write_f32(g.taille);
    for _ in 0..6 {
        p.write_u32(0);
    }
    p.write_u32(0);
    p.data
}

/// `SMSG_CREATURE_QUERY_RESPONSE` ; une entree inconnue renvoie `entree | 0x8000_0000` seul.
fn reponse_de_gabarit(entree: u32, gabarit: Option<&Gabarit>) -> Vec<u8> {
    let mut p = Packet::new(0);
    let Some(g) = gabarit else {
        p.write_u32(entree | 0x8000_0000);
        return p.data;
    };
    p.write_u32(g.entree);
    p.write_string(&g.nom);
    p.write_u8(0);
    p.write_u8(0);
    p.write_u8(0);
    p.write_string(&g.sous_nom);
    p.write_string(&g.icone);
    p.write_u32(g.type_flags);
    p.write_u32(g.genre);
    p.write_u32(g.famille);
    p.write_u32(g.rang);
    p.write_u32(g.credits[0]);
    p.write_u32(g.credits[1]);
    for modele in g.modeles {
        p.write_u32(modele);
    }
    p.write_f32(g.modif_vie);
    p.write_f32(g.modif_mana);
    p.write_u8(g.chef_racial);
    for _ in 0..6 {
        p.write_u32(0);
    }
    p.write_u32(g.mouvement);
    p.data
}

const UPDATEFLAG_SELF: u16 = 0x0001;
const UPDATEFLAG_LIVING: u16 = 0x0020;
const UPDATETYPE_CREATE_OBJECT2: u8 = 0x03;
const TYPEID_PLAYER: u8 = 4;
const TYPEMASK_PLAYER: u32 = 0x01 | 0x08 | 0x10;
use crate::peuplement::champs::*;

/// `SMSG_UPDATE_OBJECT` avec le seul bloc CREATE_OBJECT2 du joueur (vivant, a sa position).
pub fn bloc_de_creation_du_joueur(perso: &crate::personnages::Personnage) -> Vec<u8> {
    let mut p = Packet::new(0);
    let banque = crate::banque::lieux_de_banque_occupes(perso);
    p.write_u32(1 + perso.sac.iter().filter(|o| o.entree != 0).count() as u32 + banque.len() as u32);
    // TSK-984 suite 3 : les objets du sac avant le joueur qui les reference.
    for (case, objet) in perso.sac.iter().enumerate().filter(|(_, o)| o.entree != 0) {
        crate::objets::ecrire_l_objet_du_sac(&mut p, perso, case, objet, 0);
    }
    // TSK-1082 : et ceux de la banque.
    for lieu in banque {
        crate::banque::ecrire_l_objet(&mut p, perso, lieu, 0);
    }
    ecrire_le_joueur(&mut p, perso, true);
    p.data
}

/// Bloc CREATE_OBJECT2 d'un joueur, le sien (`soi`) ou un autre (bot).
pub fn ecrire_le_joueur(p: &mut Packet, perso: &crate::personnages::Personnage, soi: bool) {
    p.write_u8(UPDATETYPE_CREATE_OBJECT2);
    p.write_packed_guid(perso.guid);
    p.write_u8(TYPEID_PLAYER);

    p.write_u16(if soi { UPDATEFLAG_LIVING | UPDATEFLAG_SELF } else { UPDATEFLAG_LIVING });
    p.write_u32(0); // drapeaux de mouvement
    p.write_u16(0);
    p.write_u32(0); // temps
    p.write_f32(perso.x);
    p.write_f32(perso.y);
    p.write_f32(perso.z);
    p.write_f32(perso.orientation);
    p.write_u32(0); // temps de chute
    for vitesse in [2.5f32, 7.0, 4.5, 4.722, 2.5, 7.0, 4.5, std::f32::consts::PI, std::f32::consts::PI] {
        p.write_f32(vitesse);
    }

    let ressource = ressource_de_classe(perso.classe);
    let (vie, energie) = (crate::personnages::vie_du_joueur(perso.niveau), if ressource == 0 { 100 } else { 0 });
    let mut champs = Champs::nouveau();
    champs.poser(OBJECT_FIELD_GUID, perso.guid as u32);
    champs.poser(OBJECT_FIELD_GUID + 1, (perso.guid >> 32) as u32);
    champs.poser(OBJECT_FIELD_TYPE, TYPEMASK_PLAYER);
    champs.poser_f32(OBJECT_FIELD_SCALE_X, 1.0);
    champs.poser(
        UNIT_FIELD_BYTES_0,
        perso.race as u32 | (perso.classe as u32) << 8 | (perso.genre as u32) << 16 | (ressource as u32) << 24,
    );
    champs.poser(UNIT_FIELD_HEALTH, vie);
    champs.poser(UNIT_FIELD_MAXHEALTH, vie);
    champs.poser(UNIT_FIELD_POWER1 + ressource as u32, energie);
    champs.poser(UNIT_FIELD_MAXPOWER1 + ressource as u32, energie);
    champs.poser(UNIT_FIELD_LEVEL, perso.niveau as u32);
    champs.poser(UNIT_FIELD_FACTIONTEMPLATE, faction_de_race(perso.race));
    champs.poser(UNIT_FIELD_DISPLAYID, modele_de_race(perso.race, perso.genre));
    champs.poser(UNIT_FIELD_NATIVEDISPLAYID, modele_de_race(perso.race, perso.genre));
    // TSK-984 suite 3 : caracteristiques, armure, puissance d'attaque, degats et arme de depart.
    let stats = crate::personnages::statistiques(perso.classe, perso.niveau);
    for (i, v) in [stats.force, stats.agilite, stats.endurance, stats.intelligence, stats.esprit].iter().enumerate() {
        champs.poser(UNIT_FIELD_STAT0 + i as u32, *v);
    }
    champs.poser(UNIT_FIELD_RESISTANCES, stats.armure);
    champs.poser(UNIT_FIELD_ATTACK_POWER, stats.puissance_d_attaque);
    champs.poser_f32(UNIT_FIELD_MINDAMAGE, stats.degats_min);
    champs.poser_f32(UNIT_FIELD_MAXDAMAGE, stats.degats_max);
    champs.poser(UNIT_FIELD_BASEATTACKTIME, stats.delai_ms);
    champs.poser(UNIT_FIELD_BASEATTACKTIME + 1, stats.delai_ms);
    champs.poser(UNIT_FIELD_BASE_HEALTH, vie);
    champs.poser(UNIT_FIELD_BASE_MANA, energie);
    // Main droite (emplacement 15) : l'arme de depart de la classe, visible sur le modele.
    champs.poser(PLAYER_VISIBLE_ITEM_1_ENTRYID + 2 * 15, crate::personnages::arme_de_depart(perso.classe).entree);
    // Apparence (peau, visage, coiffure, couleur ; pilosite ; sexe) et guilde du serveur.
    champs.poser(PLAYER_BYTES, perso.peau as u32 | (perso.visage as u32) << 8 | (perso.coiffure as u32) << 16 | (perso.couleur_des_cheveux as u32) << 24);
    // TSK-1082 : octet 2 : emplacements de sac de banque achetes.
    champs.poser(PLAYER_BYTES_2, crate::banque::octets_2_du_joueur(perso));
    champs.poser(PLAYER_BYTES_3, perso.genre as u32);
    if perso.guilde {
        champs.poser(PLAYER_GUILDID, crate::social::GUILDE_ID);
        champs.poser(PLAYER_GUILDRANK, crate::social::rang_du_joueur());
    }
    if soi {
        quetes::poser_la_progression(&mut champs, perso);
        crate::objets::poser_le_sac(&mut champs, perso);
        crate::banque::poser_la_banque(&mut champs, perso);
    }
    champs.ecrire(p);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::personnages::Personnage;
    use quest3d_net::world::update_object::{parse_update_object, ObjectType, ObjectUpdate};

    #[test]
    fn le_bloc_du_joueur_est_relu_par_le_client() {
        let perso = Personnage {
            guid: 7,
            nom: "Test".into(),
            race: 1,
            classe: 1,
            genre: 0,
            peau: 0,
            visage: 0,
            coiffure: 0,
            couleur_des_cheveux: 0,
            pilosite: 0,
            niveau: 3,
            carte: 0,
            zone: 12,
            x: -8949.95,
            y: -132.493,
            z: 83.5312,
            orientation: 1.5,
            xp: 0,
            argent: 0,
            quetes: Vec::new(),
            quetes_terminees: Vec::new(),
            ..Personnage::vide()
        };
        let corps = bloc_de_creation_du_joueur(&perso);
        let mises_a_jour = parse_update_object(Packet::with_data(opcodes::SMSG_UPDATE_OBJECT, corps));
        assert_eq!(mises_a_jour.len(), 1);
        match &mises_a_jour[0] {
            ObjectUpdate::Create { guid, object_type, position, fields } => {
                assert_eq!(*guid, 7);
                assert_eq!(*object_type, ObjectType::Player);
                let position = position.as_ref().expect("position");
                assert!((position.x - -8949.95).abs() < 0.01);
                assert_eq!(position.orientation, 1.5);
                assert_eq!(fields.display_id, Some(49));
                assert_eq!(fields.level, Some(3));
                assert_eq!(fields.health, Some(80));
                assert_eq!(fields.max_health, Some(80));
                // TSK-984 suite 3 : caracteristiques d'un guerrier de niveau 3 et arme de depart.
                let stats = crate::personnages::statistiques(1, 3);
                assert_eq!(fields.stats, [Some(stats.force), Some(stats.agilite), Some(stats.endurance), Some(stats.intelligence), Some(stats.esprit)]);
                assert_eq!(fields.resistances[0], Some(stats.armure));
                assert_eq!(fields.attack_power, Some(stats.puissance_d_attaque));
                assert_eq!(fields.visible_item_entries[15], Some(25));
            }
            autre => panic!("bloc inattendu : {autre:?}"),
        }
    }

    #[test]
    fn l_heure_condensee_tient_dans_les_champs() {
        let h = heure_condensee();
        assert!((h & 0x3F) < 60);
        assert!(((h >> 6) & 0x1F) < 24);
        assert!(((h >> 20) & 0xF) < 12);
    }
}
