use quest3d_net as net;
use num_bigint::BigUint;
use sha1::{Digest, Sha1};

const N_HEX: &str = "894B645E89E1535BBDAD5B8B290650530801B18EBFBF5E8FAB3C82872A3E9BB7";

fn main() {
    let args: Vec<String> = quest3d_plateforme::env::args().collect();
    if args.len() >= 4 && args[1] == "--generate-verifier" {
        let username = args[2].to_uppercase();
        let password = args[3].to_uppercase();
        let mut salt = [0u8; 32];
        for (i, b) in salt.iter_mut().enumerate() {
            *b = ((i * 37 + 13) % 255) as u8;
        }

        let mut auth_ident = Sha1::new();
        auth_ident.update(format!("{}:{}", username, password).as_bytes());
        let p_hash = auth_ident.finalize();

        let mut s_hash = Sha1::new();
        s_hash.update(salt);
        s_hash.update(p_hash);
        let x_bytes = s_hash.finalize();
        let x = BigUint::from_bytes_le(&x_bytes);

        let n_bytes = hex_to_bytes(N_HEX);
        let n = BigUint::from_bytes_be(&n_bytes);
        let g = BigUint::from(7u32);

        let verifier = g.modpow(&x, &n);
        let mut v_bytes = verifier.to_bytes_le();
        while v_bytes.len() < 32 {
            v_bytes.push(0);
        }

        let salt_hex = bytes_to_hex(&salt);
        let verifier_hex = bytes_to_hex(&v_bytes);

        println!("SQL command:");
        println!("UPDATE acore_auth.account SET salt = UNHEX('{salt_hex}'), verifier = UNHEX('{verifier_hex}') WHERE username = '{username}';");
        return;
    }

    if args.len() != 5 {
        eprintln!("usage: {} <host> <port> <username> <password>", args[0]);
        eprintln!("   or: {} --generate-verifier <username> <password>", args[0]);
        std::process::exit(2);
    }
    let host = &args[1];
    let port: u16 = args[2].parse().expect("port invalide");
    let username = &args[3];
    let password = &args[4];

    println!("Connexion à {host}:{port}...");
    match net::auth::handler::authenticate(host, port, username, password) {
        Ok(session) => {
            println!("Authentification réussie -- session key ({} octets)", session.session_key.len());
            println!("{} realm(s) reçu(s) :", session.realms.len());
            for realm in &session.realms {
                println!(
                    "  - {} ({}) pop={:.2} chars={} id={} flags=0x{:02X} lock={}",
                    realm.name, realm.address, realm.population, realm.characters, realm.id, realm.flags, realm.lock
                );
            }
        }
        Err(e) => {
            eprintln!("Échec de l'authentification : {e}");
            std::process::exit(1);
        }
    }
}

fn hex_to_bytes(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02X}", b)).collect()
}
