// TSK-764 -- trous du terrain : combien de chunks ont un masque de trous (bas ou haute resolution) ?
// Usage : cargo run --release -p quest3d-mpq --example tsk764_trous -- <dossier Data> <Continent> <tx> <ty>...
use quest3d_mpq::MpqSet;
use quest3d_formats::adt::AdtTile;
use std::path::Path;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let main_dir = Path::new(&a[1]);
    let enus = main_dir.join("enUS");
    let extra: Vec<&Path> = if enus.is_dir() { vec![enus.as_path()] } else { vec![] };
    let mpq = MpqSet::open(main_dir, &extra).expect("MpqSet");
    let cont = &a[2];
    for p in a[3..].chunks(2) {
        let chemin = format!(r"World\Maps\{cont}\{cont}_{}_{}.adt", p[0], p[1]);
        let Some(o) = mpq.read(&chemin) else { println!("{chemin} : absent"); continue };
        let t = AdtTile::parse(&o).expect("parse");
        let (mut bas, mut haute, mut deux) = (0, 0, 0);
        for c in &t.chunks {
            let hr = c.flags & 0x10000 != 0;
            if c.holes != 0 { bas += 1 }
            if hr { haute += 1 }
            if hr && c.holes != 0 { deux += 1 }
        }
        println!("{chemin} : {} chunks ; masque bas non nul : {bas} ; drapeau haute resolution (0x10000) : {haute} ; les deux : {deux}", t.chunks.len());
    }
}
