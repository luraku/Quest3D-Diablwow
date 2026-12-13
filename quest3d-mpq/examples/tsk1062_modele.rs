// TSK-1062 -- contenu d'un M2 (sommets, textures, profils de peau, boite).
use quest3d_mpq::MpqSet;
use quest3d_formats::m2::M2Model;
use std::path::Path;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let d = Path::new(&a[1]);
    let enus = d.join("enUS");
    let extra: Vec<&Path> = if enus.is_dir() { vec![enus.as_path()] } else { vec![] };
    let mpq = MpqSet::open(d, &extra).expect("MpqSet");
    let p = a[2].replace(".mdx", ".m2").replace(".MDX", ".M2");
    let b = mpq.read(&p).expect("m2");
    let m = M2Model::parse(&b).expect("parse");
    println!("{p} : version {} sommets {} textures {:?} profils {} boite {:?} collision {} tris", m.version, m.vertices.len(), m.textures.iter().map(|t| (t.texture_type, t.filename.clone())).collect::<Vec<_>>(), m.num_skin_profiles, m.bounding_box, m.collision_triangles.len() / 3);
    // TSK-1146 : sequences (identifiants AnimationData), pour choisir celles d'une monture.
    let mut ids: Vec<u16> = m.animations.iter().map(|a| a.id).collect();
    ids.sort_unstable();
    ids.dedup();
    println!("sequences {ids:?}");
    let skin = p.replace(".M2", "00.skin").replace(".m2", "00.skin");
    println!("skin {} : {:?}", skin, mpq.read(&skin).map(|s| s.len()));
}
