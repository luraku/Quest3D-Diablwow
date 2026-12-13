// TSK-1062 -- jeux de decors d'un WMO et modeles de chaque jeu.
use quest3d_mpq::MpqSet;
use quest3d_formats::wmo::WmoRoot;
use std::collections::BTreeMap;
use std::path::Path;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let d = Path::new(&a[1]);
    let enus = d.join("enUS");
    let extra: Vec<&Path> = if enus.is_dir() { vec![enus.as_path()] } else { vec![] };
    let mpq = MpqSet::open(d, &extra).expect("MpqSet");
    let r = WmoRoot::parse(&mpq.read(&a[2]).expect("wmo")).expect("parse");
    for (i, s) in r.doodad_sets.iter().enumerate() {
        let mut n: BTreeMap<String, usize> = BTreeMap::new();
        for dd in r.get_doodads_for_set(i) { *n.entry(dd.model_path.rsplit(['\\', '/']).next().unwrap_or("").to_uppercase()).or_default() += 1; }
        println!("jeu {i} {:?} : {:?}", s.name, n);
    }
}
