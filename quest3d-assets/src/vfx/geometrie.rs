//! TSK-1009 etape 5, partie 3 -- la geometrie des modeles d'effet (`spell_vfx_geometry_table.json`),
//! portage a l'identique de `wow_m2.load_m2` et `wow_spell_vfx_geometry_patch._submesh_to_dict` :
//! sommets (position, normale, UV avec V retourne), vue `00.skin`, un sous-maillage par section
//! re-indexe localement, texture (unite -> table de correspondance -> textures de fichier),
//! melange et drapeaux du materiau, defilement d'UV de la premiere animation de texture (la vue
//! `.skin` du script ne lit pas l'indice d'animation : il vaut toujours 0).

use serde::Serialize;

const TAILLE_SOMMET: usize = 48;

fn u16_a(d: &[u8], o: usize) -> Option<u16> {
    d.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]))
}
fn u32_a(d: &[u8], o: usize) -> Option<u32> {
    d.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}
fn f32_a(d: &[u8], o: usize) -> Option<f32> {
    u32_a(d, o).map(f32::from_bits)
}
fn propre(v: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        0.0
    }
}
fn paire(d: &[u8], o: usize) -> Option<(usize, usize)> {
    Some((u32_a(d, o)? as usize, u32_a(d, o + 4)? as usize))
}

/// Un sous-maillage, au format de `quest3d_vfx::M2MeshSubmeshData`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SousMaillage {
    pub verts: Vec<[f32; 3]>,
    pub norms: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub tris: Vec<[u32; 3]>,
    pub tex: Option<String>,
    pub blend: Option<u16>,
    pub material_flags: Option<u16>,
    pub uv_scroll: Option<[f32; 2]>,
}

/// Les sous-maillages d'un modele (`{"submeshes": [...]}`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Geometrie {
    pub submeshes: Vec<SousMaillage>,
}

/// La vue `.skin` : indices, triangles, sections `(debut, nombre)`, unites `(section, combo, materiau)`.
type Vue = (Vec<u16>, Vec<u16>, Vec<(usize, usize)>, Vec<(usize, usize, usize)>);

fn lire_la_vue(s: &[u8]) -> Option<Vue> {
    if s.get(..4)? != b"SKIN" {
        return None;
    }
    let (n_idx, o_idx) = paire(s, 4)?;
    let (n_tri, o_tri) = paire(s, 12)?;
    let (n_sub, o_sub) = paire(s, 28)?;
    let (n_tu, o_tu) = paire(s, 36)?;
    let indices = (0..n_idx).map(|i| u16_a(s, o_idx + i * 2)).collect::<Option<Vec<_>>>()?;
    let triangles = (0..n_tri).map(|i| u16_a(s, o_tri + i * 2)).collect::<Option<Vec<_>>>()?;
    let sections = (0..n_sub).map(|i| Some((u16_a(s, o_sub + i * 48 + 8)? as usize, u16_a(s, o_sub + i * 48 + 10)? as usize))).collect::<Option<Vec<_>>>()?;
    let unites = (0..n_tu)
        .map(|i| {
            let b = o_tu + i * 24;
            Some((u16_a(s, b + 4)? as usize, u16_a(s, b + 16)? as usize, u16_a(s, b + 10)? as usize))
        })
        .collect::<Option<Vec<_>>>()?;
    Some((indices, triangles, sections, unites))
}

/// `_read_uvanimations` : vitesse de defilement `(du, dv)` par animation de texture, lue comme le
/// script (premiers temps et premiere/derniere cle de la piste de translation, sans sous-pistes).
fn defilements(d: &[u8]) -> Vec<(f32, f32)> {
    let Some((n, o)) = paire(d, 0x60) else { return Vec::new() };
    (0..n)
        .map(|i| {
            let b = o + i * 60;
            let lu = || -> Option<(f32, f32)> {
                let (n_ts, o_ts) = paire(d, b + 4)?;
                let (n_k, o_k) = paire(d, b + 12)?;
                if n_ts < 2 || n_k < 2 || o_ts + n_ts * 4 > d.len() || o_k + n_k * 12 > d.len() {
                    return None;
                }
                let (t0, t1) = (u32_a(d, o_ts)?, u32_a(d, o_ts + 4)?);
                let p0 = (f32_a(d, o_k)?, f32_a(d, o_k + 4)?);
                let fin = o_k + (n_k - 1) * 12;
                let p1 = (f32_a(d, fin)?, f32_a(d, fin + 4)?);
                let mut dt = if t1 > t0 { f64::from(t1 - t0) / 1000.0 } else { 1.0 };
                if dt <= 0.001 {
                    dt = 1.0;
                }
                Some(((f64::from(p1.0 - p0.0) / dt) as f32, (f64::from(p1.1 - p0.1) / dt) as f32))
            };
            if b + 20 > d.len() {
                (0.0, 0.0)
            } else {
                lu().unwrap_or((0.0, 0.0))
            }
        })
        .collect()
}

/// `load_m2` : `Ok(None)` si le modele n'a pas de geometrie (version autre, vue absente, aucun
/// sommet ou aucune face), `Err` s'il est illisible (le script l'ecrit dans `geometry_errors`).
pub fn lire_la_geometrie(m2: &[u8], vue: Option<&[u8]>) -> Result<Option<Geometrie>, String> {
    if m2.len() < 0x9C || &m2[..4] != b"MD20" {
        return Ok(None);
    }
    let version = u32_a(m2, 4).unwrap_or(0);
    if !(260..=264).contains(&version) {
        return Ok(None);
    }
    let Some(vue) = vue.and_then(lire_la_vue) else { return Ok(None) };
    let illisible = || "geometrie hors du fichier".to_string();
    let (n_sommets, o_sommets) = paire(m2, 0x3C).ok_or_else(illisible)?;
    if n_sommets == 0 {
        return Ok(None);
    }
    if o_sommets + n_sommets * TAILLE_SOMMET > m2.len() {
        return Err(illisible());
    }
    let sommet = |i: usize| -> ([f32; 3], [f32; 3], [f32; 2]) {
        let o = o_sommets + i * TAILLE_SOMMET;
        let lire = |k: usize| propre(f32_a(m2, o + k).unwrap_or(0.0));
        ([lire(0), lire(4), lire(8)], [lire(0x14), lire(0x18), lire(0x1C)], [lire(0x20), propre(1.0 - lire(0x24))])
    };
    // Textures de fichier (type 0, nom non vide), table de correspondance, materiaux.
    let (n_tex, o_tex) = paire(m2, 0x50).ok_or_else(illisible)?;
    let textures: Vec<Option<String>> = (0..n_tex)
        .map(|i| {
            let b = o_tex + i * 16;
            let (genre, l, p) = (u32_a(m2, b)?, u32_a(m2, b + 8)? as usize, u32_a(m2, b + 12)? as usize);
            Some(if genre == 0 && l > 0 {
                let brut = m2.get(p..(p + l).min(m2.len())).unwrap_or(&[]);
                let fin = brut.iter().position(|&c| c == 0).unwrap_or(brut.len());
                Some(brut[..fin].iter().map(|&c| c as char).collect())
            } else {
                None
            })
        })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(illisible)?;
    let (n_mat, o_mat) = paire(m2, 0x70).ok_or_else(illisible)?;
    let materiaux = (0..n_mat).map(|i| Some((u16_a(m2, o_mat + i * 4)?, u16_a(m2, o_mat + i * 4 + 2)?))).collect::<Option<Vec<_>>>().ok_or_else(illisible)?;
    let (n_tl, o_tl) = paire(m2, 0x80).ok_or_else(illisible)?;
    let correspondance = (0..n_tl).map(|i| u16_a(m2, o_tl + i * 2)).collect::<Option<Vec<_>>>().ok_or_else(illisible)?;
    let animations = defilements(m2);

    let (indices, triangles, sections, unites) = vue;
    let mut tex: std::collections::HashMap<usize, Option<String>> = Default::default();
    let mut melange: std::collections::HashMap<usize, (u16, u16)> = Default::default();
    let mut defile: std::collections::HashMap<usize, (f32, f32)> = Default::default();
    for (section, combo, mat) in unites {
        let t = correspondance.get(combo).and_then(|&ti| textures.get(ti as usize).cloned()).flatten();
        tex.entry(section).or_insert(t);
        if let Some(&m) = materiaux.get(mat) {
            melange.entry(section).or_insert(m);
        }
        if let Some(&r) = animations.first() {
            if r != (0.0, 0.0) {
                defile.entry(section).or_insert(r);
            }
        }
    }
    let mut submeshes = Vec::new();
    for (si, &(debut, nombre)) in sections.iter().enumerate() {
        let (mut verts, mut norms, mut uvs, mut tris) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut locaux: std::collections::HashMap<usize, u32> = Default::default();
        let mut k = debut;
        // `range(debut, debut + nombre - 2, 3)` du script.
        while k + 2 < debut + nombre {
            let mut tri = [0u32; 3];
            #[allow(clippy::needless_range_loop)] // TSK-1417 : l'indice sert aussi a lire triangles[k + j]
            for j in 0..3 {
                let t = *triangles.get(k + j).ok_or_else(illisible)? as usize;
                let g = *indices.get(t).ok_or_else(illisible)? as usize;
                if g >= n_sommets {
                    return Err(illisible());
                }
                let local = *locaux.entry(g).or_insert_with(|| {
                    let (p, n, uv) = sommet(g);
                    verts.push(p);
                    norms.push(n);
                    uvs.push(uv);
                    (verts.len() - 1) as u32
                });
                tri[j] = local;
            }
            tris.push(tri);
            k += 3;
        }
        if !tris.is_empty() {
            let m = melange.get(&si);
            submeshes.push(SousMaillage {
                verts,
                norms,
                uvs,
                tris,
                tex: tex.get(&si).cloned().flatten(),
                blend: m.map(|m| m.1),
                material_flags: m.map(|m| m.0),
                uv_scroll: defile.get(&si).map(|&(u, v)| [propre(u), propre(v)]),
            });
        }
    }
    Ok((!submeshes.is_empty()).then_some(Geometrie { submeshes }))
}

/// Le chemin de la vue d'un modele : `X.m2` -> `X00.skin`.
pub fn chemin_de_la_vue(m2: &str) -> String {
    format!("{}00.skin", &m2[..m2.len().saturating_sub(3)])
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::vfx::emetteurs::tests::M2;

    /// Un quad (4 sommets, 2 triangles) texture et une section vide ; materiau additif, defilement.
    pub fn modele_et_vue() -> (Vec<u8>, Vec<u8>) {
        let mut m = M2::nouveau(264);
        let mut sommets = Vec::new();
        for (x, y, u, v) in [(0.0f32, 0.0f32, 0.0f32, 0.0f32), (1.0, 0.0, 1.0, 0.0), (1.0, 1.0, 1.0, 1.0), (0.0, 1.0, 0.0, 1.0)] {
            let mut s = vec![0u8; TAILLE_SOMMET];
            s[0..4].copy_from_slice(&x.to_le_bytes());
            s[4..8].copy_from_slice(&y.to_le_bytes());
            s[0x1C..0x20].copy_from_slice(&1f32.to_le_bytes());
            s[0x20..0x24].copy_from_slice(&u.to_le_bytes());
            s[0x24..0x28].copy_from_slice(&v.to_le_bytes());
            sommets.extend(s);
        }
        let o = m.ajouter(&sommets);
        m.poser_u32(0x3C, 4);
        m.poser_u32(0x40, o as u32);
        let nom = m.ajouter(b"SPELLS\\Beam.blp\0");
        let t = m.ajouter(&[[0u8; 8].as_slice(), &16u32.to_le_bytes(), &(nom as u32).to_le_bytes(), &[1u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]].concat());
        m.poser_u32(0x50, 2);
        m.poser_u32(0x54, t as u32);
        let mat = m.ajouter(&[0x10u16.to_le_bytes(), 4u16.to_le_bytes()].concat());
        m.poser_u32(0x70, 1);
        m.poser_u32(0x74, mat as u32);
        let tl = m.ajouter(&0u16.to_le_bytes());
        m.poser_u32(0x80, 1);
        m.poser_u32(0x84, tl as u32);
        // Animation de texture : translation de (0,0) a (2,1) en 1000 ms -> (2, 1) par seconde.
        let ts = m.ajouter(&[0u32.to_le_bytes(), 1000u32.to_le_bytes()].concat());
        let ks = m.ajouter(&[0f32, 0.0, 0.0, 2.0, 1.0, 0.0].iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<_>>());
        let mut anim = vec![0u8; 60];
        anim[4..8].copy_from_slice(&2u32.to_le_bytes());
        anim[8..12].copy_from_slice(&(ts as u32).to_le_bytes());
        anim[12..16].copy_from_slice(&2u32.to_le_bytes());
        anim[16..20].copy_from_slice(&(ks as u32).to_le_bytes());
        let a = m.ajouter(&anim);
        m.poser_u32(0x60, 1);
        m.poser_u32(0x64, a as u32);

        let mut s = vec![0u8; 44];
        s[..4].copy_from_slice(b"SKIN");
        let poser = |s: &mut Vec<u8>, o: usize, v: u32| s[o..o + 4].copy_from_slice(&v.to_le_bytes());
        let idx = s.len();
        s.extend([0u16, 1, 2, 3].iter().flat_map(|v| v.to_le_bytes()));
        let tri = s.len();
        s.extend([0u16, 1, 2, 0, 2, 3].iter().flat_map(|v| v.to_le_bytes()));
        let sub = s.len();
        let mut sec = vec![0u8; 96];
        sec[10..12].copy_from_slice(&6u16.to_le_bytes()); // section 0 : triangles 0..6
        sec[48 + 8..48 + 10].copy_from_slice(&6u16.to_le_bytes()); // section 1 : vide
        s.extend(sec);
        let tu = s.len();
        let mut unite = vec![0u8; 24];
        unite[4..6].copy_from_slice(&0u16.to_le_bytes());
        unite[10..12].copy_from_slice(&0u16.to_le_bytes());
        unite[16..18].copy_from_slice(&0u16.to_le_bytes());
        s.extend(unite);
        poser(&mut s, 4, 4);
        poser(&mut s, 8, idx as u32);
        poser(&mut s, 12, 6);
        poser(&mut s, 16, tri as u32);
        poser(&mut s, 28, 2);
        poser(&mut s, 32, sub as u32);
        poser(&mut s, 36, 1);
        poser(&mut s, 40, tu as u32);
        (m.d, s)
    }

    #[test]
    fn la_geometrie_se_lit_comme_load_m2() {
        let (m2, vue) = modele_et_vue();
        let g = lire_la_geometrie(&m2, Some(&vue)).unwrap().unwrap();
        assert_eq!(g.submeshes.len(), 1, "la section vide est ecartee");
        let s = &g.submeshes[0];
        assert_eq!(s.verts.len(), 4);
        assert_eq!(s.tris, vec![[0, 1, 2], [0, 2, 3]]);
        assert_eq!(s.uvs[2], [1.0, 0.0], "V retourne");
        assert_eq!(s.norms[0], [0.0, 0.0, 1.0]);
        assert_eq!((s.tex.as_deref(), s.blend, s.material_flags), (Some("SPELLS\\Beam.blp"), Some(4), Some(0x10)));
        assert_eq!(s.uv_scroll, Some([2.0, 1.0]));
        assert_eq!(lire_la_geometrie(&m2, None).unwrap(), None, "sans vue : rien");
        assert_eq!(chemin_de_la_vue("Spells\\Beam.m2"), "Spells\\Beam00.skin");
        let mut casse = vue.clone();
        casse[16..20].copy_from_slice(&9999u32.to_le_bytes());
        assert!(lire_la_geometrie(&m2, Some(&casse)).is_ok_and(|g| g.is_none()), "vue illisible : comme absente");
    }
}
