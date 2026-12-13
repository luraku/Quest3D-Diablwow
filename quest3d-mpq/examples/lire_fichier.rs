//! Ecrit sur la sortie standard un fichier du client (MPQ) : `lire_fichier <Data> <chemin>`.
use std::io::Write;
use std::path::Path;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let d = Path::new(&a[1]);
    let enus = d.join("enUS");
    let extra: Vec<&Path> = if enus.is_dir() { vec![enus.as_path()] } else { vec![] };
    let mpq = quest3d_mpq::MpqSet::open(d, &extra).expect("MpqSet");
    let o = mpq.read(&a[2]).expect("fichier absent");
    std::io::stdout().write_all(&o).unwrap();
}
