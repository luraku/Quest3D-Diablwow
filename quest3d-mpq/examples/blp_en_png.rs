//! Decode une BLP du client en PNG et affiche son en-tete : `blp_en_png <Data> <chemin.blp> <sortie.png>`.
use std::path::Path;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let d = Path::new(&a[1]);
    let enus = d.join("enUS");
    let extra: Vec<&Path> = if enus.is_dir() { vec![enus.as_path()] } else { vec![] };
    let mpq = quest3d_mpq::MpqSet::open(d, &extra).expect("MpqSet");
    let o = mpq.read(&a[2]).expect("absent");
    // BLP2 : magic, type (4), compression (1), alpha_depth (1), alpha_type (1), has_mips (1), largeur, hauteur.
    println!("{} : {} octets, compression {} alpha_depth {} alpha_type {} {}x{}", a[2], o.len(), o[8], o[9], o[10], u32::from_le_bytes(o[12..16].try_into().unwrap()), u32::from_le_bytes(o[16..20].try_into().unwrap()));
    let (rgba, l, h) = quest3d_formats::blp::decode_blp(&o).expect("decode");
    image::RgbaImage::from_raw(l, h, rgba).unwrap().save(&a[3]).unwrap();
}
