// TSK-781 -- recharge (RecoveryTime) et temps de lancement de sorts, lus dans Spell.dbc du client.
// Usage : cargo run --release -p quest3d-mpq --example tsk781_recharge_sorts -- <dossier Data> <sort>...
use quest3d_mpq::MpqSet;
use quest3d_formats::dbc::DbcTable;
use std::path::Path;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let main_dir = Path::new(&a[1]);
    let enus = main_dir.join("enUS");
    let extra: Vec<&Path> = if enus.is_dir() { vec![enus.as_path()] } else { vec![] };
    let mpq = MpqSet::open(main_dir, &extra).expect("MpqSet");
    let t = DbcTable::parse(&mpq.read(r"DBFilesClient\Spell.dbc").expect("Spell.dbc")).expect("parse");
    println!("Spell.dbc : {} colonnes, {} lignes", t.field_count, t.record_count);
    for s in &a[2..] {
        let id: u32 = s.parse().unwrap();
        let Some(r) = t.get_row(id) else { println!("{id} : absent"); continue };
        let cols: Vec<String> = (25..34).map(|c| format!("[{c}]={}", r.get_u32(c))).collect();
        println!("{id} : {}", cols.join(" "));
    }
}
