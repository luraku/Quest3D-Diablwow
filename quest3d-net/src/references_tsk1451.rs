//! TSK-1451 : references differentielles du reseau. Chaque test rend un texte deterministe (sortie des decodeurs
//! et des constructeurs de paquets sur des entrees fixes) et le compare a `tests/references/tsk1451/<nom>.txt`.
//! Les references sont produites une fois par le code d'`optim` :
//!   QUEST3D_REFERENCES_TSK1451=ecrire cargo test --release -p quest3d-net references_tsk1451
//! puis, sur la branche `diablwow`, ces memes tests verifient que les reecritures rendent la meme chose.
//! Sans le dossier des references (instantane publie), les tests s'ignorent.

use crate::packet::Packet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn dossier() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/references/tsk1451")
}

/// FNV-1a 64 bits : empreinte stable d'une sortie (independante de la version de Rust).
pub(crate) fn empreinte(texte: &str) -> u64 {
    empreinte_octets(texte.as_bytes())
}

fn empreinte_octets(octets: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &o in octets {
        h ^= o as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// Ecrit (mode `ecrire`) ou compare la reference `nom`.
pub(crate) fn verifier(nom: &str, texte: &str) {
    let chemin = dossier().join(format!("{nom}.txt"));
    if std::env::var("QUEST3D_REFERENCES_TSK1451").is_ok_and(|v| v == "ecrire") {
        std::fs::create_dir_all(dossier()).unwrap();
        std::fs::write(&chemin, texte).unwrap();
        println!("reference ecrite : {} ({} lignes)", chemin.display(), texte.lines().count());
        return;
    }
    let Ok(attendu) = std::fs::read_to_string(&chemin) else {
        eprintln!("reference absente ({}) : test ignore", chemin.display());
        return;
    };
    if attendu != texte {
        let (a, b): (Vec<_>, Vec<_>) = (attendu.lines().collect(), texte.lines().collect());
        let i = (0..a.len().max(b.len())).find(|&i| a.get(i) != b.get(i)).unwrap_or(0);
        panic!("{nom} : difference a la ligne {} :\n  attendu : {:?}\n  obtenu  : {:?}", i + 1, a.get(i), b.get(i));
    }
    println!("{nom} : {} lignes identiques a la reference", a_lignes(texte));
}

/// Retire d'un texte les sections (une ligne d'en-tete non indentee et ses lignes indentees) dont l'en-tete
/// satisfait `exclure` : ecarts justifies, verifies a part par le test.
fn sans_sections(texte: &str, exclure: impl Fn(&str) -> bool) -> String {
    let mut sortie = String::new();
    let mut garde = true;
    for l in texte.lines() {
        if !l.starts_with(' ') {
            garde = !exclure(l);
        }
        if garde {
            sortie.push_str(l);
            sortie.push('\n');
        }
    }
    sortie
}

fn a_lignes(t: &str) -> usize {
    t.lines().count()
}

fn hex(o: &[u8]) -> String {
    o.iter().map(|b| format!("{b:02x}")).collect()
}

/// Generateur pseudo-aleatoire fixe (LCG de Numerical Recipes) pour les entrees synthetiques.
pub(crate) struct Lcg(pub u32);
impl Lcg {
    pub(crate) fn suivant(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        self.0
    }
    fn f(&mut self, min: f32, max: f32) -> f32 {
        min + (self.suivant() >> 8) as f32 / (1u32 << 24) as f32 * (max - min)
    }
}

/// Captures `.q3p` suivies du depot (WotLK seulement : journal de version 12340 ou sans version, hors dossiers Cata),
/// dedoublonnees par contenu, triees par chemin.
fn captures_wotlk() -> Vec<(String, Vec<u8>)> {
    use crate::world::replay::{lire_le_journal, version_du_journal, BUILD_3_3_5};
    let racine = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    // Captures suivies par git seulement : les deux branches (optim, diablwow) voient les memes.
    let liste = std::process::Command::new("git").args(["ls-files", "-z", "--", "*.q3p"]).current_dir(&racine).output();
    let Ok(liste) = liste else { return Vec::new() };
    let mut chemins: Vec<PathBuf> = liste.stdout.split(|o| *o == 0).filter(|c| !c.is_empty()).map(|c| racine.join(String::from_utf8_lossy(c).as_ref())).collect();
    chemins.sort();
    let mut vus = std::collections::HashSet::new();
    let mut sortie = Vec::new();
    for p in chemins {
        let rel = p.strip_prefix(&racine).unwrap().to_string_lossy().replace('\\', "/");
        if rel.to_ascii_lowercase().contains("cata") {
            continue;
        }
        let octets = std::fs::read(&p).unwrap();
        let Some(entrees) = lire_le_journal(&octets) else { continue };
        if version_du_journal(&entrees).is_some_and(|v| v != BUILD_3_3_5) {
            continue;
        }
        if !vus.insert(empreinte_octets(&octets)) {
            continue;
        }
        sortie.push((rel, octets));
    }
    sortie
}

/// Toutes les captures WotLK relues par `dispatch_packet` : par paquet recu, l'opcode, le nombre d'evenements et
/// l'empreinte de leur `Debug` (le corpus `corpus_wotlk` garde, lui, la sortie complete).
#[test]
fn captures_q3p_decodees() {
    use crate::world::dispatch::dispatch_packet;
    use crate::world::replay::{lire_le_journal, nom_de_l_opcode, RECU};
    let captures = captures_wotlk();
    if captures.is_empty() {
        eprintln!("aucune capture .q3p : test ignore");
        return;
    }
    let mut t = String::new();
    let (mut paquets, mut evenements) = (0usize, 0usize);
    for (rel, octets) in &captures {
        crate::world::update_object::oublier_les_types_d_objets();
        let entrees = lire_le_journal(octets).unwrap();
        let recus: Vec<_> = entrees.iter().filter(|e| e.genre == RECU).collect();
        let _ = writeln!(t, "== {rel} : {} paquets recus", recus.len());
        for (i, e) in recus.iter().enumerate() {
            let evts = dispatch_packet(Packet::with_data(e.opcode, e.donnees.clone()));
            let texte: String = evts.iter().map(|ev| format!("{ev:?}\n")).collect();
            let _ = writeln!(t, "{i} {} {} {:016x}", nom_de_l_opcode(e.opcode), evts.len(), empreinte(&texte));
            paquets += 1;
            evenements += evts.len();
        }
    }
    println!("{} captures, {paquets} paquets, {evenements} evenements", captures.len());
    assert!(paquets > 0);
    verifier("reseau_captures_q3p", &t);
}

// ---------------------------------------------------------------------------------------------------------------
// SMSG_UPDATE_OBJECT : blocs de creation en mouvement avec spline, ecrits comme AzerothCore les ecrit
// (`Object::BuildMovementUpdate`, `Unit::BuildMovementPacket`, `Movement::PacketBuilder::WriteCreate`).

const UPDATEFLAG_LIVING: u16 = 0x0020;
const UPDATEFLAG_HAS_TARGET: u16 = 0x0004;
const UPDATEFLAG_LOWGUID: u16 = 0x0010;
const UPDATEFLAG_STATIONARY_POSITION: u16 = 0x0040;
const MOVEMENTFLAG_SPLINE_ENABLED: u32 = 0x0800_0000;

/// Un bloc de creation d'une creature (type 3) dont la spline est ecrite selon `WriteCreate`.
fn bloc_creation_spline(p: &mut Packet, guid: u64, rng: &mut Lcg, drapeaux_spline: u32, noeuds: u32, avec_cible: bool) {
    p.write_u8(0x02);
    p.write_packed_guid(guid);
    p.write_u8(3);
    let mut maj = UPDATEFLAG_LIVING | UPDATEFLAG_LOWGUID;
    if avec_cible {
        maj |= UPDATEFLAG_HAS_TARGET;
    }
    p.write_u16(maj);
    // Unit::BuildMovementPacket
    p.write_u32(MOVEMENTFLAG_SPLINE_ENABLED | 0x1); // en avant + spline
    p.write_u16(0);
    p.write_u32(rng.suivant());
    for _ in 0..4 {
        p.write_f32(rng.f(-8000.0, 8000.0));
    }
    p.write_u32(0); // fallTime
    for _ in 0..9 {
        p.write_f32(rng.f(1.0, 10.0));
    }
    // WriteCreate
    p.write_u32(drapeaux_spline);
    if drapeaux_spline & 0x0002_0000 != 0 {
        p.write_f32(rng.f(0.0, 6.28));
    } else if drapeaux_spline & 0x0001_0000 != 0 {
        p.write_u64(0xF130_0000_0000_0000 | rng.suivant() as u64);
    } else if drapeaux_spline & 0x0000_8000 != 0 {
        for _ in 0..3 {
            p.write_f32(rng.f(-100.0, 100.0));
        }
    }
    p.write_u32(rng.suivant() % 5000); // timePassed
    p.write_u32(5000 + rng.suivant() % 5000); // duration
    p.write_u32(rng.suivant()); // id
    p.write_f32(1.0);
    p.write_f32(1.0);
    p.write_f32(if drapeaux_spline & 0x0800 != 0 { rng.f(-20.0, -1.0) } else { 0.0 }); // vertical_acceleration
    p.write_u32(rng.suivant() % 1000); // effect_start_time
    p.write_u32(noeuds);
    for _ in 0..noeuds * 3 {
        p.write_f32(rng.f(-8000.0, 8000.0));
    }
    p.write_u8(if drapeaux_spline & 0x0004_2000 != 0 { 3 } else { 0 }); // mode (catmullrom ou lineaire)
    for _ in 0..3 {
        p.write_f32(if drapeaux_spline & 0x0008_0000 != 0 { 0.0 } else { rng.f(-8000.0, 8000.0) });
    }
    // fin de BuildMovementUpdate
    p.write_u32(0x0B); // LOWGUID d'une creature
    if avec_cible {
        p.write_packed_guid(0);
    }
    // BuildValuesUpdate : un bloc de masque, entree (3) et vie (24)
    p.write_u8(1);
    p.write_u32((1 << 3) | (1 << 24));
    p.write_u32(rng.suivant() % 40000);
    p.write_u32(rng.suivant() % 9000);
}

fn bloc_statique(p: &mut Packet, guid: u64) {
    p.write_u8(0x02);
    p.write_packed_guid(guid);
    p.write_u8(3);
    p.write_u16(UPDATEFLAG_STATIONARY_POSITION);
    for v in [1.0f32, 2.0, 3.0, 0.5] {
        p.write_f32(v);
    }
    p.write_u8(0);
}

#[test]
fn spline_de_creation_azerothcore() {
    use crate::world::update_object::parse_update_object;
    // Combinaisons de drapeaux que `MoveSpline` d'AzerothCore pose sur une creature (MoveSplineFlag).
    let combinaisons: &[u32] = &[
        0,
        0x0000_8000,             // Final_Point
        0x0001_0000,             // Final_Target
        0x0002_0000,             // Final_Angle
        0x0000_1000,             // CanSwim
        0x0000_2000,             // Flying (catmullrom)
        0x0004_0000,             // Catmullrom
        0x0004_0000 | 0x0008_0000 | 0x0010_0000, // cyclique
        0x0000_2000 | 0x0008_0000 | 0x0010_0000, // vol cyclique
        0x0000_0800,             // Parabolic
        0x0000_0200,             // Falling
        0x0020_0000 | 0x0000_0004, // Animation (id 4)
        0x0000_4000 | 0x0002_0000, // OrientationFixed + Final_Angle
        0x0080_0000,             // TransportEnter
        0x0100_0000,             // TransportExit
        0x0000_0100,             // Done
    ];
    let mut rng = Lcg(1451);
    let mut t = String::new();
    for (i, &drapeaux) in combinaisons.iter().enumerate() {
        for noeuds in [0u32, 1, 2, 5, 17] {
            for avec_cible in [false, true] {
                let mut p = Packet::new(0);
                p.write_u32(3);
                bloc_creation_spline(&mut p, 0xF130_0000_0000_1000 + i as u64, &mut rng, drapeaux, noeuds, avec_cible);
                bloc_creation_spline(&mut p, 0xF130_0000_0000_2000 + i as u64, &mut rng, drapeaux, noeuds.saturating_sub(1), !avec_cible);
                bloc_statique(&mut p, 0xF130_0000_0000_3000 + i as u64);
                let updates = parse_update_object(Packet::with_data(0, p.data));
                let _ = writeln!(t, "drapeaux {drapeaux:08x} noeuds {noeuds} cible {avec_cible} : {} blocs", updates.len());
                for u in &updates {
                    // Debug complet trop long (UpdateFields) : debut lisible et empreinte du tout.
                    let d = format!("{u:?}");
                    let _ = writeln!(t, "  {} .. {:016x}", &d[..d.char_indices().nth(160).map_or(d.len(), |(i, _)| i)], empreinte(&d));
                }
            }
        }
    }
    // Ecart justifie (TSK-1451) : avec le drapeau `Animation` (0x00200000), `WriteCreate` d'AzerothCore n'ecrit
    // aucun champ d'animation ; l'ancien decodeur en lisait (mise en page d'un autre coeur) et perdait le bloc et
    // la suite du paquet. Le nouveau decodeur lit les trois blocs : verifie ici, le reste doit etre identique.
    let anime = |l: &str| l.starts_with("drapeaux 002");
    for l in t.lines().filter(|l| anime(l)) {
        assert!(l.ends_with(": 3 blocs"), "trajectoire animee mal lue : {l}");
    }
    if let Ok(reference) = std::fs::read_to_string(dossier().join("reseau_spline_creation.txt")) {
        let attendu = sans_sections(&reference, anime);
        let obtenu = sans_sections(&t, anime);
        assert_eq!(attendu.lines().count(), obtenu.lines().count());
        for (i, (a, b)) in attendu.lines().zip(obtenu.lines()).enumerate() {
            assert_eq!(a, b, "reseau_spline_creation : difference a la ligne {} (hors trajectoires animees)", i + 1);
        }
        println!("reseau_spline_creation : {} lignes identiques, {} cas animes ecartes et verifies", obtenu.lines().count(), t.lines().filter(|l| anime(l)).count());
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Socket monde et authentification.

#[test]
fn socket_et_authentification() {
    use crate::auth::handler::{build_logon_challenge, build_logon_proof, build_realm_list_request, parse_realm_list_response, ClientInfo};
    use crate::auth::srp6::{sha1_interleave, Srp6Client};
    use crate::world::socket::*;
    let mut t = String::new();
    let mut rng = Lcg(5054);

    // RC4 des en-tetes : cles derivees de la cle de session par HMAC-SHA1 (cles fixes du client).
    for n in 0..6 {
        let sk: Vec<u8> = (0..40).map(|_| rng.suivant() as u8).collect();
        let ce = hmac_sha1(&ENCRYPT_KEY, &sk);
        let cd = hmac_sha1(&DECRYPT_KEY, &sk);
        let (mut e, mut d) = (Rc4::new(&ce), Rc4::new(&cd));
        let mut flux = Vec::new();
        for k in 0..8u16 {
            let mut en_tete = vec![0, (k * 13) as u8, (k * 7) as u8, 1, 0, 0];
            e.process(&mut en_tete);
            flux.extend(&en_tete);
            let mut recu = [(k * 3) as u8, k as u8, 0x2A, 0x01];
            d.process(&mut recu);
            flux.extend(&recu);
        }
        let _ = writeln!(t, "rc4 {n} sk={} enc={} dec={} flux={}", hex(&sk), hex(&ce), hex(&cd), hex(&flux));
    }

    // CMSG_AUTH_SESSION et defi.
    for (compte, graine) in [("joueur", 0xDEAD_BEEFu32), ("Test2", 1), ("ABC", 0x1234_5678)] {
        let sk: Vec<u8> = (0..40).map(|_| rng.suivant() as u8).collect();
        let mut defi = Packet::new(0x1EC);
        defi.write_u32(1);
        defi.write_u32(graine);
        defi.write_bytes(&[7u8; 32]);
        let (graine_client, graine_serveur) = parse_auth_challenge(defi);
        let session = build_auth_session(12340, compte, graine_client, &sk, graine_serveur, 1);
        let _ = writeln!(t, "auth_session {compte} {graine_client:08x} {graine_serveur:08x} {}", hex(&session));
    }
    let mut court = Packet::new(0x1EC);
    court.write_u32(0xABCD);
    let _ = writeln!(t, "defi court {:?}", parse_auth_challenge(court));

    // SMSG_CHAR_ENUM (Player::BuildEnumData d'AzerothCore).
    for nombre in [0u8, 1, 3] {
        let mut p = Packet::new(0x3B);
        p.write_u8(nombre);
        for c in 0..nombre {
            p.write_u64(0x10 + c as u64);
            p.write_string(&format!("Perso{c}"));
            for _ in 0..9 {
                p.write_u8(rng.suivant() as u8 % 12);
            }
            p.write_u32(12);
            p.write_u32(rng.suivant() % 600);
            for _ in 0..3 {
                p.write_f32(rng.f(-9000.0, 9000.0));
            }
            p.write_u32(0);
            p.write_u32(rng.suivant());
            p.write_u32(rng.suivant());
            p.write_u8(c);
            p.write_u32(rng.suivant() % 30000);
            p.write_u32(rng.suivant() % 80);
            p.write_u32(rng.suivant() % 40);
            for _ in 0..23 {
                p.write_u32(rng.suivant() % 70000);
                p.write_u8(rng.suivant() as u8 % 28);
                p.write_u32(rng.suivant() % 4000);
            }
        }
        let _ = writeln!(t, "char_enum {nombre} : {:?}", parse_char_enum(p));
    }
    let mut v = Packet::new(0x236);
    v.write_u32(571);
    for f in [5800.5f32, 620.25, 640.0, 3.1] {
        v.write_f32(f);
    }
    let _ = writeln!(t, "verify_world {:?}", parse_login_verify_world(v).ok());
    let _ = writeln!(t, "verify_world court {:?}", parse_login_verify_world(Packet::with_data(0x236, vec![1, 2, 3])).is_err());

    // Authentification (logon challenge, proof, liste des royaumes, SRP6).
    for compte in ["JOUEUR", "a", "LONGNOMDECOMPTE"] {
        let _ = writeln!(t, "logon_challenge {compte} {}", hex(&build_logon_challenge(compte, &ClientInfo::default())));
    }
    let a: [u8; 32] = std::array::from_fn(|i| i as u8 * 3);
    let m1: [u8; 20] = std::array::from_fn(|i| 200 - i as u8);
    let _ = writeln!(t, "logon_proof {}", hex(&build_logon_proof(&a, &m1)));
    let _ = writeln!(t, "realm_list_request {}", hex(&build_realm_list_request()));
    let mut r = Packet::new(0);
    r.write_u16(0);
    r.write_u32(0);
    r.write_u16(3);
    for (i, drapeaux) in [0u8, 0x04, 0x02].iter().enumerate() {
        r.write_u8(i as u8);
        r.write_u8(0);
        r.write_u8(*drapeaux);
        r.write_string(&format!("Royaume {i}"));
        r.write_string(&format!("127.0.0.{i}:8085"));
        r.write_f32(0.5 * i as f32);
        r.write_u8(i as u8 + 1);
        r.write_u8(1);
        r.write_u8(i as u8 + 1);
        if drapeaux & 0x04 != 0 {
            r.write_u8(3);
            r.write_u8(3);
            r.write_u8(5);
            r.write_u16(12340);
        }
    }
    let _ = writeln!(t, "realm_list {:?}", parse_realm_list_response(r.data));

    // SRP6 sur le groupe du client (N de 32 octets, g = 7), ephemere fixe.
    let n: Vec<u8> = hex_vers("894B645E89E1535BBDAD5B8B290650530801B18EBFBF5E8FAB3C82872A3E9BB7");
    let mut n_le = n.clone();
    n_le.reverse();
    for (u, mdp) in [("JOUEUR", "MOTDEPASSE"), ("A", "B"), ("TEST", "TEST")] {
        let b: Vec<u8> = (0..32).map(|_| rng.suivant() as u8).collect();
        let sel: Vec<u8> = (0..32).map(|_| rng.suivant() as u8).collect();
        let eph: Vec<u8> = (0..19).map(|_| rng.suivant() as u8).collect();
        let c = Srp6Client::with_ephemeral(u, mdp, &b, &[7], &n_le, &sel, &eph);
        let m2: Vec<u8> = (0..20).map(|_| rng.suivant() as u8).collect();
        let _ = writeln!(t, "srp6 {u} A={} M1={} faux_M2={}", hex(&c.a_public()), hex(&c.m1()), c.verify_server_proof(&m2));
    }
    let _ = writeln!(t, "interleave {}", hex(&sha1_interleave(&(0u8..32).collect::<Vec<_>>())));
    verifier("reseau_socket_auth", &t);
}

fn hex_vers(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

// ---------------------------------------------------------------------------------------------------------------
// Combat : SMSG_SPELLNONMELEEDAMAGELOG et SMSG_PERIODICAURALOG, ecrits comme `Unit::SendSpellNonMeleeDamageLog`
// et `Unit::SendPeriodicAuraLog` d'AzerothCore.

#[test]
fn combat_journaux_de_degats() {
    use crate::world::combat::{parse_periodic_aura_log, parse_spell_damage_log};
    let mut rng = Lcg(7013);
    let mut t = String::new();
    for i in 0..40 {
        let mut p = Packet::new(0x250);
        p.write_packed_guid(0xF130_0000_0000_0000 | rng.suivant() as u64);
        p.write_packed_guid(if i % 3 == 0 { 0x10 } else { rng.suivant() as u64 });
        p.write_u32(rng.suivant() % 70000);
        p.write_u32(rng.suivant() % 20000);
        p.write_u32(if i % 4 == 0 { rng.suivant() % 500 } else { 0 });
        p.write_u8(1 << (rng.suivant() % 7));
        p.write_u32(if i % 5 == 0 { rng.suivant() % 300 } else { 0 });
        p.write_u32(if i % 6 == 0 { rng.suivant() % 300 } else { 0 });
        p.write_u8((i % 2) as u8);
        p.write_u8(0);
        p.write_u32(if i % 7 == 0 { rng.suivant() % 200 } else { 0 });
        p.write_u32([0u32, 0x2, 0x10, 0x20][i % 4]);
        p.write_u8(0);
        let tronque = i % 10 == 9;
        let mut p = Packet::with_data(p.opcode, if tronque { p.data[..p.data.len() / 2].to_vec() } else { p.data });
        let _ = writeln!(t, "degats {i} : {:?}", parse_spell_damage_log(&mut p));
    }
    // (type d'aura, champs) : 3 et 89 degats, 8 et 20 soins, 21 et 24 energie, 64 drain, 77 inconnu.
    for (i, aura) in [3u32, 89, 8, 20, 21, 24, 64, 77, 3, 8].iter().enumerate() {
        for nombre in [1u32, 2] {
            let mut p = Packet::new(0x24E);
            p.write_packed_guid(0xF130_0000_0000_0000 | rng.suivant() as u64);
            p.write_packed_guid(0x20 + i as u64);
            p.write_u32(rng.suivant() % 70000);
            p.write_u32(nombre);
            for _ in 0..nombre {
                p.write_u32(*aura);
                match aura {
                    3 | 89 => {
                        for _ in 0..5 {
                            p.write_u32(rng.suivant() % 3000);
                        }
                        p.write_u8((rng.suivant() % 2) as u8);
                    }
                    8 | 20 => {
                        for _ in 0..3 {
                            p.write_u32(rng.suivant() % 3000);
                        }
                        p.write_u8((rng.suivant() % 2) as u8);
                    }
                    21 | 24 => {
                        p.write_u32(rng.suivant() % 7);
                        p.write_u32(rng.suivant() % 3000);
                    }
                    64 => {
                        p.write_u32(0);
                        p.write_u32(rng.suivant() % 3000);
                        p.write_f32(rng.f(0.5, 2.0));
                    }
                    _ => {}
                }
            }
            let _ = writeln!(t, "periodique {i} aura {aura} x{nombre} : {:?}", parse_periodic_aura_log(&mut p));
        }
    }
    verifier("reseau_combat", &t);
}

// ---------------------------------------------------------------------------------------------------------------
// Mouvement envoye (CMSG_MOVE_*), factions, primitives de paquet.

#[test]
fn mouvement_factions_et_paquets() {
    use crate::world::factions::*;
    use crate::world::movement::*;
    let mut rng = Lcg(2945);
    let mut t = String::new();
    let drapeaux_essai = [0u32, drapeaux::FORWARD, drapeaux::FALLING, drapeaux::SWIMMING | drapeaux::FORWARD, drapeaux::FLYING | drapeaux::CAN_FLY, drapeaux::WALKING | drapeaux::BACKWARD];
    for (i, &d) in drapeaux_essai.iter().enumerate() {
        for transport in [false, true] {
            for saut in [false, true] {
                let info = MovementInfo {
                    time_ms: rng.suivant(),
                    x: rng.f(-9000.0, 9000.0),
                    y: rng.f(-9000.0, 9000.0),
                    z: rng.f(-500.0, 500.0),
                    orientation: rng.f(0.0, 6.28),
                    transport: transport.then(|| TransportMove { guid: 0x1FC0_0000_0000_0042, x: 1.5, y: -2.0, z: 0.25, orientation: 3.0, time_ms: if i % 2 == 0 { 0 } else { 777 } }),
                    flags: d,
                    fall_time_ms: rng.suivant() % 3000,
                    saut: saut.then(|| Saut { vitesse_z: -7.5, sin: 0.6, cos: 0.8, vitesse_xy: 7.0 }),
                };
                let p = build_movement_packet(0xEE, 0x0000_0000_0000_0010 + i as u64, info);
                let _ = writeln!(t, "mouvement {i} {transport} {saut} {}", hex(&p.data));
                let _ = writeln!(t, "  avec_flags {}", hex(&{
                    let mut q = Packet::new(0);
                    write_movement_info_avec_flags(&mut q, info, 0x0000_0800);
                    q.data
                }));
                let _ = writeln!(t, "  spline_done {}", hex(&build_spline_done(0x10, info, 9).data));
                let _ = writeln!(t, "  vol {} {}", hex(&build_accuse_de_vol(0x10, 3, info, true).data), hex(&build_accuse_de_vol(0x10, 4, info, false).data));
            }
        }
    }
    let _ = writeln!(t, "teleport_ack {}", hex(&build_teleport_ack(0x10, 5, 123456).data));

    // Rangs de reputation.
    let mut v = -50_000i32;
    while v <= 50_000 {
        let _ = writeln!(t, "rang {v} {:?}", standing_for(v));
        v += 250;
    }
    for r in REPUTATION_STANDINGS {
        for v in [r.floor - 1, r.floor, r.ceiling, r.ceiling + 1] {
            let _ = writeln!(t, "borne {v} {:?}", standing_for(v));
        }
    }
    let mut p = Packet::new(0x122);
    p.write_u32(128);
    for _ in 0..128 {
        p.write_u8((rng.suivant() % 128) as u8);
        p.write_u32(rng.suivant().wrapping_sub(u32::MAX / 2) % 90_000);
    }
    let _ = writeln!(t, "initialize {:?}", parse_initialize_factions(&p));
    let mut s = Packet::new(0x124);
    s.write_f32(0.0);
    s.write_u8(0);
    s.write_u32(3);
    for k in 0..3 {
        s.write_u32(k * 11);
        s.write_u32((k * 1000) as u32);
    }
    let _ = writeln!(t, "set_standing {:?}", parse_set_faction_standing(&s));
    let mut f = Packet::new(0x125);
    f.write_u32(7);
    f.write_u8(1);
    let _ = writeln!(t, "set_flag {:?}", parse_set_faction_flag(&f));
    let _ = writeln!(t, "at_war {} {}", hex(&build_set_faction_at_war(12, true).data), hex(&build_set_faction_inactive(12, false).data));
    let _ = writeln!(t, "watched {} {}", hex(&build_set_watched_faction(Some(5)).data), hex(&build_set_watched_faction(None).data));

    // Primitives de paquet : GUID packes, lectures au-dela de la fin.
    for g in [0u64, 1, 0xFF, 0x100, 0xF130_0000_0000_1234, u64::MAX, 0x0000_FF00_0000_00FF] {
        let mut p = Packet::new(0);
        p.write_packed_guid(g);
        let mut q = Packet::with_data(0, p.data.clone());
        let _ = writeln!(t, "guid {g:016x} {} -> {:016x} complet {}", hex(&p.data), q.read_packed_guid(), Packet::with_data(0, p.data.clone()).has_full_packed_guid());
    }
    let mut q = Packet::with_data(0, vec![1, 2, 3]);
    let _ = writeln!(t, "fin {} {} {} {:?} {} {}", q.read_u16(), q.read_u32(), q.read_u8(), q.read_string(), q.remaining(), q.est_tronque());
    let mut q = Packet::with_data(0, b"abc\0def".to_vec());
    let _ = writeln!(t, "chaines {:?} {:?} {}", q.read_string(), q.read_string(), q.read_f32());
    verifier("reseau_mouvement_factions_paquets", &t);
}
