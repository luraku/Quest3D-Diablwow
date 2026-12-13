//! TSK-1009 etape 5, partie 4 -- les textures des effets, portage de `wow_spell_textures.py` et
//! `wow_blp.load_image` : BLP lu dans les archives, RGB des texels transparents (alpha < 8) remplace
//! par celui du texel opaque le plus proche, reduit a 256 pixels au plus grand cote (Lanczos),
//! encode en PNG sous le nom que le client recalcule (`texture_png_filename`), puis empaquete dans
//! `vfx_textures.pak` (`[u32 longueur][nom][u32 longueur][png]`, noms tries).

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use image::{ImageBuffer, ImageEncoder, Rgba};
use quest3d_mpq::MpqSet;

const COTE_MAX: u32 = 256;
const SEUIL_ALPHA: u8 = 8;

/// Le nom PNG d'une texture (meme regle que `quest3d_vfx::texture_png_filename`).
pub fn nom_png(chemin: &str) -> String {
    let mut p = chemin.replace('\\', "/").to_lowercase();
    if let Some(s) = p.strip_suffix(".blp") {
        p = s.to_string();
    }
    format!("{}.png", p.replace('/', "__"))
}

/// `_dilate_transparent_rgb` : chaque texel transparent prend le RGB du texel opaque le plus
/// proche (parcours en largeur depuis tous les texels opaques, voisinage a 8).
pub fn dilater(rgba: &mut [u8], l: usize, h: usize) {
    let transparent = |i: usize| rgba[i * 4 + 3] < SEUIL_ALPHA;
    let n = l * h;
    let nb = (0..n).filter(|&i| transparent(i)).count();
    if nb == 0 || nb == n {
        return;
    }
    let mut source: Vec<Option<usize>> = (0..n).map(|i| (!transparent(i)).then_some(i)).collect();
    let mut file: VecDeque<usize> = (0..n).filter(|&i| source[i].is_some()).collect();
    while let Some(i) = file.pop_front() {
        let (x, y) = ((i % l) as i64, (i / l) as i64);
        for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)] {
            let (nx, ny) = (x + dx, y + dy);
            if nx < 0 || ny < 0 || nx >= l as i64 || ny >= h as i64 {
                continue;
            }
            let j = ny as usize * l + nx as usize;
            if source[j].is_none() {
                source[j] = source[i];
                file.push_back(j);
            }
        }
    }
    let copie = rgba.to_vec();
    for i in 0..n {
        if copie[i * 4 + 3] < SEUIL_ALPHA {
            if let Some(s) = source[i] {
                rgba[i * 4..i * 4 + 3].copy_from_slice(&copie[s * 4..s * 4 + 3]);
            }
        }
    }
}

/// Une texture du client en PNG (`None` : absente ou illisible).
pub fn en_png(set: &MpqSet, chemin: &str) -> Option<Vec<u8>> {
    if chemin.is_empty() {
        return None;
    }
    let octets = set.read(chemin)?;
    let (mut rgba, l, h) = quest3d_formats::blp::decode_blp(&octets).ok()?;
    if l == 0 || h == 0 || rgba.len() < (l * h * 4) as usize {
        return None;
    }
    dilater(&mut rgba, l as usize, h as usize);
    let mut image: ImageBuffer<Rgba<u8>, Vec<u8>> = ImageBuffer::from_raw(l, h, rgba)?;
    let grand = l.max(h);
    if grand > COTE_MAX {
        let nl = ((f64::from(l) * f64::from(COTE_MAX) / f64::from(grand)).round() as u32).max(1);
        let nh = ((f64::from(h) * f64::from(COTE_MAX) / f64::from(grand)).round() as u32).max(1);
        image = image::imageops::resize(&image, nl, nh, image::imageops::FilterType::Lanczos3);
    }
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png).write_image(image.as_raw(), image.width(), image.height(), image::ExtendedColorType::Rgba8).ok()?;
    Some(png)
}

/// `convert_textures` : PNG par nom, et textures introuvables ou illisibles. Deux chemins de meme
/// nom PNG : le premier (ordre trie) l'emporte, comme le script qui ne reecrit pas un PNG existant.
pub fn convertir(set: &MpqSet, chemins: &BTreeSet<String>) -> (BTreeMap<String, Vec<u8>>, Vec<String>) {
    let mut pngs = BTreeMap::new();
    let mut manquantes = Vec::new();
    for c in chemins {
        let nom = nom_png(c);
        if pngs.contains_key(&nom) {
            continue;
        }
        match en_png(set, c) {
            Some(p) => {
                pngs.insert(nom, p);
            }
            None => manquantes.push(c.clone()),
        }
    }
    (pngs, manquantes)
}

/// `pack_texture_directory`.
pub fn empaqueter(pngs: &BTreeMap<String, Vec<u8>>) -> Vec<u8> {
    let mut o = Vec::new();
    for (nom, png) in pngs {
        o.extend((nom.len() as u32).to_le_bytes());
        o.extend(nom.as_bytes());
        o.extend((png.len() as u32).to_le_bytes());
        o.extend(png);
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_nom_suit_celui_du_client() {
        assert_eq!(nom_png("SPELLS\\Fire_Particle.BLP"), "spells__fire_particle.png");
    }

    #[test]
    fn la_dilatation_prend_la_couleur_du_texel_opaque_voisin() {
        // 3x1 : rouge opaque, vert transparent, bleu transparent.
        let mut p = vec![255, 0, 0, 255, 0, 255, 0, 0, 0, 0, 255, 0];
        dilater(&mut p, 3, 1);
        assert_eq!(p, vec![255, 0, 0, 255, 255, 0, 0, 0, 255, 0, 0, 0], "RGB remplace, alpha garde");
        let mut tout = vec![1, 2, 3, 0, 4, 5, 6, 0];
        dilater(&mut tout, 2, 1);
        assert_eq!(tout, vec![1, 2, 3, 0, 4, 5, 6, 0], "tout transparent : intact");
    }

    #[test]
    fn une_grande_texture_se_reduit_et_s_empaquete() {
        let blp = quest3d_formats::blp::encoder_blp_rgba(&vec![200u8; 512 * 128 * 4], 512, 128);
        let (set, d) = crate::vfx::chaine::tests::ensemble("textures", &[("SPELLS\\Grande.blp".into(), blp)]);
        let chemins: BTreeSet<String> = ["SPELLS\\Grande.blp".to_string(), "SPELLS\\Absente.blp".to_string(), "spells/grande.blp".to_string()].into();
        let (pngs, manquantes) = convertir(&set, &chemins);
        assert_eq!(manquantes, ["SPELLS\\Absente.blp"]);
        assert_eq!(pngs.len(), 1, "meme nom PNG : une seule entree");
        let img = image::load_from_memory(&pngs["spells__grande.png"]).unwrap();
        assert_eq!((img.width(), img.height()), (256, 64));
        let pack = empaqueter(&pngs);
        assert_eq!(u32::from_le_bytes(pack[..4].try_into().unwrap()) as usize, "spells__grande.png".len());
        let _ = quest3d_plateforme::fs::remove_dir_all(d);
    }
}
