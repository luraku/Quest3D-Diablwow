// TSK-009 : verification de patch-N.mpq (949 .adt + 1 .wdt) via le lecteur MPQ
// independant quest3d_mpq::MpqArchive, avant integration client.
// Usage: cargo run --bin verify_patch -- <chemin.mpq>
use quest3d_formats::adt::AdtTile;
use quest3d_mpq::MpqArchive;
use std::path::Path;

fn main() {
    let args: Vec<String> = quest3d_plateforme::env::args().collect();
    if args.len() < 2 {
        eprintln!("usage: {} <chemin.mpq>", args[0]);
        std::process::exit(2);
    }
    let path = Path::new(&args[1]);
    let mpq = MpqArchive::open(path).expect("ouverture MPQ");

    assert!(mpq.has_file("World\\Maps\\Madere\\Madere.wdt"), "Madere.wdt absent");
    let wdt = mpq
        .read_file("World\\Maps\\Madere\\Madere.wdt")
        .expect("lecture wdt")
        .expect("wdt manquant");
    println!("Madere.wdt lu depuis l'archive: {} octets", wdt.len());

    let mut checked = 0;
    for ty in 0..64 {
        for tx in 0..64 {
            let name = format!("World\\Maps\\Madere\\Madere_{tx}_{ty}.adt");
            if !mpq.has_file(&name) {
                continue;
            }
            let bytes = mpq.read_file(&name).unwrap().unwrap();
            let adt = AdtTile::parse(&bytes).unwrap_or_else(|e| panic!("parse {name} echoue: {e:?}"));
            assert_eq!(adt.chunks.len(), 256, "{name}: 256 chunks attendus");
            checked += 1;
        }
    }
    println!("{checked} tuiles .adt lues et parsees avec succes depuis l'archive.");
    println!("\n✅ Validation OK : patch-N.mpq contient un jeu de tuiles ADT/WDT valide et lisible.");
}
