// TSK-742 -- couches MH2O d'une tuile : une ligne par couche et par MCNK.
// Usage : cargo run --release -p quest3d-mpq --example tsk742_couches_eau -- <dossier Data> <Continent> <tx> <ty> [ix iy]
use quest3d_mpq::MpqSet;
use quest3d_formats::adt_water::parse_mh2o;
use std::path::Path;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let main_dir = Path::new(&a[1]);
    let enus = main_dir.join("enUS");
    let extra: Vec<&Path> = if enus.is_dir() { vec![enus.as_path()] } else { vec![] };
    let mpq = MpqSet::open(main_dir, &extra).expect("MpqSet");
    let chemin = format!(r"World\Maps\{0}\{0}_{1}_{2}.adt", a[2], a[3], a[4]);
    let Some(o) = mpq.read(&chemin) else { println!("{chemin} : absent"); return };
    let filtre = a.get(5).zip(a.get(6)).and_then(|(x, y)| Some((x.parse::<usize>().ok()?, y.parse::<usize>().ok()?)));
    let couches = parse_mh2o(&o).expect("mh2o");
    println!("{chemin} : {} couches", couches.len());
    for c in couches {
        if filtre.is_some_and(|f| f != (c.ix, c.iy)) { continue; }
        let (lo, hi) = c.vheights.iter().fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
        println!("mcnk({},{}) couche {} type {} ({}) rect {:?} masque {:#018x} hauteurs [{lo:.1},{hi:.1}] n={}", c.ix, c.iy, c.layer, c.liquid_id, c.kind, c.rect, c.mask, c.vheights.len());
    }
}
