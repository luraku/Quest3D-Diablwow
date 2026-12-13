//! TSK-1336 : une tuile ADT absente du client local (blocs a zero, jeu pendant le telechargement) se lit-elle sur le CDN
//! de Blizzard, au meme build ? `cargo run -p quest3d-donnees-modernes --example tsk1336_tuile_cdn -- [fdid...]`
use quest3d_casc::cdn::CascRemoteStorage;

fn main() {
    let fdids: Vec<u32> = std::env::args().skip(1).filter_map(|a| a.parse().ok()).collect();
    let fdids = if fdids.is_empty() { vec![777517, 777522, 775971] } else { fdids };
    let s = CascRemoteStorage::open("wow", "eu", None).expect("stockage CDN");
    println!("{} {} (build {}) : root {} fichiers", s.product(), s.version_name(), s.build_id(), s.root_file_count());
    for f in fdids {
        match s.read_by_file_data_id(f) {
            Ok(o) => println!("fdid {f} : {} octets, en-tete {:?}", o.len(), String::from_utf8_lossy(&o[..4.min(o.len())])),
            Err(e) => println!("fdid {f} : echec {e}"),
        }
    }
}
