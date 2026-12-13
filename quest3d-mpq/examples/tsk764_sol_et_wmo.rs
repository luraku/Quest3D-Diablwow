// TSK-764 -- hauteur du sol (MCVT) contre placements de WMO d'une tuile.
// Usage : cargo run --release -p quest3d-mpq --example tsk764_sol_et_wmo -- <dossier Data> <Continent> <tx> <ty>
use quest3d_mpq::MpqSet;
use quest3d_formats::adt::AdtTile;
use std::path::Path;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let main_dir = Path::new(&a[1]);
    let enus = main_dir.join("enUS");
    let extra: Vec<&Path> = if enus.is_dir() { vec![enus.as_path()] } else { vec![] };
    let mpq = MpqSet::open(main_dir, &extra).expect("MpqSet");
    let chemin = format!(r"World\Maps\{0}\{0}_{1}_{2}.adt", a[2], a[3], a[4]);
    let Some(o) = mpq.read(&chemin) else { println!("{chemin} : absent"); return };
    let t = AdtTile::parse(&o).expect("parse");
    let (mut mn, mut mx) = (f32::MAX, f32::MIN);
    let mut vides = 0;
    for c in &t.chunks {
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for h in c.heights { lo = lo.min(c.position[2] + h); hi = hi.max(c.position[2] + h); }
        if c.heights.iter().all(|h| *h == 0.0) { vides += 1 }
        mn = mn.min(lo); mx = mx.max(hi);
    }
    println!("{chemin} : {} chunks ({vides} a hauteurs toutes nulles), sol z {mn:.1} .. {mx:.1}", t.chunks.len());
    for w in &t.wmo_placements {
        println!("WMO {} pos=({:.0},{:.0},{:.0}) rot=({:.0},{:.0},{:.0}) echelle={} ext_z=[{:.0},{:.0}] ext_x=[{:.0},{:.0}] ext_y=[{:.0},{:.0}]",
            t.wmo_names.get(w.name_id as usize).map(|s| s.as_str()).unwrap_or("?"),
            w.position[0], w.position[1], w.position[2], w.rotation[0], w.rotation[1], w.rotation[2], w.scale,
            w.extent_lower[2], w.extent_upper[2], w.extent_lower[0], w.extent_upper[0], w.extent_lower[1], w.extent_upper[1]);
    }
    if let (Some(px), Some(py)) = (a.get(5).and_then(|v| v.parse::<f32>().ok()), a.get(6).and_then(|v| v.parse::<f32>().ok())) {
        // chunks dans 40 yards du point (monde X nord, Y ouest-negatif)
        for c in &t.chunks {
            let (cx, cy) = (c.position[1], c.position[0]);
            if ((cx - px).abs() < 60.0 && (cy - py).abs() < 60.0) || ((cy - px).abs() < 60.0 && (cx - py).abs() < 60.0) || c.heights.iter().all(|h| *h == 0.0) {
                let lo = c.heights.iter().cloned().fold(f32::MAX, f32::min);
                let hi = c.heights.iter().cloned().fold(f32::MIN, f32::max);
                println!("chunk ({},{}) pos=({:.0},{:.0},{:.1}) holes={:#x} flags={:#x} hauteurs rel [{lo:.1},{hi:.1}] couches={:?}", c.index_x, c.index_y, c.position[0], c.position[1], c.position[2], c.holes, c.flags, c.layers.iter().map(|l| t.textures.get(l.texture_id as usize).cloned().unwrap_or_default()).collect::<Vec<_>>());
            }
        }
    }
}
