//! TSK-1141 : materiaux d'un WMO (MOMT) : indice, shader, blend, drapeaux, textures 1 et 2, et nombre de
//! triangles qui les utilisent par groupe. `tsk1141_materiaux_wmo <Data> <chemin.wmo>`
use std::path::Path;

use quest3d_formats::wmo::{WmoGroup, WmoRoot};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let d = Path::new(&a[1]);
    let enus = d.join("enUS");
    let extra: Vec<&Path> = if enus.is_dir() { vec![enus.as_path()] } else { vec![] };
    let mpq = quest3d_mpq::MpqSet::open(d, &extra).expect("MpqSet");
    let racine = WmoRoot::parse(&mpq.read(&a[2]).expect("racine")).expect("parse");
    let base = a[2].trim_end_matches(".wmo").trim_end_matches(".WMO");
    let mut usage = vec![0usize; racine.materials.len()];
    let filtre: Vec<usize> = a.get(3).map(|l| l.split(',').filter_map(|x| x.parse().ok()).collect()).unwrap_or_default();
    #[allow(clippy::needless_range_loop)] // TSK-1417 : l'indice sert aussi au nom du fichier de groupe
    for g in 0..racine.group_infos.len() {
        let Some(o) = mpq.read(&format!("{base}_{g:03}.wmo")) else { continue };
        let Ok(groupe) = WmoGroup::parse(&o) else { continue };
        for b in &groupe.batches {
            if let Some(u) = usage.get_mut(b.material_id as usize) {
                *u += b.index_count as usize / 3;
            }
            // Groupes qui portent les materiaux demandes : drapeaux MOGI (0x8 exterieur, 0x2000 interieur), MOCV.
            if filtre.contains(&(b.material_id as usize)) {
                let f = racine.group_infos[g].flags;
                println!("materiau {} : groupe {g} drapeaux {f:#x} exterieur {} interieur {} couleurs de sommet {}", b.material_id, f & 0x8 != 0, f & 0x2000 != 0, groupe.vertex_colors.len());
            }
        }
    }
    for (i, m) in racine.materials.iter().enumerate() {
        println!("{i:3} shader {} blend {} drapeaux {:#x} triangles {:6} | {} | {}", m.shader, m.blend_mode, m.flags, usage[i], m.texture_1_path, m.texture_2_path);
    }
}
