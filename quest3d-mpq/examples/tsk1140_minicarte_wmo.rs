//! TSK-1140 : compose hors client la minicarte d'un WMO depuis ses tuiles par groupe
//! (`md5translate.trs` : `<chemin du WMO>_<groupe>_<a>_<b>.blp`), placees comme wow.export
//! (`wmo-minimap.js` : 2 px par unite, bloc de 256 px depuis le coin minimal de la boite du groupe),
//! et y superpose en rouge les sommets des groupes (vue de dessus, X local a droite, Y local en haut).
//! `tsk1140_minicarte_wmo <Data> <chemin.wmo> <sortie.png>`
use std::collections::HashMap;
use std::path::Path;

use quest3d_formats::wmo::{WmoGroup, WmoRoot};
use quest3d_mpq::MpqSet;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let d = Path::new(&a[1]);
    let enus = d.join("enUS");
    let extra: Vec<&Path> = if enus.is_dir() { vec![enus.as_path()] } else { vec![] };
    let mpq = MpqSet::open(d, &extra).expect("MpqSet");
    let chemin = a[2].as_str();
    let base = chemin.trim_end_matches(".wmo").trim_end_matches(".WMO");
    let racine = WmoRoot::parse(&mpq.read(chemin).expect("racine")).expect("parse racine");

    // Tuiles : groupe -> (a, b, fichier).
    let trs = String::from_utf8_lossy(&mpq.read(r"Textures\Minimap\md5translate.trs").expect("trs")).to_string();
    // Les cles de `md5translate` commencent a `WMO\`, sans le `World\` du chemin du fichier.
    let b = base.to_ascii_lowercase();
    let prefixe = format!("{}_", b.strip_prefix("world\\").unwrap_or(&b));
    let mut tuiles: HashMap<usize, Vec<(i32, i32, String)>> = HashMap::new();
    for ligne in trs.lines() {
        let Some((cle, fichier)) = ligne.trim_end().split_once('\t') else { continue };
        let c = cle.to_ascii_lowercase();
        let Some(reste) = c.strip_prefix(&prefixe) else { continue };
        let p: Vec<&str> = reste.trim_end_matches(".blp").split('_').collect();
        if let [g, x, y] = p[..] {
            if let (Ok(g), Ok(x), Ok(y)) = (g.parse(), x.parse(), y.parse()) {
                tuiles.entry(g).or_default().push((x, y, format!(r"Textures\Minimap\{fichier}")));
            }
        }
    }
    println!("{} groupes, {} avec tuiles", racine.group_infos.len(), tuiles.len());

    // Emprise en pixels (2 px par unite).
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for (g, info) in racine.group_infos.iter().enumerate() {
        let (mn, mx) = (info.bounding_box_min, info.bounding_box_max);
        x0 = x0.min(mn[0] * 2.0);
        y0 = y0.min(mn[1] * 2.0);
        x1 = x1.max(mx[0] * 2.0);
        y1 = y1.max(mx[1] * 2.0);
        for (bx, by, _) in tuiles.get(&g).into_iter().flatten() {
            x1 = x1.max(mn[0] * 2.0 + (*bx as f32 + 1.0) * 256.0);
            y1 = y1.max(mn[1] * 2.0 + (*by as f32 + 1.0) * 256.0);
        }
    }
    let (l, h) = ((x1 - x0).ceil() as u32, (y1 - y0).ceil() as u32);
    println!("image {l} x {h} px");
    let mut img = image::RgbaImage::new(l, h);

    // Tuiles, du groupe le plus bas au plus haut.
    let mut ordre: Vec<usize> = tuiles.keys().copied().filter(|g| *g < racine.group_infos.len()).collect();
    ordre.sort_by(|a, b| racine.group_infos[*a].bounding_box_min[2].total_cmp(&racine.group_infos[*b].bounding_box_min[2]));
    let mut posees = 0;
    let (mut transparents, mut total) = (0usize, 0usize);
    for g in ordre {
        let mn = racine.group_infos[g].bounding_box_min;
        for (bx, by, f) in &tuiles[&g] {
            let Some((rgba, tl, th)) = mpq.read(f).and_then(|o| quest3d_formats::blp::decode_blp(&o).ok()) else { continue };
            posees += 1;
            let (ax, ay) = (mn[0] * 2.0 + *bx as f32 * 256.0, mn[1] * 2.0 + *by as f32 * 256.0);
            for r in 0..th {
                for c in 0..tl {
                    let i = ((r * tl + c) * 4) as usize;
                    total += 1;
                    if rgba[i + 3] < 8 {
                        transparents += 1;
                        continue;
                    }
                    // Ligne r de l'image = y = ay + 256 - r (haut de l'image vers +Y).
                    let (px, py) = ((ax + c as f32 - x0) as i64, (y1 - (ay + 256.0 - r as f32)) as i64);
                    if px >= 0 && py >= 0 && (px as u32) < l && (py as u32) < h {
                        img.put_pixel(px as u32, py as u32, image::Rgba([rgba[i], rgba[i + 1], rgba[i + 2], 255]));
                    }
                }
            }
        }
    }
    println!("{posees} tuiles posees, {transparents} pixels transparents sur {total}");

    // Sommets des groupes en rouge (un sur 4).
    for g in 0..racine.group_infos.len() {
        let Some(o) = mpq.read(&format!("{base}_{g:03}.wmo")) else { continue };
        let Ok(groupe) = WmoGroup::parse(&o) else { continue };
        for v in groupe.vertices.iter().step_by(4) {
            let (px, py) = ((v[0] * 2.0 - x0) as i64, (y1 - v[1] * 2.0) as i64);
            if px >= 0 && py >= 0 && (px as u32) < l && (py as u32) < h {
                img.put_pixel(px as u32, py as u32, image::Rgba([255, 0, 0, 255]));
            }
        }
    }
    img.save(&a[3]).expect("png");
}
