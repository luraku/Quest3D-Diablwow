// TSK-772 -- combien de couches de terrain ont une carte alpha de 2048 octets (4 bits) que le
// decodeur lit comme du 8 bits parce que des octets d'une autre couche suivent ?
// Usage : cargo run --release -p quest3d-mpq --example tsk772_alpha_mal_lue -- <dossier Data> <Continent> <tx> <ty>
use quest3d_mpq::MpqSet;
use quest3d_formats::adt::AdtTile;
use std::path::Path;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let main_dir = Path::new(&a[1]);
    let enus = main_dir.join("enUS");
    let extra: Vec<&Path> = if enus.is_dir() { vec![enus.as_path()] } else { vec![] };
    let mpq = MpqSet::open(main_dir, &extra).expect("MpqSet");
    let (cont, tx, ty) = (&a[2], &a[3], &a[4]);
    let chemin = format!(r"World\Maps\{cont}\{cont}_{tx}_{ty}.adt");
    let octets = mpq.read(&chemin).expect("ADT");
    let tuile = AdtTile::parse(&octets).expect("parse");
    let (mut couches, mut comprimees, mut brutes) = (0, 0, 0);
    for c in &tuile.chunks {
        for (i, l) in c.layers.iter().enumerate() {
            if i == 0 || !l.use_alpha() { continue; }
            couches += 1;
            if l.compressed_alpha() { comprimees += 1 } else { brutes += 1 }
        }
    }
    println!("{chemin} : {} chunks, {couches} couches avec alpha ({comprimees} comprimees, {brutes} brutes)", tuile.chunks.len());
    // Pour les couches brutes : ecart entre offsets successifs (taille reelle de la tranche).
    let mut tailles = std::collections::BTreeMap::<i64, usize>::new();
    for c in &tuile.chunks {
        let mut offs: Vec<(u32, bool)> = c.layers.iter().enumerate().filter(|(i, l)| *i > 0 && l.use_alpha()).map(|(_, l)| (l.offset_mcal, l.compressed_alpha())).collect();
        offs.sort();
        for w in offs.windows(2) {
            if !w[0].1 { *tailles.entry(w[1].0 as i64 - w[0].0 as i64).or_default() += 1; }
        }
    }
    // Image des poids des trois couches (R,G,B = couches 1,2,3), 64 px par chunk, ancienne lecture
    // (4096 octets depuis l'offset, quelle que soit la tranche) a gauche, lecture corrigee a droite.
    if let Ok(dest) = std::env::var("PNG") {
        let n = 16 * 64;
        let mut img = vec![0u8; (2 * n) * n * 3];
        // MCAL brut non conserve : l'ancienne lecture est rejouee en concatenant les cartes decodees
        // (quartets) de la couche k puis de la couche k+1 : fidele pour les couches 4 bits non terminales.
        for c in &tuile.chunks {
            let (ix, iy) = (c.index_x as usize, c.index_y as usize);
            if ix >= 16 || iy >= 16 { continue; }
            for (k, m) in c.alpha_maps.iter().take(3).enumerate() {
                let suivante = c.alpha_maps.get(k + 1);
                for i in 0..4096usize {
                    let (r, col) = (i / 64, i % 64);
                    let nouv = m[i];
                    // ancienne lecture : octet i de la tranche brute (quartets empaquetes) ; au-dela de 2048,
                    // octets de la couche suivante.
                    let ancien = match suivante { None => nouv, Some(_) if i < 2048 => (m[i * 2] / 17) | ((m[i * 2 + 1] / 17) << 4), Some(n2) => (n2[(i - 2048) * 2] / 17) | ((n2[(i - 2048) * 2 + 1] / 17) << 4) };
                    let y = iy * 64 + r; let x = ix * 64 + col;
                    img[(y * 2 * n + x) * 3 + k] = ancien;
                    img[(y * 2 * n + n + x) * 3 + k] = nouv;
                }
            }
        }
        let buf = image::RgbImage::from_raw((2 * n) as u32, n as u32, img).unwrap();
        buf.save(&dest).unwrap();
        println!("image : {dest}");
    }
    println!("tailles des tranches brutes non terminales (octets -> nombre) : {tailles:?}");
}
