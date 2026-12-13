//! TSK-969 -- pack de textures : un dossier dont chaque fichier `chemin/nom.png` ou `.blp`
//! remplace le fichier `chemin\nom.blp` des archives. L'index est bati a l'ouverture (chemins
//! normalises : minuscules, antislashs, sans extension) ; un PNG ou un DDS (BC1/BC2/BC3, RGBA) est
//! converti a la lecture en BLP2 non compresse (BGRA 8 bits, chaine de mipmaps), ce que tous les
//! lecteurs du client comprennent.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Genre {
    Blp,
    Png,
    /// TSK-969 (fin) : DDS BC1/BC2/BC3 ou RGBA 32 bits, decode puis reencode en BLP.
    Dds,
}

/// L'index des remplacements : cle normalisee -> (fichier, genre).
#[derive(Debug, Default)]
pub struct Remplacements {
    index: HashMap<String, (PathBuf, Genre)>,
    pub dossier: PathBuf,
}

/// `Creature\Wolf\WolfSkin.blp`, `creature/wolf/wolfskin.PNG` -> `creature\wolf\wolfskin`.
pub fn cle_normalisee(nom: &str) -> String {
    let n = nom.trim_start_matches(['\\', '/']).replace('/', "\\").to_lowercase();
    match n.rfind('.') {
        Some(i) if !n[i..].contains('\\') => n[..i].to_string(),
        _ => n,
    }
}

impl Remplacements {
    /// Parcourt `dossier` (recursif) ; les fichiers d'autre extension sont ignores.
    pub fn charger(dossier: &Path) -> Self {
        let mut r = Self { index: HashMap::new(), dossier: dossier.to_path_buf() };
        if dossier.est_dossier() {
            let mut pile = vec![dossier.to_path_buf()];
            while let Some(d) = pile.pop() {
                let Ok(entrees) = quest3d_plateforme::fs::read_dir(&d) else { continue };
                for e in entrees.flatten() {
                    let p = e.path();
                    if p.est_dossier() {
                        pile.push(p);
                        continue;
                    }
                    let genre = match p.extension().and_then(|x| x.to_str()).map(|x| x.to_lowercase()).as_deref() {
                        Some("blp") => Genre::Blp,
                        Some("png") => Genre::Png,
                        Some("dds") => Genre::Dds,
                        _ => continue,
                    };
                    let Ok(relatif) = p.strip_prefix(dossier) else { continue };
                    let cle = cle_normalisee(&relatif.to_string_lossy());
                    // Un BLP tel quel prime sur un PNG du meme nom.
                    let entry = r.index.entry(cle).or_insert((p.clone(), genre));
                    if genre == Genre::Blp {
                        *entry = (p, genre);
                    }
                }
            }
        }
        r
    }

    pub fn nombre(&self) -> usize {
        self.index.len()
    }

    /// Vrai si `nom` (un chemin `.blp` des archives) est remplace.
    pub fn contient(&self, nom: &str) -> bool {
        nom.to_lowercase().ends_with(".blp") && self.index.contains_key(&cle_normalisee(nom))
    }

    /// Les octets BLP du remplacement de `nom`, s'il existe et se lit.
    pub fn lire(&self, nom: &str) -> Option<Vec<u8>> {
        if !nom.to_lowercase().ends_with(".blp") {
            return None;
        }
        let (fichier, genre) = self.index.get(&cle_normalisee(nom))?;
        let octets = quest3d_plateforme::fs::read(fichier).ok()?;
        match genre {
            Genre::Blp => Some(octets),
            Genre::Png => {
                let img = image::load_from_memory_with_format(&octets, image::ImageFormat::Png).ok()?.into_rgba8();
                let (w, h) = img.dimensions();
                Some(quest3d_formats::blp::encoder_blp_rgba(img.as_raw(), w, h))
            }
            Genre::Dds => {
                let (w, h, rgba) = quest3d_formats::dds::decoder_dds(&octets)?;
                Some(quest3d_formats::blp::encoder_blp_rgba(&rgba, w, h))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cles_et_index() {
        assert_eq!(cle_normalisee(r"Creature\Wolf\WolfSkin.blp"), r"creature\wolf\wolfskin");
        assert_eq!(cle_normalisee("creature/wolf/WolfSkin.PNG"), r"creature\wolf\wolfskin");
        assert_eq!(cle_normalisee("Interface\\Icons\\INV_Misc_QuestionMark.blp"), "interface\\icons\\inv_misc_questionmark");
        let dossier = quest3d_plateforme::env::temp_dir().join(format!("quest3d_pack_{}", std::process::id()));
        let sous = dossier.join("Creature").join("Wolf");
        quest3d_plateforme::fs::create_dir_all(&sous).unwrap();
        // Un PNG 4x2 : gauche rouge, droite bleue.
        let mut img = image::RgbaImage::new(4, 2);
        for (x, _, p) in img.enumerate_pixels_mut() {
            *p = if x < 2 { image::Rgba([255, 0, 0, 255]) } else { image::Rgba([0, 0, 255, 128]) };
        }
        img.save(sous.join("WolfSkin.png")).unwrap();
        quest3d_plateforme::fs::write(sous.join("notes.txt"), b"x").unwrap();
        let r = Remplacements::charger(&dossier);
        assert_eq!(r.nombre(), 1);
        assert!(r.contient(r"creature\wolf\WOLFSKIN.blp"));
        assert!(!r.contient(r"creature\wolf\wolfskin.m2"));
        let blp = r.lire(r"Creature\Wolf\WolfSkin.blp").expect("conversion PNG -> BLP");
        let (rgba, w, h) = quest3d_formats::blp::decode_blp(&blp).expect("BLP lisible");
        assert_eq!((w, h), (4, 2));
        assert_eq!(&rgba[0..4], &[255, 0, 0, 255]);
        assert_eq!(&rgba[12..16], &[0, 0, 255, 128]);
        let img = quest3d_formats::blp::BlpImage::parse(&blp).unwrap();
        assert_eq!(img.num_mipmaps, 3, "4x2 -> 2x1 -> 1x1");
        let _ = quest3d_plateforme::fs::remove_dir_all(&dossier);
    }
}
