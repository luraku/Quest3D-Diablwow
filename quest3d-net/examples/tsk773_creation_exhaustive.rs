// TSK-773 -- creation exhaustive sans fenetre : pour chaque combinaison race x classe presente dans
// la table `playercreateinfo` du serveur (verite du serveur), tente CMSG_CHAR_CREATE puis supprime
// aussitot le personnage cree ; un succes est attendu, sinon ECART.
// Les combinaisons absentes de la table ne sont PAS tentees : AzerothCore les traite comme une
// tentative de triche (« Possible hacking-attempt », journal du serveur) et coupe la connexion.
// Ne supprime QUE le personnage cree juste avant, jamais un autre (nom `Qatest...` + GUID verifies).
// Usage : cargo run -p quest3d-net --example tsk773_creation_exhaustive -- \
//   <hote> <port_auth> <port_monde_ignore> <compte> <mot_de_passe> [royaume]
use quest3d_net as net;
use net::world::{socket, CharCreateRequest, CharCreateResult, CharDeleteResult};

/// `SELECT race, GROUP_CONCAT(class) FROM playercreateinfo GROUP BY race` (acore_world, 2026-10-06).
const ATTENDU: [(u8, &[u8]); 10] = [
    (1, &[1, 2, 4, 5, 6, 8, 9]),
    (2, &[1, 3, 4, 6, 7, 9]),
    (3, &[1, 2, 3, 4, 5, 6]),
    (4, &[1, 3, 4, 5, 6, 11]),
    (5, &[1, 4, 5, 6, 8, 9]),
    (6, &[1, 3, 6, 7, 11]),
    (7, &[1, 4, 6, 8, 9]),
    (8, &[1, 3, 4, 5, 6, 7, 8]),
    (10, &[2, 3, 4, 5, 6, 8, 9]),
    (11, &[1, 2, 3, 5, 6, 7, 8]),
];
const CLASSES: [u8; 10] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 11];

fn nom(i: usize) -> String {
    let mut n = i + 1;
    let mut s = String::new();
    while n > 0 {
        s.insert(0, (b'a' + ((n - 1) % 26) as u8) as char);
        n = (n - 1) / 26;
    }
    format!("Qatest{s}")
}

/// Personnages laisses par un essai precedent interrompu : `Qatest` + 1 ou 2 lettres, niveau 1.
fn est_un_reste_de_cet_outil(c: &socket::CharacterSummary) -> bool {
    c.name.strip_prefix("Qatest").map(|r| (1..=2).contains(&r.len()) && r.chars().all(|ch| ch.is_ascii_lowercase())).unwrap_or(false)
        && c.level == 1
}

fn connecter(hote: &str, port: u16, compte: &str, cle: &[u8], royaume: u32) -> socket::PendingWorldSession {
    socket::connect_and_enum(hote, port, compte, cle, royaume).expect("connexion monde")
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 6 {
        eprintln!("usage: {} <hote> <port_auth> <port_monde_ignore> <compte> <mdp> [royaume]", a[0]);
        std::process::exit(2);
    }
    let session = net::auth::handler::authenticate(&a[1], a[2].parse().unwrap(), &a[4], &a[5]).expect("auth");
    let realm = &session.realms[a.get(6).map(|s| s.parse().unwrap()).unwrap_or(0)];
    let (hote, port) = realm.address.rsplit_once(':').map(|(h, p)| (h.to_string(), p.parse::<u16>().unwrap())).expect("adresse");
    let mut pending = connecter(&hote, port, &a[4], &session.session_key, realm.id as u32);
    // Menage : restes d'un essai interrompu (jamais un autre personnage).
    for c in pending.characters.clone().into_iter().filter(est_un_reste_de_cet_outil) {
        println!("menage : suppression du reste {} (guid {:#x})", c.name, c.guid);
        let _ = pending.delete_character(c.guid);
    }
    pending.refresh_char_enum().expect("enum");
    let avant = pending.characters.len();
    if std::env::var("MENAGE_SEUL").is_ok() {
        println!("menage seul : {avant} personnage(s) restant(s) sur le compte");
        return;
    }
    // GARDER=race:classe:nom : cree un seul personnage (nom `Qatest` + 1 ou 2 lettres) et le garde,
    // pour un essai en jeu (cinematique d'introduction, arrivee) ; `menage` le supprimera ensuite.
    if let Ok(g) = std::env::var("GARDER") {
        let p: Vec<&str> = g.split(':').collect();
        let req = CharCreateRequest { name: p[2].to_string(), race: p[0].parse().unwrap(), class: p[1].parse().unwrap(), gender: 0, skin: 0, face: 0, hair_style: 0, hair_color: 0, facial_hair: 0 };
        println!("creation de {} : {:?}", req.name, pending.create_character(&req).expect("reseau"));
        return;
    }
    println!("royaume '{}' : {} personnage(s) sur le compte avant l'essai", realm.name, avant);
    if avant >= 9 {
        eprintln!("trop de personnages pour essayer (limite 10) : libere de la place d'abord");
        std::process::exit(3);
    }
    let (mut ok, mut ecarts, mut essais) = (0usize, 0usize, 0usize);
    let mut idx = 0usize;
    for (race, valides) in ATTENDU {
        let mut ligne = format!("race {race:>2} :");
        for classe in CLASSES {
            if !valides.contains(&classe) {
                ligne += &format!(" {classe}-");
                continue;
            }
            let n = nom(idx);
            idx += 1;
            essais += 1;
            let req = CharCreateRequest { name: n.clone(), race, class: classe, gender: 0, skin: 0, face: 0, hair_style: 0, hair_color: 0, facial_hair: 0 };
            std::thread::sleep(std::time::Duration::from_millis(400));
            // Le serveur peut couper la connexion (limite de debit) : on se reconnecte et on regarde
            // si le personnage existe, au lieu de supposer.
            let res = match pending.create_character(&req) {
                Ok(r) => r,
                Err(e) => {
                    eprintln!("  (connexion perdue a la creation de {n} : {e:?} ; reconnexion)");
                    std::thread::sleep(std::time::Duration::from_secs(2));
                    pending = connecter(&hote, port, &a[4], &session.session_key, realm.id as u32);
                    if pending.characters.iter().any(|c| c.name == n) { CharCreateResult::Success } else { CharCreateResult::Other(0xFF) }
                }
            };
            let reussi = res == CharCreateResult::Success;
            if reussi {
                std::thread::sleep(std::time::Duration::from_millis(400));
                if pending.refresh_char_enum().is_err() {
                    eprintln!("  (connexion perdue apres la creation de {n} ; reconnexion)");
                    std::thread::sleep(std::time::Duration::from_secs(2));
                    pending = connecter(&hote, port, &a[4], &session.session_key, realm.id as u32);
                }
                if let Some(c) = pending.characters.iter().find(|c| c.name == n && n.starts_with("Qatest")).cloned() {
                    match pending.delete_character(c.guid) {
                        Ok(CharDeleteResult::Success) => {}
                        autre => eprintln!("  ! suppression de {n} : {autre:?} (a supprimer a la main)"),
                    }
                } else {
                    eprintln!("  ! {n} cree mais introuvable dans la liste");
                }
            }
            if reussi {
                ok += 1;
                ligne += &format!(" {classe}+");
            } else {
                ecarts += 1;
                ligne += &format!(" {classe}!!({res:?})");
            }
        }
        println!("{ligne}");
    }
    pending.refresh_char_enum().expect("enum");
    println!("{essais} essais : {ok} crees puis supprimes, {ecarts} ecart(s) ; personnages sur le compte apres : {} (avant : {avant})", pending.characters.len());
    println!("legende : N+ = classe N creee puis supprimee, N- = combinaison absente de playercreateinfo, non tentee");
}
