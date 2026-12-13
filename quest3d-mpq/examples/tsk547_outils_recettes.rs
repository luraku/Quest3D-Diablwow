// TSK-547 -- colonnes non nulles de Spell.dbc pour des recettes (forge, outils), et noms de
// SpellFocusObject.dbc / TotemCategory.dbc.
// Usage : cargo run --release -p quest3d-mpq --example tsk547_outils_recettes -- <dossier Data> <sort>...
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
    println!("Spell.dbc : {} colonnes", t.field_count);
    for s in &a[2..] {
        let id: u32 = s.parse().unwrap();
        let Some(r) = t.get_row(id) else { println!("{id} : absent"); continue };
        let cols: Vec<String> = (0..t.field_count as usize).filter(|&c| r.get_u32(c) != 0 && !(136..=220).contains(&c)).map(|c| format!("[{c}]={}", r.get_u32(c))).collect();
        println!("{id} : {}", cols.join(" "));
        let hauts: Vec<String> = (200..t.field_count as usize).filter(|&c| r.get_u32(c) != 0).map(|c| format!("[{c}]={}", r.get_u32(c))).collect();
        println!("   >=200 : {}", hauts.join(" "));
    }
    for nom in ["SpellFocusObject.dbc", "TotemCategory.dbc"] {
        let d = DbcTable::parse(&mpq.read(&format!("DBFilesClient\\{nom}")).expect(nom)).expect("parse");
        let l: Vec<String> = (0..d.record_count).filter_map(|i| d.get_row_by_index(i)).take(40).map(|r| format!("{}={} [{}/{}]", r.get_u32(0), r.get_string(1), r.get_u32(d.field_count as usize - 2), r.get_u32(d.field_count as usize - 1))).collect();
        println!("{nom} ({} col) : {}", d.field_count, l.join(", "));
    }
}
