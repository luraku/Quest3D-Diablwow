// TSK-764 -- fiche de groupes d'un WMO : drapeaux, boite, materiaux, orientation des triangles.
// Usage : cargo run --release -p quest3d-mpq --example tsk764_groupes_wmo -- <dossier Data> <chemin WMO> <groupe>...
use quest3d_mpq::MpqSet;
use quest3d_formats::wmo::{WmoGroup, WmoRoot};
use std::path::Path;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let main_dir = Path::new(&a[1]);
    let enus = main_dir.join("enUS");
    let extra: Vec<&Path> = if enus.is_dir() { vec![enus.as_path()] } else { vec![] };
    let mpq = MpqSet::open(main_dir, &extra).expect("MpqSet");
    let racine = WmoRoot::parse(&mpq.read(&a[2]).expect("racine")).expect("parse racine");
    for g in a[3..].iter().map(|s| s.parse::<usize>().unwrap()) {
        let info = &racine.group_infos[g];
        let Some(o) = mpq.read(&WmoRoot::group_filename(&a[2], g)) else { println!("groupe {g} : absent"); continue };
        let grp = WmoGroup::parse(&o).expect("parse groupe");
        let (mn, mx) = (info.bounding_box_min, info.bounding_box_max);
        println!("== groupe {g} '{}' flags={:#x} interieur={} exterieur={} boite=({:.0},{:.0},{:.0}) .. ({:.0},{:.0},{:.0}) sommets={} triangles={} lots={}",
            info.name, info.flags, info.is_indoor(), info.is_outdoor(), mn[0], mn[1], mn[2], mx[0], mx[1], mx[2],
            grp.vertices.len(), grp.indices.len() / 3, grp.batches.len());
        let (mut inverses, mut total) = (0, 0);
        for t in grp.indices.as_chunks::<3>().0 {
            let v = |i: u16| grp.vertices[i as usize];
            let (p0, p1, p2) = (v(t[0]), v(t[1]), v(t[2]));
            let (u, w) = ([p1[0]-p0[0], p1[1]-p0[1], p1[2]-p0[2]], [p2[0]-p0[0], p2[1]-p0[1], p2[2]-p0[2]]);
            let n = [u[1]*w[2]-u[2]*w[1], u[2]*w[0]-u[0]*w[2], u[0]*w[1]-u[1]*w[0]];
            let m: [f32; 3] = std::array::from_fn(|k| (0..3).map(|j| grp.normals.get(t[j] as usize).map(|x| x[k]).unwrap_or(0.0)).sum());
            let d = n[0]*m[0] + n[1]*m[1] + n[2]*m[2];
            total += 1;
            if d < 0.0 { inverses += 1 }
        }
        println!("   triangles dont la normale geometrique s'oppose a la normale de sommet : {inverses}/{total}");
        for b in &grp.batches {
            let m = racine.materials.get(b.material_id as usize);
            let tex = m.and_then(|_m| racine.textures.iter().find(|_| false).or(None)).cloned();
            let _ = tex;
            println!("   lot mat={} indices={} flags={:#x} materiau: {}", b.material_id, b.index_count, b.flags,
                m.map(|m| format!("flags={:#x} shader={} blend={} deux_faces={} sans_lumiere={}", m.flags, m.shader, m.blend_mode, m.is_two_sided(), m.is_unlit())).unwrap_or("?".into()));
        }
    }
}
