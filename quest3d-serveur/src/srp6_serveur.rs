//! TSK-984 : cote serveur de l'authentification SRP6 de WoW 3.3.5a, miroir exact de
//! `quest3d_net::auth::srp6::Srp6Client` (k = 3, grands nombres en petit-boutiste sur le fil,
//! encodages non remplis dans les hachages `u` et `M1`, comme TrinityCore/AzerothCore).
//!
//! Le compte conserve un sel et un verificateur `v = g^x mod N` ; le mot de passe n'est jamais
//! garde apres la creation du compte.

use num_bigint::BigUint;
use rand::Rng;
use sha1::{Digest, Sha1};

/// Modulo N standard du client WoW (256 bits), ecrit en gros-boutiste comme dans les cores serveur.
const N_HEX: &str = "894B645E89E1535BBDAD5B8B290650530801B18EBFBF5E8FAB3C82872A3E9BB7";
const G: u32 = 7;
const K: u32 = 3;

fn sha1(donnees: &[u8]) -> [u8; 20] {
    let mut h = Sha1::new();
    h.update(donnees);
    h.finalize().into()
}

fn depuis_le(octets: &[u8]) -> BigUint {
    BigUint::from_bytes_le(octets)
}

fn vers_le(valeur: &BigUint, longueur_min: usize) -> Vec<u8> {
    let mut octets = valeur.to_bytes_le();
    while octets.len() < longueur_min {
        octets.push(0);
    }
    octets
}

fn modulo_n() -> BigUint {
    BigUint::parse_bytes(N_HEX.as_bytes(), 16).expect("N est une constante hexadecimale valide")
}

/// N en petit-boutiste, tel qu'il part dans LOGON_CHALLENGE (32 octets).
pub fn n_petit_boutiste() -> [u8; 32] {
    let mut sortie = [0u8; 32];
    sortie.copy_from_slice(&vers_le(&modulo_n(), 32)[..32]);
    sortie
}

/// Un compte : nom en majuscules, sel et verificateur.
#[derive(Debug, Clone)]
pub struct Compte {
    pub nom: String,
    pub sel: [u8; 32],
    verificateur: BigUint,
}

impl Compte {
    /// Cree le compte avec un sel aleatoire.
    pub fn nouveau(nom: &str, mot_de_passe: &str) -> Self {
        let mut sel = [0u8; 32];
        rand::rng().fill_bytes(&mut sel);
        Self::avec_sel(nom, mot_de_passe, sel)
    }

    /// Cree le compte avec un sel impose (tests deterministes).
    pub fn avec_sel(nom: &str, mot_de_passe: &str, sel: [u8; 32]) -> Self {
        let nom = nom.to_uppercase();
        let identite = sha1(format!("{}:{}", nom, mot_de_passe.to_uppercase()).as_bytes());
        let mut entree = Vec::with_capacity(52);
        entree.extend_from_slice(&sel);
        entree.extend_from_slice(&identite);
        let x = depuis_le(&sha1(&entree));
        let verificateur = BigUint::from(G).modpow(&x, &modulo_n());
        Self { nom, sel, verificateur }
    }
}

/// Defi emis pour une tentative de connexion : `b` prive et `B = k*v + g^b mod N`.
pub struct Defi {
    b_prive: BigUint,
    b_public: BigUint,
}

/// Resultat d'une preuve acceptee : cle de session (40 octets) et preuve serveur M2.
pub struct Preuve {
    pub cle_de_session: Vec<u8>,
    pub m2: [u8; 20],
}

impl Defi {
    pub fn nouveau(compte: &Compte) -> Self {
        let n = modulo_n();
        let mut aleatoire = [0u8; 19];
        rand::rng().fill_bytes(&mut aleatoire);
        let b_prive = depuis_le(&aleatoire);
        let gb = BigUint::from(G).modpow(&b_prive, &n);
        let b_public = (BigUint::from(K) * &compte.verificateur + gb) % &n;
        Self { b_prive, b_public }
    }

    /// B sur 32 octets petit-boutiste, pour LOGON_CHALLENGE.
    pub fn b_public(&self) -> [u8; 32] {
        let mut sortie = [0u8; 32];
        sortie.copy_from_slice(&vers_le(&self.b_public, 32)[..32]);
        sortie
    }

    /// Verifie la preuve client M1 pour `a` (A sur le fil) ; `None` si elle est fausse.
    pub fn prouver(&self, compte: &Compte, a: &[u8], m1: &[u8]) -> Option<Preuve> {
        let n = modulo_n();
        let a_public = depuis_le(a);
        if (&a_public % &n) == BigUint::from(0u32) {
            return None;
        }
        // A, B, sel et S en tableaux de 32 octets, comme AzerothCore (TSK-1090).
        let a_octets = vers_le(&a_public, 32);
        let b_octets = vers_le(&self.b_public, 32);
        let mut ab = a_octets.clone();
        ab.extend_from_slice(&b_octets);
        let u = depuis_le(&sha1(&ab));

        // S = (A * v^u)^b mod N
        let vu = compte.verificateur.modpow(&u, &n);
        let s = ((&a_public * vu) % &n).modpow(&self.b_prive, &n);
        let cle = quest3d_net::auth::srp6::sha1_interleave(&vers_le(&s, 32));

        // M1 = H(H(N) ^ H(g) | H(nom) | sel | A | B | K)
        let hn = sha1(&vers_le(&n, 0));
        let hg = sha1(&vers_le(&BigUint::from(G), 0));
        let mut entree = Vec::new();
        for i in 0..20 {
            entree.push(hn[i] ^ hg[i]);
        }
        entree.extend_from_slice(&sha1(compte.nom.as_bytes()));
        entree.extend_from_slice(&compte.sel);
        entree.extend_from_slice(&a_octets);
        entree.extend_from_slice(&b_octets);
        entree.extend_from_slice(&cle);
        let m1_attendu = sha1(&entree);
        if m1.len() != 20 || m1 != m1_attendu {
            return None;
        }

        let mut entree_m2 = a_octets;
        entree_m2.extend_from_slice(&m1_attendu);
        entree_m2.extend_from_slice(&cle);
        Some(Preuve { cle_de_session: cle, m2: sha1(&entree_m2) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_net::auth::srp6::Srp6Client;

    #[test]
    fn le_client_et_le_serveur_derivent_la_meme_cle() {
        let compte = Compte::avec_sel("Test", "motdepasse", [0x5Au8; 32]);
        let defi = Defi::nouveau(&compte);
        let client = Srp6Client::new("test", "MOTDEPASSE", &defi.b_public(), &[G as u8], &n_petit_boutiste(), &compte.sel);
        let preuve = defi.prouver(&compte, &client.a_public(), &client.m1()).expect("preuve acceptee");
        assert_eq!(preuve.cle_de_session, client.session_key);
        assert!(client.verify_server_proof(&preuve.m2));
    }

    /// TSK-1090 : sur 1500 connexions (environ 25 avec un octet nul en tete de A, B ou S),
    /// le client et le serveur s'accordent toujours.
    #[test]
    fn tsk1090_mille_connexions_aleatoires_aboutissent() {
        let mut sel = [0x5Au8; 32];
        sel[31] = 0;
        let compte = Compte::avec_sel("Test", "motdepasse", sel);
        for i in 0..1500 {
            let defi = Defi::nouveau(&compte);
            let client = Srp6Client::new("test", "MOTDEPASSE", &defi.b_public(), &[G as u8], &n_petit_boutiste(), &compte.sel);
            let preuve = defi.prouver(&compte, &client.a_public(), &client.m1()).unwrap_or_else(|| panic!("connexion {i} refusee"));
            assert_eq!(preuve.cle_de_session, client.session_key);
        }
    }

    #[test]
    fn un_mauvais_mot_de_passe_est_refuse() {
        let compte = Compte::avec_sel("Test", "bon", [1u8; 32]);
        let defi = Defi::nouveau(&compte);
        let client = Srp6Client::new("test", "mauvais", &defi.b_public(), &[G as u8], &n_petit_boutiste(), &compte.sel);
        assert!(defi.prouver(&compte, &client.a_public(), &client.m1()).is_none());
    }

    #[test]
    fn n_est_le_modulo_standard() {
        let n = n_petit_boutiste();
        assert_eq!(n[31], 0x89);
        assert_eq!(n[0], 0xB7);
    }
}
