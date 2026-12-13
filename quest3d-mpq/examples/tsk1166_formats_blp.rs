//! TSK-1166 : part des BLP non compresses (partis en RGBA8 sur le GPU) dans le client, par dossier,
//! en nombre et en memoire GPU (niveau 0 + mipmaps, ~4/3).
//! `tsk1166_formats_blp <Data>`
use std::collections::BTreeMap;
use std::path::Path;

use quest3d_formats::blp::{BlpFormat, BlpImage};
use quest3d_mpq::MpqSet;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let d = Path::new(&a[1]);
    let enus = d.join("enUS");
    let extra: Vec<&Path> = if enus.is_dir() { vec![enus.as_path()] } else { vec![] };
    let mpq = MpqSet::open(d, &extra).expect("MpqSet");
    // (nombre, octets GPU) par (dossier, compresse ?)
    let mut par: BTreeMap<(String, bool), (u64, u64)> = BTreeMap::new();
    let mut gains_bc7 = 0u64;
    for nom in mpq.liste_des_fichiers().iter().filter(|n| n.to_ascii_lowercase().ends_with(".blp")) {
        let Some(o) = mpq.read(nom) else { continue };
        let Ok(b) = BlpImage::parse(&o) else { continue };
        let pixels = b.width as u64 * b.height as u64;
        let (compresse, octets) = match b.format {
            BlpFormat::Dxt1 => (true, pixels / 2),
            BlpFormat::Dxt3 | BlpFormat::Dxt5 => (true, pixels),
            BlpFormat::Rgba8 => {
                // En BC7 : 1 octet par pixel au lieu de 4.
                gains_bc7 += pixels * 3 * 4 / 3;
                (false, pixels * 4)
            }
        };
        let dossier = nom.split(['\\', '/']).next().unwrap_or("").to_ascii_lowercase();
        let e = par.entry((dossier, compresse)).or_default();
        e.0 += 1;
        e.1 += octets * 4 / 3;
    }
    let (mut tc, mut tn) = ((0u64, 0u64), (0u64, 0u64));
    for ((dossier, compresse), (n, o)) in &par {
        println!("{dossier:<14} {:<12} {n:>7} fichiers {:>8.1} Mo", if *compresse { "DXT" } else { "non compresse" }, *o as f64 / 1e6);
        let t = if *compresse { &mut tc } else { &mut tn };
        t.0 += n;
        t.1 += o;
    }
    println!("TOTAL DXT {} fichiers {:.0} Mo | non compresses {} fichiers {:.0} Mo | gain si BC7 : {:.0} Mo", tc.0, tc.1 as f64 / 1e6, tn.0, tn.1 as f64 / 1e6, gains_bc7 as f64 / 1e6);
}
