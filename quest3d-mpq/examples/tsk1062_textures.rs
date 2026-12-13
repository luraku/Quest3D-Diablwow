// TSK-1062 -- textures d'un M2 en PNG, et boite de chaque sous-maillage (axes du modele, Z en haut).
// Usage : cargo run --release -p quest3d-mpq --example tsk1062_textures -- <Data> <modele.m2> <dossier>
use quest3d_mpq::MpqSet;
use quest3d_formats::{blp::decode_blp, m2::{M2Model, M2Skin}};
use std::path::Path;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let d = Path::new(&a[1]);
    let enus = d.join("enUS");
    let extra: Vec<&Path> = if enus.is_dir() { vec![enus.as_path()] } else { vec![] };
    let mpq = MpqSet::open(d, &extra).expect("MpqSet");
    let b = mpq.read(&a[2]).expect("m2");
    let m = M2Model::parse(&b).expect("parse");
    for (i, t) in m.textures.iter().enumerate() {
        let Some(o) = mpq.read(&t.filename) else { println!("tex {i} {} absente", t.filename); continue };
        let (rgba, w, h) = decode_blp(&o).expect("blp");
        let opaques = rgba.chunks(4).filter(|p| p[3] > 128).count();
        let sortie = format!("{}/tex{i}.png", a[3]);
        image::save_buffer(&sortie, &rgba, w, h, image::ColorType::Rgba8).unwrap();
        println!("tex {i} {} {w}x{h} opaques {}% -> {sortie}", t.filename, opaques * 100 / (w * h) as usize);
    }
    let skin_nom = a[2].replace(".m2", "00.skin").replace(".M2", "00.skin");
    let skin = M2Skin::parse(&mpq.read(&skin_nom).expect("skin")).expect("skin");
    for (i, s) in skin.submeshes.iter().enumerate() {
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for k in s.vertex_start as usize..(s.vertex_start + s.vertex_count) as usize {
            let Some(&vi) = skin.indices.get(k) else { continue };
            let p = m.vertices[vi as usize].position;
            for j in 0..3 { lo[j] = lo[j].min(p[j]); hi[j] = hi[j].max(p[j]); }
        }
        println!("submesh {i} : {} sommets, boite {:?}..{:?}", s.vertex_count, lo.map(|v| (v * 10.0).round() / 10.0), hi.map(|v| (v * 10.0).round() / 10.0));
    }
    println!("texture_lookup_table {:?} types {:?}", m.texture_lookup_table, m.textures.iter().map(|t| t.texture_type).collect::<Vec<_>>());
    for (i, bt) in skin.batches.iter().enumerate() {
        println!("batch {i} : submesh {} texture combo {} flags rendu {:?}", bt.skin_section_index, bt.texture_combo_index, m.render_flags.get(bt.material_index as usize));
    }
}
