//! TSK-1336 : liste les cartes d'un `Map.db2` par type d'instance (0 monde, 1 donjon, 2 raid, 3 champ de bataille,
//! 4 arene, 5 scenario), pour choisir les cartes dont generer les mmaps. Sans fenetre.
//!   cargo run -p quest3d-donnees-modernes --example tsk1336_cartes_par_type -- <Map.db2> <Map.dbd> <build> [types...]
use quest3d_formats::dbd::{Schema, Table};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (db2, dbd, build) = (&a[0], &a[1], &a[2]);
    let types: Vec<u32> = a[3..].iter().filter_map(|t| t.parse().ok()).collect();
    let schema = Schema::pour_le_build(&std::fs::read_to_string(dbd).expect("dbd"), build).expect("bloc du build");
    let t = Table::lire(&std::fs::read(db2).expect("Map.db2"), &schema).expect("Map.db2 lisible");
    let mut compte = [0usize; 8];
    let mut ids = Vec::new();
    for l in 0..t.len() {
        let ty = t.val(l, "InstanceType", 0);
        compte[(ty as usize).min(7)] += 1;
        if types.contains(&ty) {
            ids.push(t.id(l));
        }
    }
    eprintln!("{} cartes ; par type (0 monde, 1 donjon, 2 raid, 3 BG, 4 arene, 5 scenario) : {:?}", t.len(), &compte[..6]);
    ids.sort();
    println!("{}", ids.iter().map(u32::to_string).collect::<Vec<_>>().join(" "));
}
