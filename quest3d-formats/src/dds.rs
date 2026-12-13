//! TSK-969 (fin) -- lecture d'un fichier DDS d'un pack de textures : BC1 (DXT1), BC2 (DXT3),
//! BC3 (DXT5) et RGB(A) 32 bits non compresse, decodes en RGBA8 (niveau 0 seulement, la chaine de
//! mipmaps est refaite par l'encodeur BLP).

use crate::blp::{decoder_rgba8, BlpFormat};

const DDPF_FOURCC: u32 = 0x4;
const DDPF_RGB: u32 = 0x40;
const DDPF_ALPHAPIXELS: u32 = 0x1;

fn u32_le(d: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]])
}

/// (largeur, hauteur, RGBA8 du niveau 0), ou `None` si le format n'est pas gere.
pub fn decoder_dds(donnees: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    if donnees.len() < 128 || &donnees[..4] != b"DDS " || u32_le(donnees, 4) != 124 {
        return None;
    }
    let hauteur = u32_le(donnees, 12);
    let largeur = u32_le(donnees, 16);
    if largeur == 0 || hauteur == 0 || largeur > 16_384 || hauteur > 16_384 {
        return None;
    }
    let drapeaux = u32_le(donnees, 80);
    let fourcc = &donnees[84..88];
    let mut debut = 128usize;
    let format = if drapeaux & DDPF_FOURCC != 0 {
        match fourcc {
            b"DXT1" => BlpFormat::Dxt1,
            b"DXT3" => BlpFormat::Dxt3,
            b"DXT5" => BlpFormat::Dxt5,
            b"DX10" => {
                // En-tete DX10 : dxgiFormat (u32) puis 16 octets ; BC1/2/3 UNORM (71, 74, 77) et sRGB (72, 75, 78).
                if donnees.len() < 148 {
                    return None;
                }
                let dxgi = u32_le(donnees, 128);
                debut = 148;
                match dxgi {
                    70..=72 => BlpFormat::Dxt1,
                    73..=75 => BlpFormat::Dxt3,
                    76..=78 => BlpFormat::Dxt5,
                    _ => return None,
                }
            }
            _ => return None,
        }
    } else if drapeaux & DDPF_RGB != 0 && u32_le(donnees, 88) == 32 {
        let masques = [u32_le(donnees, 92), u32_le(donnees, 96), u32_le(donnees, 100), if drapeaux & DDPF_ALPHAPIXELS != 0 { u32_le(donnees, 104) } else { 0 }];
        let n = (largeur * hauteur) as usize;
        if donnees.len() < debut + n * 4 {
            return None;
        }
        let mut rgba = Vec::with_capacity(n * 4);
        for px in donnees[debut..debut + n * 4].as_chunks::<4>().0.iter() {
            let v = u32::from_le_bytes([px[0], px[1], px[2], px[3]]);
            for (k, masque) in masques.iter().enumerate() {
                rgba.push(if *masque == 0 { if k == 3 { 255 } else { 0 } } else { composante(v, *masque) });
            }
        }
        return Some((largeur, hauteur, rgba));
    } else {
        return None;
    };
    let taille = crate::blp::taille_dxt(format, largeur, hauteur);
    if donnees.len() < debut + taille {
        return None;
    }
    Some((largeur, hauteur, decoder_rgba8(format, largeur, hauteur, &donnees[debut..debut + taille])))
}

/// Extrait une composante 8 bits derriere un masque de bits quelconque.
fn composante(v: u32, masque: u32) -> u8 {
    let decalage = masque.trailing_zeros();
    let bits = (masque >> decalage).count_ones();
    let brut = (v & masque) >> decalage;
    if bits >= 8 {
        (brut >> (bits - 8)) as u8
    } else {
        ((brut * 255) / ((1u32 << bits) - 1).max(1)) as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn en_tete(largeur: u32, hauteur: u32, drapeaux: u32, fourcc: &[u8; 4], bits: u32, masques: [u32; 4]) -> Vec<u8> {
        let mut d = vec![0u8; 128];
        d[..4].copy_from_slice(b"DDS ");
        d[4..8].copy_from_slice(&124u32.to_le_bytes());
        d[12..16].copy_from_slice(&hauteur.to_le_bytes());
        d[16..20].copy_from_slice(&largeur.to_le_bytes());
        d[76..80].copy_from_slice(&32u32.to_le_bytes());
        d[80..84].copy_from_slice(&drapeaux.to_le_bytes());
        d[84..88].copy_from_slice(fourcc);
        d[88..92].copy_from_slice(&bits.to_le_bytes());
        for (i, m) in masques.iter().enumerate() {
            d[92 + 4 * i..96 + 4 * i].copy_from_slice(&m.to_le_bytes());
        }
        d
    }

    #[test]
    fn dxt1_uni_et_rgba_non_compresse() {
        // Un bloc DXT1 4x4 : deux couleurs identiques (rouge 5-6-5 = 0xF800), indices 0.
        let mut d = en_tete(4, 4, DDPF_FOURCC, b"DXT1", 0, [0; 4]);
        d.extend_from_slice(&[0x00, 0xF8, 0x00, 0xF8, 0, 0, 0, 0]);
        let (w, h, rgba) = decoder_dds(&d).expect("DXT1");
        assert_eq!((w, h, rgba.len()), (4, 4, 64));
        assert_eq!(&rgba[..4], &[255, 0, 0, 255]);

        let mut d = en_tete(2, 1, DDPF_RGB | DDPF_ALPHAPIXELS, b"\0\0\0\0", 32, [0x00FF0000, 0x0000FF00, 0x000000FF, 0xFF000000]);
        d.extend_from_slice(&0x80FF8040u32.to_le_bytes());
        d.extend_from_slice(&0xFF000000u32.to_le_bytes());
        let (_, _, rgba) = decoder_dds(&d).expect("RGBA");
        assert_eq!(&rgba[..4], &[0xFF, 0x80, 0x40, 0x80]);
        assert_eq!(&rgba[4..8], &[0, 0, 0, 0xFF]);
        assert!(decoder_dds(b"pas un dds").is_none());
        assert!(decoder_dds(&en_tete(4, 4, DDPF_FOURCC, b"ATI2", 0, [0; 4])).is_none());
    }
}
