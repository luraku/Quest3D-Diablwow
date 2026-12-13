//! TSK-1141 -- grilles de liquide (MLIQ) de chaque groupe d'un WMO : type, coin, taille, cases non masquees.
//! Usage : cargo run --release -p quest3d-mpq --example tsk1141_liquides_wmo -- <dossier Data> <chemin WMO>
use quest3d_mpq::MpqSet;
use quest3d_formats::{wmo::WmoRoot, wmo_liquid::{grilles_du_groupe, LIQUID_TILE}};
use std::path::Path;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let d = Path::new(&a[1]);
    let enus = d.join("enUS");
    let extra: Vec<&Path> = if enus.is_dir() { vec![enus.as_path()] } else { vec![] };
    let mpq = MpqSet::open(d, &extra).expect("MpqSet");
    let racine = WmoRoot::parse(&mpq.read(&a[2]).expect("racine")).expect("parse");
    for g in 0..racine.group_infos.len() {
        let Some(o) = mpq.read(&WmoRoot::group_filename(&a[2], g)) else { continue };
        for l in grilles_du_groupe(&o) {
            // Case dessinee : 4 bits bas differents de 0xF (0xF = pas de liquide).
            let pleines = l.flags.iter().filter(|f| **f & 0x0F != 0x0F).count();
            let (lo, hi) = l.heights.iter().fold((f32::MAX, f32::MIN), |(a, b), h| (a.min(*h), b.max(*h)));
            println!("groupe {g:3} {:6} base ({:.1}, {:.1}, {:.1}) {}x{} cases ({:.0}x{:.0} m), {pleines} dessinees, hauteurs [{lo:.1}, {hi:.1}]",
                l.kind, l.base[0], l.base[1], l.base[2], l.xt, l.yt, l.xt as f32 * LIQUID_TILE, l.yt as f32 * LIQUID_TILE);
        }
    }
}
