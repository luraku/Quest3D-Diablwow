//! TSK-756 C01 -- eau d'un ADT 3.x (chunk MH2O), décodée en mémoire.
//!
//! Port Rust de `wow_adt.parse_water_mh2o` (quest-manager, TSK-752 lot B), dont les
//! masques ont été confrontés bit à bit au MCLQ du client vanilla sur Shadowglen. Même
//! format, mêmes garde-fous : un bloc tronqué ou des indices hors domaine sont une
//! erreur, jamais une surface inventée.
//!
//! - MH2O : 256 en-têtes de 12 octets (un par MCNK, ordre `iy*16+ix`) :
//!   `offsetInstances`, `layerCount`, `offsetAttributes` (u32), offsets relatifs au début
//!   des données du chunk.
//! - Instance (24 octets) : `liquidType` u16, `vertexFormat` u16, `minHeight` f32,
//!   `maxHeight` f32, `xOffset`, `yOffset`, `width`, `height` (u8), `offsetExistsBitmap`
//!   u32 (0 = toutes les cellules du rectangle), `offsetVertexData` u32.
//! - Bitmap : `width*height` bits, bit de poids faible d'abord, indice `ligne*width+col`.
//! - Sommets : `(width+1)*(height+1)` f32 pour les formats 0, 1 et 3 ; le format 2 n'a que
//!   la profondeur (surface plate à `minHeight`).
//! - Masque : bit `(yOffset+ligne)*8 + xOffset+colonne`, comme le masque MCLQ.

use std::io;

/// Une couche liquide d'un MCNK (équivalent d'une entrée du `water_*.json` du bake).
#[derive(Debug, Clone, PartialEq)]
pub struct CoucheEau {
    pub ix: usize,
    pub iy: usize,
    /// Famille de matériau (`water`, `ocean`, `magma`, `slime`).
    pub kind: &'static str,
    pub height: f32,
    pub mask: u64,
    pub liquid_id: u16,
    pub layer: u32,
    /// `[xOffset, yOffset, largeur, hauteur]`, en cellules.
    pub rect: [usize; 4],
    /// `(largeur+1)*(hauteur+1)` hauteurs, ligne par ligne, arrondies au millième.
    pub vheights: Vec<f32>,
}

/// `LiquidType.dbc` 3.3.5a -> famille de matériau (aussi les `liquid_type` de groupe WMO, TSK-946).
pub fn famille(liquid_type: u16) -> &'static str {
    match liquid_type {
        1 | 5 | 9 | 13 | 17 => "water",
        2 | 6 | 10 | 14 => "ocean",
        3 | 7 | 11 | 15 | 19 => "magma",
        4 | 8 | 12 | 20 | 21 => "slime",
        _ => "water",
    }
}

fn invalide(msg: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

fn arrondi_milli(v: f32) -> f32 {
    (v as f64 * 1000.0).round() as f32 / 1000.0
}

/// Données du chunk MH2O d'un ADT complet (`None` si l'ADT n'en a pas : MCLQ, anciens clients).
fn chunk_mh2o(adt: &[u8]) -> Option<&[u8]> {
    let mut off = 0usize;
    while off + 8 <= adt.len() {
        let tag = &adt[off..off + 4];
        let taille = u32::from_le_bytes(adt[off + 4..off + 8].try_into().ok()?) as usize;
        let debut = off + 8;
        let fin = debut.checked_add(taille)?;
        if fin > adt.len() {
            return None;
        }
        if tag == b"MH2O" || tag == b"O2HM" {
            return Some(&adt[debut..fin]);
        }
        off = fin;
    }
    None
}

/// Vrai si l'ADT porte un chunk MH2O.
pub fn a_mh2o(adt: &[u8]) -> bool {
    chunk_mh2o(adt).is_some()
}

/// Couches liquides d'un ADT 3.x, une entrée par couche non vide. Liste vide sans MH2O.
pub fn parse_mh2o(adt: &[u8]) -> io::Result<Vec<CoucheEau>> {
    let Some(d) = chunk_mh2o(adt) else {
        return Ok(Vec::new());
    };
    if d.len() < 256 * 12 {
        return Err(invalide(format!("MH2O tronqué : {} octets", d.len())));
    }
    let u32_a = |o: usize| u32::from_le_bytes(d[o..o + 4].try_into().unwrap());
    let f32_a = |o: usize| f32::from_le_bytes(d[o..o + 4].try_into().unwrap());
    let besoin = |o: usize, n: usize, quoi: &str| -> io::Result<()> {
        if o.checked_add(n).is_none_or(|f| f > d.len()) {
            return Err(invalide(format!("MH2O : {quoi} hors du bloc ({o}+{n})")));
        }
        Ok(())
    };

    let mut out = Vec::new();
    for idx in 0..256usize {
        let ofs_inst = u32_a(idx * 12) as usize;
        let couches = u32_a(idx * 12 + 4);
        if couches == 0 {
            continue;
        }
        let (ix, iy) = (idx % 16, idx / 16);
        for couche in 0..couches {
            let o = ofs_inst + couche as usize * 24;
            besoin(o, 24, &format!("instance {idx}/{couche}"))?;
            let ltype = u16::from_le_bytes(d[o..o + 2].try_into().unwrap());
            let vfmt = u16::from_le_bytes(d[o + 2..o + 4].try_into().unwrap());
            let (mnh, mxh) = (f32_a(o + 4), f32_a(o + 8));
            let (xo, yo, w, h) = (d[o + 12] as usize, d[o + 13] as usize, d[o + 14] as usize, d[o + 15] as usize);
            let (ofs_bm, ofs_vd) = (u32_a(o + 16) as usize, u32_a(o + 20) as usize);
            if w == 0 || h == 0 {
                continue;
            }
            if xo + w > 8 || yo + h > 8 {
                return Err(invalide(format!("MH2O {idx}/{couche} : rectangle hors du chunk ({xo},{yo},{w},{h})")));
            }
            if !mnh.is_finite() || !mxh.is_finite() {
                return Err(invalide(format!("MH2O {idx}/{couche} : hauteurs non finies")));
            }
            let bitmap = if ofs_bm != 0 {
                let n = (w * h).div_ceil(8);
                besoin(ofs_bm, n, &format!("bitmap {idx}/{couche}"))?;
                Some(&d[ofs_bm..ofs_bm + n])
            } else {
                None
            };
            let mut mask = 0u64;
            for r in 0..h {
                for c in 0..w {
                    let k = r * w + c;
                    if bitmap.is_none_or(|bm| (bm[k / 8] >> (k % 8)) & 1 == 1) {
                        mask |= 1u64 << ((yo + r) * 8 + xo + c);
                    }
                }
            }
            if mask == 0 {
                continue;
            }
            let nv = (w + 1) * (h + 1);
            let vheights: Vec<f32> = if matches!(vfmt, 0 | 1 | 3) && ofs_vd != 0 {
                besoin(ofs_vd, nv * 4, &format!("sommets {idx}/{couche}"))?;
                let v: Vec<f32> = (0..nv).map(|i| f32_a(ofs_vd + i * 4)).collect();
                if v.iter().any(|x| !x.is_finite()) {
                    return Err(invalide(format!("MH2O {idx}/{couche} : sommets non finis")));
                }
                v.into_iter().map(arrondi_milli).collect()
            } else {
                vec![arrondi_milli(mnh); nv]
            };
            let height = vheights.iter().copied().fold(f32::MIN, f32::max);
            out.push(CoucheEau {
                ix,
                iy,
                kind: famille(ltype),
                height,
                mask,
                liquid_id: ltype,
                layer: couche,
                rect: [xo, yo, w, h],
                vheights,
            });
        }
    }
    Ok(out)
}

/// Drapeaux MCNK signalant un liquide MCLQ (client 1.12 / 2.x).
const LQ_RIVIERE: u32 = 0x04;
const LQ_OCEAN: u32 = 0x08;
const LQ_MAGMA: u32 = 0x10;
const LQ_VASE: u32 = 0x20;

/// Eau MCLQ (ADT vanilla/TBC), port de `wow_adt.parse_water` : une surface plate par MCNK, à
/// la hauteur maximale du bloc, avec le masque des tuiles actives. MCLQ n'a pas de FourCC : le
/// bloc est repéré par l'en-tête du MCNK (offset 0x60, taille 0x64) et validé par ses deux
/// premiers flottants (min <= max), en essayant les deux bases d'offset.
pub fn parse_mclq(adt: &[u8]) -> Vec<CoucheEau> {
    let mut out = Vec::new();
    let mut off = 0usize;
    while off + 8 <= adt.len() {
        let tag = &adt[off..off + 4];
        let Some(taille) = adt.get(off + 4..off + 8).map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize) else { break };
        let d = off + 8;
        if (tag == b"MCNK" || tag == b"KNCM") && d + 128 <= adt.len() {
            lire_mclq_du_mcnk(adt, d, &mut out);
        }
        off = d.saturating_add(taille);
    }
    out
}

fn lire_mclq_du_mcnk(adt: &[u8], d: usize, out: &mut Vec<CoucheEau>) {
    let u32_at = |o: usize| u32::from_le_bytes(adt[o..o + 4].try_into().unwrap());
    let (flags, ix, iy) = (u32_at(d), u32_at(d + 4) as usize, u32_at(d + 8) as usize);
    if flags & (LQ_RIVIERE | LQ_OCEAN | LQ_MAGMA | LQ_VASE) == 0 {
        return;
    }
    let (ofs, taille) = (u32_at(d + 0x60) as usize, u32_at(d + 0x64) as usize);
    if ofs == 0 || taille < 8 {
        return;
    }
    let kind = if flags & LQ_OCEAN != 0 {
        "ocean"
    } else if flags & LQ_MAGMA != 0 {
        "magma"
    } else if flags & LQ_VASE != 0 {
        "slime"
    } else {
        "water"
    };
    for base in [d + ofs, (d + ofs).wrapping_sub(8)] {
        if base.checked_add(8).is_none_or(|f| f > adt.len()) {
            continue;
        }
        let mn = f32::from_le_bytes(adt[base..base + 4].try_into().unwrap());
        let mx = f32::from_le_bytes(adt[base + 4..base + 8].try_into().unwrap());
        if !(mn.is_finite() && mx.is_finite() && -2000.0 < mn && mn <= mx && mx < 4000.0) {
            continue;
        }
        let mask = if taille >= 720 && base + 720 <= adt.len() {
            adt[base + 656..base + 720]
                .iter()
                .enumerate()
                .filter(|(_, &t)| t & 0x08 == 0 && t != 0x0F)
                .fold(0u64, |m, (i, _)| m | (1u64 << i))
        } else {
            u64::MAX
        };
        if mask != 0 {
            let h = arrondi_milli(mx);
            // TSK-742 : les 81 hauteurs de sommet (float a l'octet 4 de chaque
            // sommet de 8 octets, WoWee `parseMCLQ`). Une surface etait posee a plat
            // sur la hauteur maximale du chunk : une riviere qui descend une pente
            // flottait donc au niveau de son point le plus haut, jusqu'a 12 yards
            // au-dessus du sol (mesure : 86,7 contre 74,1 donnes par `.gps`). Absentes
            // ou toutes nulles, on retombe sur la hauteur maximale.
            let mut sommets: Vec<f32> = Vec::with_capacity(81);
            if taille >= 656 && base + 656 <= adt.len() {
                for i in 0..81 {
                    let o = base + 8 + i * 8 + 4;
                    sommets.push(f32::from_le_bytes(adt[o..o + 4].try_into().unwrap()));
                }
            }
            let utilisables = sommets.len() == 81
                && sommets.iter().all(|v| v.is_finite())
                && sommets.iter().any(|v| *v != 0.0);
            let vheights: Vec<f32> = if utilisables {
                sommets.into_iter().map(arrondi_milli).collect()
            } else {
                vec![h; 81]
            };
            out.push(CoucheEau {
                ix,
                iy,
                kind,
                height: h,
                mask,
                liquid_id: 0,
                layer: 0,
                rect: [0, 0, 8, 8],
                vheights,
            });
        }
        return;
    }
}

/// Eau d'un ADT, quel que soit son format : MH2O (3.x) s'il existe, sinon MCLQ (1.12 / 2.x).
/// Un ADT lisible sans eau donne une liste vide : c'est une réponse, pas un échec.
pub fn parse_eau(adt: &[u8]) -> io::Result<Vec<CoucheEau>> {
    if a_mh2o(adt) {
        parse_mh2o(adt)
    } else {
        Ok(parse_mclq(adt))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ADT minimal : un seul chunk MH2O dont le MCNK 5/2 porte une couche fabriquée.
    fn adt_avec(instance: [u8; 24], bitmap: &[u8], sommets: &[f32]) -> Vec<u8> {
        let mut d = vec![0u8; 256 * 12];
        let idx = 2 * 16 + 5;
        let ofs_inst = d.len() as u32;
        d[idx * 12..idx * 12 + 4].copy_from_slice(&ofs_inst.to_le_bytes());
        d[idx * 12 + 4..idx * 12 + 8].copy_from_slice(&1u32.to_le_bytes());
        let mut inst = instance;
        let ofs_bm = if bitmap.is_empty() { 0 } else { ofs_inst + 24 };
        let ofs_vd = if sommets.is_empty() { 0 } else { ofs_inst + 24 + bitmap.len() as u32 };
        inst[16..20].copy_from_slice(&ofs_bm.to_le_bytes());
        inst[20..24].copy_from_slice(&ofs_vd.to_le_bytes());
        d.extend_from_slice(&inst);
        d.extend_from_slice(bitmap);
        for s in sommets {
            d.extend_from_slice(&s.to_le_bytes());
        }
        let mut adt = b"MH2O".to_vec();
        adt.extend_from_slice(&(d.len() as u32).to_le_bytes());
        adt.extend_from_slice(&d);
        adt
    }

    fn instance(ltype: u16, vfmt: u16, mnh: f32, rect: [u8; 4]) -> [u8; 24] {
        let mut i = [0u8; 24];
        i[0..2].copy_from_slice(&ltype.to_le_bytes());
        i[2..4].copy_from_slice(&vfmt.to_le_bytes());
        i[4..8].copy_from_slice(&mnh.to_le_bytes());
        i[8..12].copy_from_slice(&mnh.to_le_bytes());
        i[12..16].copy_from_slice(&rect);
        i
    }

    #[test]
    fn sans_chunk_mh2o_la_liste_est_vide() {
        assert!(parse_mh2o(&[]).unwrap().is_empty());
        assert!(!a_mh2o(b"MVER\x04\0\0\0\x12\0\0\0"));
    }

    #[test]
    fn le_masque_suit_le_bitmap_et_le_decalage_du_rectangle() {
        // rectangle 2x1 en (x=3, y=4), seule la 2e cellule existe -> bit 4*8+3+1 = 36
        let adt = adt_avec(instance(5, 0, 10.0, [3, 4, 2, 1]), &[0b10], &[10.0, 11.0, 12.0, 13.0, 14.0, 15.0]);
        let c = parse_mh2o(&adt).unwrap();
        assert_eq!(c.len(), 1);
        assert_eq!((c[0].ix, c[0].iy, c[0].kind, c[0].rect), (5, 2, "water", [3, 4, 2, 1]));
        assert_eq!(c[0].mask, 1u64 << 36);
        assert_eq!(c[0].vheights.len(), 6);
        assert_eq!(c[0].height, 15.0);
    }

    #[test]
    fn sans_bitmap_toutes_les_cellules_du_rectangle_existent() {
        let adt = adt_avec(instance(6, 0, 1.0, [0, 0, 2, 2]), &[], &[1.0; 9]);
        let c = parse_mh2o(&adt).unwrap();
        assert_eq!(c[0].mask, 0b11 | (0b11 << 8));
        assert_eq!(c[0].kind, "ocean");
    }

    #[test]
    fn le_format_sans_hauteurs_donne_une_surface_plate_a_min_height() {
        let adt = adt_avec(instance(1, 2, 7.25, [0, 0, 1, 1]), &[], &[]);
        assert_eq!(parse_mh2o(&adt).unwrap()[0].vheights, vec![7.25; 4]);
    }

    #[test]
    fn un_rectangle_hors_du_chunk_ou_un_bloc_tronque_sont_des_erreurs() {
        let adt = adt_avec(instance(1, 0, 1.0, [7, 0, 2, 1]), &[], &[1.0; 4]);
        assert!(parse_mh2o(&adt).is_err());
        let mut tronque = b"MH2O".to_vec();
        tronque.extend_from_slice(&100u32.to_le_bytes());
        tronque.extend_from_slice(&[0u8; 100]);
        assert!(parse_mh2o(&tronque).is_err());
    }

    /// Oracle indépendant : l'export Python (`wow_adt.parse_water_mh2o`) du même ADT du client
    /// WotLK HD. Ignoré si le client n'est pas monté.
    #[test]
    fn shadowglen_identique_a_l_export_python() {
        let d = quest3d_mpq::chemin_du_client_de_test();
        let Ok(set) = quest3d_mpq::MpqSet::open(d, &[format!("{d}/enUS")]) else {
            eprintln!("client WotLK absent : test ignoré");
            return;
        };
        let Some(adt) = set.read(r"World\Maps\Kalimdor\Kalimdor_30_12.adt") else {
            eprintln!("ADT absent : test ignoré");
            return;
        };
        let rust = parse_mh2o(&adt).unwrap();
        let Some(export) = fixture_eau("shadowglen_water_12_30.json") else { return };
        let py: Vec<serde_json::Value> = serde_json::from_str(&export).unwrap();
        assert_eq!(rust.len(), py.len(), "nombre de couches");
        for (r, p) in rust.iter().zip(&py) {
            assert_eq!(r.ix as u64, p["ix"].as_u64().unwrap());
            assert_eq!(r.iy as u64, p["iy"].as_u64().unwrap());
            assert_eq!(r.kind, p["type"].as_str().unwrap());
            assert_eq!(r.mask, p["mask"].as_u64().unwrap(), "masque {}/{}", r.ix, r.iy);
            assert_eq!(r.layer as u64, p["layer"].as_u64().unwrap());
            let rect: Vec<u64> = p["rect"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()).collect();
            assert_eq!(r.rect.iter().map(|&v| v as u64).collect::<Vec<_>>(), rect);
            let vh: Vec<f32> = p["vheights"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap() as f32).collect();
            assert_eq!(r.vheights, vh, "hauteurs {}/{}", r.ix, r.iy);
        }
    }

    /// TSK-1450 : les releves d'eau (tires du client) ne sont pas dans le depot public : sans eux, test ignore.
    fn fixture_eau(nom: &str) -> Option<String> {
        let texte = std::fs::read_to_string(format!("{}/../tests_data/water/{nom}", env!("CARGO_MANIFEST_DIR"))).ok();
        if texte.is_none() {
            eprintln!("tests_data/water/{nom} absent : test ignore");
        }
        texte
    }

    /// Oracle : export Python (`parse_water`) du client vanilla Capybara pour les tuiles 12_30
    /// et 12_29 de Kalimdor ; chaque couche doit se retrouver bit pour bit.
    fn verifier_mclq(tuile: &str, export: &str) {
        let Some(export) = fixture_eau(export) else { return };
        let d = &quest3d_mpq::wow("clients/Capybara WoW v1181 HD v3 2/Game/Data");
        let Ok(set) = quest3d_mpq::MpqSet::open(d, &[] as &[&str]) else {
            eprintln!("client vanilla absent : test ignoré");
            return;
        };
        let (tx, ty) = tuile.split_once('_').unwrap();
        let Some(adt) = set.read(&format!(r"World\Maps\Kalimdor\Kalimdor_{ty}_{tx}.adt")) else {
            eprintln!("ADT absent : test ignoré");
            return;
        };
        assert!(!a_mh2o(&adt), "ce client doit être en MCLQ");
        let rust = parse_eau(&adt).unwrap();
        let py: Vec<serde_json::Value> = serde_json::from_str(&export).unwrap();
        assert_eq!(rust.len(), py.len(), "nombre de couches");
        for (r, p) in rust.iter().zip(&py) {
            assert_eq!((r.ix as u64, r.iy as u64), (p["ix"].as_u64().unwrap(), p["iy"].as_u64().unwrap()));
            assert_eq!(r.kind, p["type"].as_str().unwrap());
            assert_eq!(r.mask, p["mask"].as_u64().unwrap(), "masque {}/{}", r.ix, r.iy);
            assert!((r.height as f64 - p["height"].as_f64().unwrap()).abs() < 0.0005);
        }
    }

    #[test]
    fn mclq_12_30_identique_a_l_export_python() {
        verifier_mclq("12_30", "mclq_capybara_12_30.json");
    }

    #[test]
    fn mclq_12_29_identique_a_l_export_python() {
        verifier_mclq("12_29", "mclq_capybara_12_29.json");
    }

    #[test]
    fn un_adt_sans_eau_donne_une_liste_vide() {
        assert!(parse_eau(b"MVER\x04\0\0\0\x12\0\0\0").unwrap().is_empty());
    }
}
