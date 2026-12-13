#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
// TSK-294 (diagnostic) : vérifie si une tuile ADT du continent Azeroth
// (Eastern Kingdoms) est lisible depuis l'ensemble MPQ monté, pour trancher
// si l'absence signalée par adt_loader.rs est un vrai trou de données côté
// client "Wotlk - Madere" ou un faux négatif du lecteur.
// Usage: cargo run --bin check_azeroth_tile -- <data_dir> <tx> <ty>
use quest3d_mpq::MpqSet;
use std::path::Path;

fn main() {
    let args: Vec<String> = quest3d_plateforme::env::args().collect();
    let defaut = quest3d_mpq::wow("clients/Wotlk - Madere/Data");
    let data_dir = args.get(1).map(String::as_str).unwrap_or(&defaut);
    let tx: u32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(51);
    let ty: u32 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(31);

    let main_dir = Path::new(data_dir);
    let mut extra_dirs = Vec::new();
    for loc in &["enUS", "frFR", "deDE", "esES", "ruRU"] {
        let loc_dir = main_dir.join(loc);
        if loc_dir.existe() && loc_dir.est_dossier() {
            extra_dirs.push(loc_dir);
        }
    }

    let mpq = MpqSet::open(main_dir, &extra_dirs).expect("ouverture MpqSet");
    println!("MpqSet ouvert depuis {data_dir} : {} archives", mpq.archive_count());

    let variants = [
        format!(r"World\Maps\Azeroth\Azeroth_{tx}_{ty}.adt"),
        format!("World/Maps/Azeroth/Azeroth_{tx}_{ty}.adt"),
        format!(r"world\maps\azeroth\Azeroth_{tx}_{ty}.adt"),
    ];
    for v in &variants {
        match mpq.read(v) {
            Some(bytes) => println!("TROUVE  : {v} ({} octets)", bytes.len()),
            None => println!("ABSENT  : {v}"),
        }
    }

    // Vérifie aussi le WDT du continent (devrait exister si le continent est jouable du tout)
    for v in [r"World\Maps\Azeroth\Azeroth.wdt", "World/Maps/Azeroth/Azeroth.wdt"] {
        match mpq.read(v) {
            Some(bytes) => println!("TROUVE  : {v} ({} octets)", bytes.len()),
            None => println!("ABSENT  : {v}"),
        }
    }

    // Contrôle négatif : une tuile Kalimdor connue, pour comparer.
    match mpq.read(r"World\Maps\Kalimdor\Kalimdor_10_28.adt") {
        Some(bytes) => println!("TROUVE  (contrôle Kalimdor) : {} octets", bytes.len()),
        None => println!("ABSENT  (contrôle Kalimdor)"),
    }
}
