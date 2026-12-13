// TSK-1062 -- modele d'un affichage de GameObjectDisplayInfo.dbc.
// Usage : cargo run --release -p quest3d-mpq --example tsk1062_affichage_objet -- <Data> <id>...
use quest3d_mpq::MpqSet;
use quest3d_formats::dbc::DbcTable;
use std::path::Path;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let d = Path::new(&a[1]);
    let enus = d.join("enUS");
    let extra: Vec<&Path> = if enus.is_dir() { vec![enus.as_path()] } else { vec![] };
    let mpq = MpqSet::open(d, &extra).expect("MpqSet");
    let t = DbcTable::parse(&mpq.read(r"DBFilesClient\GameObjectDisplayInfo.dbc").unwrap()).unwrap();
    for s in &a[2..] {
        let id: u32 = s.parse().unwrap();
        match t.get_row(id) { Some(r) => println!("{id} : {}", r.get_string(1)), None => println!("{id} : absent") }
    }
}
// (suite) : si QUEST3D_M2 est pose, decrit ce modele.
fn _rien() {}
