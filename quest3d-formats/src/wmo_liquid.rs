//! TSK-756 C01 -- liquide interne des WMO (MLIQ), lu depuis les MPQ.
//!
//! Port Rust de `wow_wmo.wmo_liquids` (quest-manager). Positions en espace local du WMO
//! (Z vers le haut) ; l'appelant les compose avec le placement du bâtiment.
//!
//! En-tête MLIQ (30 octets) : `xverts`, `yverts`, `xtiles`, `ytiles` (4 u32), base 3 f32,
//! `matId` u16. Puis `xverts*yverts` sommets de 8 octets (hauteur de surface à +4, f32), puis
//! `xtiles*ytiles` octets de drapeaux de tuile (bit 0x08 = tuile sèche, sans liquide).

/// Côté d'une tuile de liquide, en yards (tuile ADT / 128), même unité que le MCLQ.
pub const LIQUID_TILE: f32 = 533.333_3 / 128.0;

/// Une grille MLIQ d'un groupe WMO.
#[derive(Debug, Clone, PartialEq)]
pub struct GrilleLiquide {
    /// TSK-946 : famille de materiau (`water`, `ocean`, `magma`, `slime`) d'apres le `liquid_type`
    /// du groupe (`MOGP`, meme numerotation que `LiquidType.dbc`) ; 15 renvoie au quartet bas des
    /// drapeaux de tuile (0 eau, 1 ocean, 2 magma, 3 vase).
    pub kind: &'static str,
    pub base: [f32; 3],
    pub xv: usize,
    pub yv: usize,
    pub xt: usize,
    pub yt: usize,
    /// `heights[j*xv+i]` : hauteur de surface au coin local `(base.x + i*TILE, base.y + j*TILE)`.
    pub heights: Vec<f32>,
    /// `flags[j*xt+i]` : octet de rendu de la tuile.
    pub flags: Vec<u8>,
}

fn u32_a(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(o..o.checked_add(4)?)?.try_into().ok()?))
}

fn f32_a(b: &[u8], o: usize) -> Option<f32> {
    Some(f32::from_le_bytes(b.get(o..o.checked_add(4)?)?.try_into().ok()?))
}

fn est(tag: &[u8], nom: &[u8; 4]) -> bool {
    let inverse = [nom[3], nom[2], nom[1], nom[0]];
    tag == nom || tag == inverse
}

/// Grilles MLIQ d'un fichier de groupe WMO.
pub fn grilles_du_groupe(g: &[u8]) -> Vec<GrilleLiquide> {
    const ENTETE_MOGP: usize = 68;
    let mut out = Vec::new();
    let mut off = 0usize;
    while off + 8 <= g.len() {
        let tag = &g[off..off + 4];
        let Some(taille) = u32_a(g, off + 4).map(|t| t as usize) else { break };
        let d = off + 8;
        if est(tag, b"MOGP") {
            let fin = d.saturating_add(taille).min(g.len());
            let liquid_type = u32_a(g, d + 52).unwrap_or(0);
            let mut p = d + ENTETE_MOGP;
            while p + 8 <= fin {
                let t = &g[p..p + 4];
                let Some(s) = u32_a(g, p + 4).map(|s| s as usize) else { break };
                let sd = p + 8;
                if est(t, b"MLIQ") && sd + 30 <= g.len() {
                    if let Some(mut grille) = lire_mliq(g, sd) {
                        grille.kind = famille_du_groupe(liquid_type, &grille.flags);
                        out.push(grille);
                    }
                }
                p = sd.saturating_add(s);
            }
        }
        off = d.saturating_add(taille);
    }
    out
}

fn lire_mliq(g: &[u8], d: usize) -> Option<GrilleLiquide> {
    let (xv, yv, xt, yt) = (
        u32_a(g, d)? as usize,
        u32_a(g, d + 4)? as usize,
        u32_a(g, d + 8)? as usize,
        u32_a(g, d + 12)? as usize,
    );
    let base = [f32_a(g, d + 16)?, f32_a(g, d + 20)?, f32_a(g, d + 24)?];
    let nv = xv.checked_mul(yv)?;
    let nt = xt.checked_mul(yt)?;
    if nv == 0 || nt == 0 {
        return None;
    }
    let vbase = d + 30;
    let fbase = vbase.checked_add(nv.checked_mul(8)?)?;
    if fbase.checked_add(nt)? > g.len() {
        return None;
    }
    let heights = (0..nv).map(|k| f32_a(g, vbase + k * 8 + 4)).collect::<Option<Vec<_>>>()?;
    Some(GrilleLiquide { kind: "water", base, xv, yv, xt, yt, heights, flags: g[fbase..fbase + nt].to_vec() })
}

/// TSK-946 : famille de liquide d'un groupe. Le `liquid_type` suit `LiquidType.dbc` (1 eau, 2 ocean,
/// 3 magma, 4 vase, puis les variantes lentes et rapides) ; 15 (« vert / selon la tuile ») et 0
/// s'en remettent au quartet bas des drapeaux de la premiere tuile mouillee (0 eau, 1 ocean,
/// 2 magma, 3 vase), comme le client avant le drapeau `use_liquid_type_dbc_id`.
fn famille_du_groupe(liquid_type: u32, drapeaux: &[u8]) -> &'static str {
    if liquid_type != 0 && liquid_type != 15 {
        return crate::adt_water::famille(liquid_type.min(u16::MAX as u32) as u16);
    }
    let tuile = drapeaux.iter().find(|f| *f & 0x08 == 0).copied().unwrap_or(0);
    match tuile & 0x03 {
        1 => "ocean",
        2 => "magma",
        3 => "slime",
        _ => "water",
    }
}

/// Toutes les grilles liquides d'un WMO (racine + groupes `<base>_NNN.wmo`).
/// TSK-1425 : `lire` rend les octets d'un fichier par son nom (`MpqSet::read` chez l'appelant) ; ce
/// crate ne connait pas l'archive.
pub fn grilles_du_wmo(lire: impl Fn(&str) -> Option<Vec<u8>>, chemin_racine: &str) -> Vec<GrilleLiquide> {
    let Some(racine) = lire(chemin_racine) else {
        return Vec::new();
    };
    let mut n_groupes = 0usize;
    let mut off = 0usize;
    while off + 8 <= racine.len() {
        let Some(taille) = u32_a(&racine, off + 4).map(|t| t as usize) else { break };
        if est(&racine[off..off + 4], b"MOHD") {
            n_groupes = u32_a(&racine, off + 8 + 4).unwrap_or(0) as usize;
        }
        off = off.saturating_add(8).saturating_add(taille);
    }
    let base = chemin_racine
        .strip_suffix(".wmo")
        .or_else(|| chemin_racine.strip_suffix(".WMO"))
        .unwrap_or(chemin_racine);
    (0..n_groupes)
        .filter_map(|i| lire(&format!("{base}_{i:03}.wmo")))
        .flat_map(|g| grilles_du_groupe(&g))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn groupe_avec_mliq(xv: u32, yv: u32, xt: u32, yt: u32, flags: &[u8]) -> Vec<u8> {
        let mut mliq = Vec::new();
        for v in [xv, yv, xt, yt] {
            mliq.extend_from_slice(&v.to_le_bytes());
        }
        for b in [10.0f32, 20.0, 30.0] {
            mliq.extend_from_slice(&b.to_le_bytes());
        }
        mliq.extend_from_slice(&0u16.to_le_bytes());
        for k in 0..(xv * yv) {
            mliq.extend_from_slice(&0u32.to_le_bytes());
            mliq.extend_from_slice(&(100.0 + k as f32).to_le_bytes());
        }
        mliq.extend_from_slice(flags);
        let mut mogp = vec![0u8; 68];
        mogp.extend_from_slice(b"QILM");
        mogp.extend_from_slice(&(mliq.len() as u32).to_le_bytes());
        mogp.extend_from_slice(&mliq);
        let mut g = b"PGOM".to_vec();
        g.extend_from_slice(&(mogp.len() as u32).to_le_bytes());
        g.extend_from_slice(&mogp);
        g
    }

    #[test]
    fn lit_une_grille_avec_ses_hauteurs_et_drapeaux() {
        let g = groupe_avec_mliq(3, 2, 2, 1, &[0x00, 0x08]);
        let r = grilles_du_groupe(&g);
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].xv, r[0].yv, r[0].xt, r[0].yt), (3, 2, 2, 1));
        assert_eq!(r[0].base, [10.0, 20.0, 30.0]);
        assert_eq!(r[0].heights, vec![100.0, 101.0, 102.0, 103.0, 104.0, 105.0]);
        assert_eq!(r[0].flags, vec![0x00, 0x08]);
    }

    #[test]
    fn une_grille_tronquee_ou_vide_est_ignoree() {
        let mut g = groupe_avec_mliq(3, 2, 2, 1, &[0x00, 0x08]);
        g.truncate(g.len() - 1);
        assert!(grilles_du_groupe(&g).is_empty());
        assert!(grilles_du_groupe(&groupe_avec_mliq(0, 0, 0, 0, &[])).is_empty());
        assert!(grilles_du_groupe(&[]).is_empty());
    }

    /// TSK-946 : la famille suit le `liquid_type` du groupe, ou le quartet de tuile pour 0 et 15.
    #[test]
    fn la_famille_de_liquide_vient_du_groupe_ou_de_la_tuile() {
        assert_eq!(famille_du_groupe(1, &[0]), "water");
        assert_eq!(famille_du_groupe(3, &[0]), "magma");
        assert_eq!(famille_du_groupe(4, &[0]), "slime");
        assert_eq!(famille_du_groupe(14, &[0]), "ocean");
        assert_eq!(famille_du_groupe(15, &[0x08, 0x02]), "magma");
        assert_eq!(famille_du_groupe(0, &[0x01]), "ocean");
        assert_eq!(famille_du_groupe(0, &[]), "water");
    }
}
