// QN-1 -- authentification SRP6 cote client (TSK-1451 : reecrit d'apres RFC 2945 et AzerothCore).
//
// Provenance : RFC 2945 (« The SRP Authentication and Key Exchange System ») pour les formules, adaptees comme le
// fait le serveur d'AzerothCore (`src/common/Cryptography/Authentication/SRP6.cpp`, `SRP6.h`) :
// - multiplicateur k = 3 (SRP6 d'origine, pas k = H(N | g) de SRP6a) ;
// - x = H(s | H(I ":" P)), identifiant et mot de passe en majuscules ;
// - u = H(A | B), A et B sur 32 octets ; S = (B - k g^x)^(a + u x) mod N ;
// - K = `SHA1Interleave(S)` (S sur 32 octets) ;
// - M1 = H(H(N) xor H(g) | H(I) | s | A | B | K), M2 = H(A | M1 | K).
// Tous les grands nombres circulent en petit-boutiste, sur 32 octets pour A, B, s et S.

use num_bigint::BigUint;
use rand::Rng;
use sha1::{Digest, Sha1};

/// Taille des nombres du protocole sur le fil (`EPHEMERAL_KEY_LENGTH` d'AzerothCore).
const TAILLE: usize = 32;

fn sha1(morceaux: &[&[u8]]) -> [u8; 20] {
    let mut h = Sha1::new();
    for m in morceaux {
        h.update(m);
    }
    h.finalize().into()
}

fn nombre(octets_petit_boutiste: &[u8]) -> BigUint {
    BigUint::from_bytes_le(octets_petit_boutiste)
}

/// Octets petit-boutistes d'un nombre, complétés de zéros jusqu'à `taille` au moins.
fn octets(n: &BigUint, taille: usize) -> Vec<u8> {
    let mut o = n.to_bytes_le();
    if o.len() < taille {
        o.resize(taille, 0);
    }
    o
}

/// Clé de session K (40 octets) depuis S (32 octets) : on retire les zéros de tête de S (côté petit-boutiste)
/// par paire, puis on entrelace le SHA-1 des octets de rang pair et celui des octets de rang impair
/// (`SRP6::SHA1Interleave` d'AzerothCore, règle du client d'origine, TSK-1090).
pub fn sha1_interleave(s: &[u8]) -> Vec<u8> {
    let zeros = s.iter().position(|&o| o != 0).unwrap_or(s.len());
    let debut = zeros.div_ceil(2);
    let moitie = |parite: usize| -> Vec<u8> { (debut..TAILLE / 2).map(|i| s[2 * i + parite]).collect() };
    let (pairs, impairs) = (sha1(&[&moitie(0)]), sha1(&[&moitie(1)]));
    pairs.iter().zip(impairs.iter()).flat_map(|(&p, &i)| [p, i]).collect()
}

/// Le calcul SRP6 d'une ouverture de session : A à envoyer, preuve M1, clé K, et preuve M2 attendue du serveur.
pub struct Srp6Client {
    a_public: [u8; TAILLE],
    m1: [u8; 20],
    m2: [u8; 20],
    /// Clé de session K (40 octets), qui chiffre ensuite les en-têtes du monde (QN-2).
    pub session_key: Vec<u8>,
}

impl Srp6Client {
    /// Depuis la réponse `LOGON_CHALLENGE` du serveur (B, g, N, sel), avec un éphémère secret tiré au hasard sur
    /// 32 octets (RFC 5054, 2.5.4 : au moins 256 bits).
    pub fn new(username: &str, password: &str, b: &[u8], g: &[u8], n: &[u8], salt: &[u8]) -> Self {
        let mut a = [0u8; TAILLE];
        rand::rng().fill_bytes(&mut a);
        Self::with_ephemeral(username, password, b, g, n, salt, &a)
    }

    /// Comme `new`, avec l'éphémère secret `a` donné (petit-boutiste).
    pub fn with_ephemeral(username: &str, password: &str, b: &[u8], g: &[u8], n: &[u8], salt: &[u8], a_bytes: &[u8]) -> Self {
        let identifiant = username.to_uppercase();
        let (n_nb, g_nb, b_nb, a_nb) = (nombre(n), nombre(g), nombre(b), nombre(a_bytes));

        let x = nombre(&sha1(&[salt, &sha1(&[identifiant.as_bytes(), b":", password.to_uppercase().as_bytes()])]));
        let a_pub = octets(&g_nb.modpow(&a_nb, &n_nb), TAILLE);
        let b_pub = octets(&b_nb, TAILLE);
        let u = nombre(&sha1(&[&a_pub, &b_pub]));

        // B - k g^x, sans passer par un négatif : k N est ajouté avant la soustraction (g^x < N donc k g^x < k N).
        let k = BigUint::from(3u32);
        let base = &b_nb + &k * &n_nb - &k * g_nb.modpow(&x, &n_nb);
        let s = base.modpow(&(&a_nb + &u * &x), &n_nb);
        let cle = sha1_interleave(&octets(&s, TAILLE));

        let (h_n, h_g) = (sha1(&[&octets(&n_nb, 0)]), sha1(&[&octets(&g_nb, 0)]));
        let n_xor_g: Vec<u8> = h_n.iter().zip(&h_g).map(|(a, b)| a ^ b).collect();
        let sel = octets(&nombre(salt), TAILLE);
        let m1 = sha1(&[&n_xor_g, &sha1(&[identifiant.as_bytes()]), &sel, &a_pub, &b_pub, &cle]);
        let m2 = sha1(&[&a_pub, &m1, &cle]);
        Self { a_public: a_pub[..TAILLE].try_into().expect("A tient sur 32 octets"), m1, m2, session_key: cle }
    }

    /// A, envoyé dans `LOGON_PROOF` : 32 octets petit-boutistes.
    pub fn a_public(&self) -> [u8; 32] {
        self.a_public
    }

    /// Preuve du client M1, envoyée dans `LOGON_PROOF`.
    pub fn m1(&self) -> [u8; 20] {
        self.m1
    }

    /// Vrai si la preuve M2 du serveur est celle attendue.
    pub fn verify_server_proof(&self, server_m2: &[u8]) -> bool {
        server_m2 == self.m2
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sha1(d: &[u8]) -> [u8; 20] {
        super::sha1(&[d])
    }
    fn to_le(n: &BigUint, taille: usize) -> Vec<u8> {
        octets(n, taille)
    }
    fn from_le(o: &[u8]) -> BigUint {
        nombre(o)
    }

    // Defi synthetique (sans serveur) : tailles des sorties ; la justesse est verifiee contre AzerothCore par
    // `tsk1090_matches_azerothcore_with_zero_bytes`.
    #[test]
    fn produces_correctly_sized_outputs() {
        let b = [0x42u8; 32];
        let g = [0x07u8];
        let n = [0xFFu8; 32];
        let salt = [0x11u8; 32];
        let srp = Srp6Client::new("TEST", "TEST", &b, &g, &n, &salt);
        assert_eq!(srp.a_public().len(), 32);
        assert_eq!(srp.m1().len(), 20);
        assert_eq!(srp.session_key.len(), 40);
    }

    /// TSK-1090 : AzerothCore's `SRP6::VerifyChallengeResponse`, written from
    /// `src/common/Cryptography/Authentication/SRP6.cpp` with its fixed-size
    /// arrays (A, B, s, S on 32 bytes). Returns (M1 expected, K).
    fn azerothcore_verify(a_wire: &[u8; 32], b_priv: &BigUint, v: &BigUint, n: &BigUint, salt: &[u8; 32], user: &str) -> ([u8; 20], Vec<u8>, [u8; 32]) {
        let g = BigUint::from(7u32);
        let b_pub = (BigUint::from(3u32) * v + g.modpow(b_priv, n)) % n;
        let b_wire: [u8; 32] = to_le(&b_pub, 32).try_into().unwrap();
        let a = from_le(a_wire);
        let u = from_le(&sha1(&[&a_wire[..], &b_wire[..]].concat()));
        let s_big = (a * v.modpow(&u, n)).modpow(b_priv, n);
        let s_arr: [u8; 32] = to_le(&s_big, 32).try_into().unwrap();
        let k = sha1_interleave(&s_arr);
        let (hn, hg) = (sha1(&to_le(n, 32)), sha1(&[7u8]));
        let ng: Vec<u8> = (0..20).map(|i| hn[i] ^ hg[i]).collect();
        let m = sha1(&[&ng[..], &sha1(user.as_bytes())[..], &salt[..], &a_wire[..], &b_wire[..], &k[..]].concat());
        (m, k, b_wire)
    }

    /// TSK-1090 : the client agrees with AzerothCore even when A or B has a
    /// zero top byte, or S zero low bytes -- the cases that refused about one
    /// login in 64 (night campaign, LOGON_PROOF code 0x04).
    #[test]
    fn tsk1090_matches_azerothcore_with_zero_bytes() {
        let n_le: [u8; 32] = [
            0xB7, 0x9B, 0x3E, 0x2A, 0x87, 0x82, 0x3C, 0xAB, 0x8F, 0x5E, 0xBF, 0xBF, 0x8E, 0xB1, 0x01, 0x08,
            0x53, 0x50, 0x06, 0x29, 0x8B, 0x5B, 0xAD, 0xBD, 0x5B, 0x53, 0xE1, 0x89, 0x5E, 0x64, 0x4B, 0x89,
        ];
        let n = from_le(&n_le);
        let mut salt = [0x33u8; 32];
        salt[31] = 0; // salt with a zero top byte too
        let user = "QANUIT";
        let auth = sha1(format!("{user}:SECRET").as_bytes());
        let x = from_le(&sha1(&[&salt[..], &auth[..]].concat()));
        let v = BigUint::from(7u32).modpow(&x, &n);
        let (mut a_top, mut b_top, mut s_low, mut total) = (0, 0, 0, 0);
        for seed in 0u32..6000 {
            let b_priv = from_le(&sha1(&seed.to_le_bytes()));
            let a_bytes: [u8; 19] = sha1(&(seed ^ 0xA5A5_0000).to_le_bytes())[..19].try_into().unwrap();
            let a_wire = to_le(&BigUint::from(7u32).modpow(&from_le(&a_bytes), &n), 32);
            let b_wire = to_le(&((BigUint::from(3u32) * &v + BigUint::from(7u32).modpow(&b_priv, &n)) % &n), 32);
            let a_wire: [u8; 32] = a_wire.try_into().unwrap();
            let client = Srp6Client::with_ephemeral("qanuit", "secret", &b_wire, &[7], &n_le, &salt, &a_bytes);
            let (m_ac, k_ac, _) = azerothcore_verify(&client.a_public(), &b_priv, &v, &n, &salt, user);
            let s_zero = {
                let s_arr: [u8; 32] = {
                    let u = from_le(&sha1(&[&a_wire[..], &b_wire[..]].concat()));
                    to_le(&(from_le(&a_wire) * v.modpow(&u, &n)).modpow(&b_priv, &n), 32).try_into().unwrap()
                };
                s_arr[0] == 0
            };
            let interesting = a_wire[31] == 0 || b_wire[31] == 0 || s_zero;
            a_top += (a_wire[31] == 0) as u32;
            b_top += (b_wire[31] == 0) as u32;
            s_low += s_zero as u32;
            total += interesting as u32;
            assert_eq!(client.m1(), m_ac, "seed {seed} : M1 differs from AzerothCore (A top 0 {}, B top 0 {}, S low 0 {s_zero})", a_wire[31] == 0, b_wire[31] == 0);
            assert_eq!(client.session_key, k_ac, "seed {seed} : K differs");
        }
        assert!(a_top > 0 && b_top > 0 && s_low > 0, "cases covered : A {a_top}, B {b_top}, S {s_low}, total {total}");
    }

    #[test]
    fn same_inputs_but_different_ephemeral_give_different_a() {
        let b = [0x42u8; 32];
        let g = [0x07u8];
        let n = [0xFFu8; 32];
        let salt = [0x11u8; 32];
        let srp1 = Srp6Client::new("TEST", "TEST", &b, &g, &n, &salt);
        let srp2 = Srp6Client::new("TEST", "TEST", &b, &g, &n, &salt);
        // Random per-session ephemeral -> A almost certainly differs.
        assert_ne!(srp1.a_public(), srp2.a_public());
    }
}
