//! TSK-984 : serveur d'authentification (port 3724 chez Blizzard), protocole en clair :
//! LOGON_CHALLENGE -> LOGON_PROOF -> REALM_LIST, formats lus par `quest3d_net::auth::handler`.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use quest3d_net::packet::Packet;

use crate::srp6_serveur::{n_petit_boutiste, Compte, Defi};

const OP_LOGON_CHALLENGE: u8 = 0x00;
const OP_LOGON_PROOF: u8 = 0x01;
const OP_REALM_LIST: u8 = 0x10;
const WOW_FAIL_UNKNOWN_ACCOUNT: u8 = 0x04;
const WOW_FAIL_INCORRECT_PASSWORD: u8 = 0x05;

/// Comptes connus et cles de session des connexions reussies (lues ensuite par le serveur monde).
pub struct Comptes {
    comptes: HashMap<String, Compte>,
    sessions: Mutex<HashMap<String, Vec<u8>>>,
}

impl Comptes {
    pub fn nouveaux(paires: &[(String, String)]) -> Self {
        let comptes = paires
            .iter()
            .map(|(nom, mot_de_passe)| (nom.to_uppercase(), Compte::nouveau(nom, mot_de_passe)))
            .collect();
        Self { comptes, sessions: Mutex::new(HashMap::new()) }
    }

    pub fn compte(&self, nom: &str) -> Option<&Compte> {
        self.comptes.get(&nom.to_uppercase())
    }

    pub fn noter_la_session(&self, nom: &str, cle: Vec<u8>) {
        self.sessions.lock().unwrap_or_else(|e| e.into_inner()).insert(nom.to_uppercase(), cle);
    }

    pub fn cle_de_session(&self, nom: &str) -> Option<Vec<u8>> {
        self.sessions.lock().unwrap_or_else(|e| e.into_inner()).get(&nom.to_uppercase()).cloned()
    }
}

/// Le royaume unique annonce par REALM_LIST.
#[derive(Clone)]
pub struct Royaume {
    pub nom: String,
    pub adresse: String,
}

/// Boucle d'acceptation ; une connexion est traitee a la fois (l'auth est courte).
pub fn servir(listener: TcpListener, comptes: Arc<Comptes>, royaume: Royaume, arret: Arc<AtomicBool>) {
    for connexion in listener.incoming() {
        if arret.load(Ordering::SeqCst) {
            return;
        }
        if let Ok(stream) = connexion {
            let comptes = comptes.clone();
            let royaume = royaume.clone();
            std::thread::spawn(move || {
                let _ = traiter(stream, &comptes, &royaume);
            });
        }
    }
}

fn lire(stream: &mut TcpStream, n: usize) -> std::io::Result<Vec<u8>> {
    let mut tampon = vec![0u8; n];
    stream.read_exact(&mut tampon)?;
    Ok(tampon)
}

fn traiter(mut stream: TcpStream, comptes: &Comptes, royaume: &Royaume) -> std::io::Result<()> {
    stream.set_nodelay(true)?;
    let mut en_cours: Option<(Compte, Defi)> = None;
    loop {
        let opcode = match lire(&mut stream, 1) {
            Ok(o) => o[0],
            Err(_) => return Ok(()),
        };
        match opcode {
            OP_LOGON_CHALLENGE => {
                let en_tete = lire(&mut stream, 3)?;
                let taille = u16::from_le_bytes([en_tete[1], en_tete[2]]) as usize;
                let corps = lire(&mut stream, taille)?;
                let nom = corps
                    .get(29)
                    .and_then(|&n| corps.get(30..30 + n as usize))
                    .map(|octets| String::from_utf8_lossy(octets).to_string())
                    .unwrap_or_default();
                let Some(compte) = comptes.compte(&nom) else {
                    stream.write_all(&[OP_LOGON_CHALLENGE, 0, WOW_FAIL_UNKNOWN_ACCOUNT])?;
                    continue;
                };
                let defi = Defi::nouveau(compte);
                let mut p = Packet::new(0);
                p.write_u8(OP_LOGON_CHALLENGE);
                p.write_u8(0);
                p.write_u8(0);
                p.write_bytes(&defi.b_public());
                p.write_u8(1);
                p.write_u8(7);
                p.write_u8(32);
                p.write_bytes(&n_petit_boutiste());
                p.write_bytes(&compte.sel);
                p.write_bytes(&[0u8; 16]);
                p.write_u8(0);
                stream.write_all(&p.data)?;
                en_cours = Some((compte.clone(), defi));
            }
            OP_LOGON_PROOF => {
                let corps = lire(&mut stream, 32 + 20 + 20 + 2)?;
                let preuve = en_cours.as_ref().and_then(|(compte, defi)| defi.prouver(compte, &corps[..32], &corps[32..52]));
                match (preuve, en_cours.as_ref()) {
                    (Some(preuve), Some((compte, _))) => {
                        comptes.noter_la_session(&compte.nom, preuve.cle_de_session);
                        let mut p = Packet::new(0);
                        p.write_u8(OP_LOGON_PROOF);
                        p.write_u8(0);
                        p.write_bytes(&preuve.m2);
                        p.write_u32(0x0080_0000); // drapeaux du compte
                        p.write_u32(0); // enquete
                        p.write_u16(0);
                        stream.write_all(&p.data)?;
                    }
                    _ => {
                        stream.write_all(&[OP_LOGON_PROOF, WOW_FAIL_INCORRECT_PASSWORD, 3, 0])?;
                    }
                }
            }
            OP_REALM_LIST => {
                let _ = lire(&mut stream, 4)?;
                let nombre_de_personnages = 0u8;
                let mut corps = Packet::new(0);
                corps.write_u32(0);
                corps.write_u16(1);
                corps.write_u8(1); // icone : PvE
                corps.write_u8(0); // verrou
                corps.write_u8(0); // drapeaux
                corps.write_string(&royaume.nom);
                corps.write_string(&royaume.adresse);
                corps.write_f32(0.0);
                corps.write_u8(nombre_de_personnages);
                corps.write_u8(1); // fuseau
                corps.write_u8(1); // identifiant
                corps.write_u16(0x0010);
                let mut p = Packet::new(0);
                p.write_u8(OP_REALM_LIST);
                p.write_u16(corps.data.len() as u16);
                p.write_bytes(&corps.data);
                stream.write_all(&p.data)?;
            }
            _ => return Ok(()),
        }
    }
}
