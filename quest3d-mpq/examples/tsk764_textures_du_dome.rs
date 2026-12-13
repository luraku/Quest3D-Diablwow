// TSK-764 -- les textures du dôme de Dalaran sont-elles lisibles dans le client monté ?
// Usage : cargo run -p quest3d-mpq --example tsk764_textures_du_dome -- <dossier Data>
use quest3d_mpq::MpqSet;
use std::path::Path;

fn main() {
    let dir = std::env::args().nth(1).expect("dossier Data");
    let main_dir = Path::new(&dir);
    let enus = main_dir.join("enUS");
    let extra: Vec<&Path> = if enus.is_dir() { vec![enus.as_path()] } else { vec![] };
    let mpq = MpqSet::open(main_dir, &extra).expect("MpqSet");
    for nom in ["DALARAN_CRATERDOME.M2", "DOME_RING.BLP", "DOME_SMOKE01.BLP", "DOME_SMOKE02.BLP", "DOME_SMOKE03.BLP", "DOME_CAUSTIC.BLP"] {
        let chemin = format!("WORLD\\EXPANSION02\\DOODADS\\DALARAN\\{nom}");
        match mpq.read(&chemin) {
            Some(b) => println!("TROUVE {nom} : {} octets", b.len()),
            None => println!("ABSENT {nom}"),
        }
    }
}
