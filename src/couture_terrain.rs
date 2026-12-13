//! TSK-1416 : couture des normales du terrain entre deux tuiles ADT voisines.
//!
//! Les hauteurs des sommets d'un bord de tuile sont identiques des deux cotes (mesure :
//! ecart max 0,003 yd sur 30 tuiles de Dun Morogh), mais les normales `MCNR` de ce bord sont
//! calculees par l'outil de Blizzard tuile par tuile : 3 % des sommets partages different de plus
//! de 5 degres (jusqu'a 55), d'ou une marche d'eclairage le long du bord. A l'interieur d'une
//! tuile, d'un chunk a l'autre, l'ecart est nul (0,009 degre en moyenne).
//!
//! Correctif : chaque tuile garde les normales d'origine de ses sommets de bord ; quand une tuile
//! apparait ou change de niveau de detail, chaque sommet de bord partage recoit la moyenne
//! normalisee des normales d'origine de toutes les tuiles posees qui le possedent, dans les deux
//! maillages. Partir des normales d'origine rend l'operation idempotente (un rechargement ne
//! moyenne pas une moyenne). `QUEST3D_COUTURE_TERRAIN=0` la coupe.

use bevy::mesh::VertexAttributeValues;
use bevy::prelude::*;
use quest3d_formats::adt::{ADT_TILE_YD, QUAD_YD};
use std::collections::{HashMap, HashSet};

use crate::tiles::TerrainDeTuile;

/// Nombre de cases (sommets exterieurs - 1) sur le cote d'une tuile : 16 chunks x 8 cases.
const CASES_PAR_TUILE: i64 = 128;

/// Sommet exterieur repere dans la grille globale des sommets exterieurs (ligne nord-sud, colonne
/// est-ouest), commune a toutes les tuiles et independante de l'origine de la scene.
pub type Cle = (i64, i64);

#[derive(Clone, Debug)]
pub struct SommetDeBord {
    pub indice: u32,
    pub cle: Cle,
    pub normale: Vec3,
}

/// Normales d'origine des sommets de bord d'un maillage de terrain (celui de `maillage`).
#[derive(Component)]
pub struct BordDeTuile {
    maillage: AssetId<Mesh>,
    sommets: Vec<SommetDeBord>,
}

pub fn couture_active() -> bool {
    quest3d_plateforme::env::var("QUEST3D_COUTURE_TERRAIN").map_or(true, |v| v.trim() != "0")
}

/// Sommets du bord de la tuile `tuile` (convention de `triangulate` : `tuile.0` porte l'axe
/// nord-sud, scene Z ; `tuile.1` l'axe ouest-est, scene X). Le coin nord-ouest de la tuile est le
/// minimum des positions en X et Z ; une tuile incomplete (etendue differente d'une tuile) n'est
/// pas cousue. Les sommets interieurs (decales d'une demi-case) ne tombent jamais sur la grille.
pub fn sommets_de_bord(positions: &[[f32; 3]], normales: &[[f32; 3]], tuile: (i32, i32)) -> Vec<SommetDeBord> {
    if positions.is_empty() || positions.len() != normales.len() {
        return Vec::new();
    }
    let (mut x0, mut x1, mut z0, mut z1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
    for p in positions {
        x0 = x0.min(p[0]);
        x1 = x1.max(p[0]);
        z0 = z0.min(p[2]);
        z1 = z1.max(p[2]);
    }
    let tolerance = QUAD_YD * 0.1;
    if ((x1 - x0) - ADT_TILE_YD).abs() > tolerance || ((z1 - z0) - ADT_TILE_YD).abs() > tolerance {
        return Vec::new();
    }
    let mut sommets = Vec::new();
    for (i, (p, n)) in positions.iter().zip(normales).enumerate() {
        let (fc, fl) = ((p[0] - x0) / QUAD_YD, (p[2] - z0) / QUAD_YD);
        let (c, l) = (fc.round(), fl.round());
        if (fc - c).abs() > 0.1 || (fl - l).abs() > 0.1 {
            continue;
        }
        let (c, l) = (c as i64, l as i64);
        if c != 0 && c != CASES_PAR_TUILE && l != 0 && l != CASES_PAR_TUILE {
            continue;
        }
        let cle = (tuile.0 as i64 * CASES_PAR_TUILE + l, tuile.1 as i64 * CASES_PAR_TUILE + c);
        sommets.push(SommetDeBord { indice: i as u32, cle, normale: Vec3::from_array(*n) });
    }
    sommets
}

/// Normale cousue de chaque sommet partage par au moins deux bords : moyenne normalisee des
/// normales d'origine. Un sommet present dans un seul bord n'y figure pas (il garde la sienne).
pub fn normales_cousues<'a>(bords: impl IntoIterator<Item = &'a [SommetDeBord]>) -> HashMap<Cle, Vec3> {
    let mut somme: HashMap<Cle, (Vec3, u32)> = HashMap::new();
    for bord in bords {
        // Un sommet de bord a la jonction de deux chunks existe deux fois dans la meme tuile (un par
        // chunk) : il ne compte qu'une fois par tuile.
        let mut vus = HashSet::new();
        for s in bord {
            if !vus.insert(s.cle) {
                continue;
            }
            let e = somme.entry(s.cle).or_insert((Vec3::ZERO, 0));
            e.0 += s.normale;
            e.1 += 1;
        }
    }
    somme
        .into_iter()
        .filter(|(_, (_, n))| *n >= 2)
        .filter_map(|(cle, (v, _))| v.try_normalize().map(|v| (cle, v)))
        .collect()
}

/// Ecrit les normales cousues dans les normales d'un maillage ; retourne le nombre de sommets changes.
pub fn appliquer(normales: &mut [[f32; 3]], bord: &[SommetDeBord], cousues: &HashMap<Cle, Vec3>) -> usize {
    let mut n = 0;
    for s in bord {
        if let (Some(v), Some(dst)) = (cousues.get(&s.cle), normales.get_mut(s.indice as usize)) {
            *dst = v.to_array();
            n += 1;
        }
    }
    n
}

fn voisinage(t: (i32, i32)) -> impl Iterator<Item = (i32, i32)> {
    (-1..=1).flat_map(move |a| (-1..=1).map(move |b| (t.0 + a, t.1 + b)))
}

/// Un terrain pose, son bord releve, et s'il est de la carte du joueur 2 (TSK-991 etape 4 ter).
type TerrainACoudre = (Entity, &'static TerrainDeTuile, &'static Mesh3d, Option<&'static BordDeTuile>, Has<quest3d_multi::cartes::DeLaCarte2>);

/// Releve le bord de chaque terrain nouveau (ou dont le maillage a change), puis recoud les
/// tuiles concernees et leurs voisines. Ne coute rien tant qu'aucun terrain ne change.
pub fn coudre_les_bords_du_terrain_system(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    terrains: Query<TerrainACoudre>,
    mut actif: Local<Option<bool>>,
) {
    if !*actif.get_or_insert_with(couture_active) {
        return;
    }
    #[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
    let mut nouveaux: Vec<(Entity, (i32, i32), AssetId<Mesh>, Vec<SommetDeBord>)> = Vec::new();
    // TSK-991 etape 4 ter : les tuiles de la carte du joueur 2 sont decalees (jamais voisines d'une
    // tuile de meme numero de la carte 1) ; a un joueur, aucune n'existe et rien ne change.
    let tuile_de = |terrain: &TerrainDeTuile, carte_2: bool| quest3d_multi::cartes::tuile_de_couture(terrain.tuile, carte_2);
    for (entite, terrain, mesh3d, bord, carte_2) in &terrains {
        let id = mesh3d.0.id();
        if bord.is_some_and(|b| b.maillage == id) {
            continue;
        }
        let Some(mesh) = meshes.get(id) else { continue };
        let (Some(VertexAttributeValues::Float32x3(p)), Some(VertexAttributeValues::Float32x3(n))) =
            (mesh.attribute(Mesh::ATTRIBUTE_POSITION), mesh.attribute(Mesh::ATTRIBUTE_NORMAL))
        else {
            continue;
        };
        let tuile = tuile_de(terrain, carte_2);
        nouveaux.push((entite, tuile, id, sommets_de_bord(p, n, tuile)));
    }
    if nouveaux.is_empty() {
        return;
    }
    let a_coudre: HashSet<(i32, i32)> = nouveaux.iter().flat_map(|(_, t, _, _)| voisinage(*t)).collect();
    // Bords de toutes les tuiles posees : ceux deja releves, et les nouveaux a leur place.
    let remplaces: HashSet<Entity> = nouveaux.iter().map(|(e, ..)| *e).collect();
    let mut cibles: Vec<(AssetId<Mesh>, &[SommetDeBord])> = Vec::new();
    let mut tous: Vec<&[SommetDeBord]> = Vec::new();
    for (entite, terrain, _, bord, carte_2) in &terrains {
        if let Some(b) = bord.filter(|_| !remplaces.contains(&entite)) {
            tous.push(&b.sommets);
            if a_coudre.contains(&tuile_de(terrain, carte_2)) {
                cibles.push((b.maillage, &b.sommets));
            }
        }
    }
    for (_, _, id, sommets) in &nouveaux {
        tous.push(sommets);
        cibles.push((*id, sommets));
    }
    let cousues = normales_cousues(tous);
    let mut total = 0;
    for (id, bord) in cibles {
        // `get_mut` marque le maillage modifie (nouvel envoi au GPU) : seulement s'il change.
        let change = meshes.get(id).is_some_and(|m| match m.attribute(Mesh::ATTRIBUTE_NORMAL) {
            Some(VertexAttributeValues::Float32x3(n)) => {
                bord.iter().any(|s| cousues.get(&s.cle).is_some_and(|v| n.get(s.indice as usize) != Some(&v.to_array())))
            }
            _ => false,
        });
        if !change {
            continue;
        }
        if let Some(mut mesh) = meshes.get_mut(id) {
            if let Some(VertexAttributeValues::Float32x3(n)) = mesh.attribute_mut(Mesh::ATTRIBUTE_NORMAL) {
                total += appliquer(n, bord, &cousues);
            }
        }
    }
    debug!("[terrain] TSK-1416 : {} tuile(s) relevee(s), {total} sommets de bord cousus", nouveaux.len());
    for (entite, _, maillage, sommets) in nouveaux {
        if let Ok(mut e) = commands.get_entity(entite) {
            e.insert(BordDeTuile { maillage, sommets });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_formats::adt::{MapChunk, CHUNK_YD, VERTICES_PER_CHUNK};

    /// Relief continu (en coordonnees monde WoW).
    fn relief(wx: f32, wy: f32) -> f32 {
        20.0 * (wx * 0.013).sin() + 15.0 * (wy * 0.021).cos()
    }

    /// Tuile synthetique (16 x 16 chunks) en convention `triangulate(tx, ty)` : hauteurs tirees du
    /// relief continu, normales MCNR volontairement faussees par tuile (inclinaison propre a la
    /// tuile, comme l'outil de Blizzard qui calcule chaque tuile sans ses voisines).
    fn tuile(tx: i32, ty: i32, biais: [f32; 2]) -> quest3d_formats::adt::AdtTile {
        let mut chunks = Vec::new();
        for iy in 0..16u32 {
            for ix in 0..16u32 {
                let mut c = MapChunk { index_x: ix, index_y: iy, ..Default::default() };
                let nw_x = (32.0 - tx as f32) * ADT_TILE_YD - iy as f32 * CHUNK_YD;
                let nw_y = (32.0 - ty as f32) * ADT_TILE_YD - ix as f32 * CHUNK_YD;
                for idx in 0..VERTICES_PER_CHUNK {
                    let (row, col) = (idx / 17, idx % 17);
                    let (dn, dw) = if col <= 8 {
                        (row as f32, col as f32)
                    } else {
                        (row as f32 + 0.5, (col - 9) as f32 + 0.5)
                    };
                    c.heights[idx] = relief(nw_x - dn * QUAD_YD, nw_y - dw * QUAD_YD);
                    let n = Vec3::new(biais[0], biais[1], 1.0).normalize();
                    c.normals[idx] = n.to_array();
                }
                chunks.push(c);
            }
        }
        quest3d_formats::adt::AdtTile {
            version: 18,
            header: None,
            mcin: Vec::new(),
            textures: Vec::new(),
            doodad_names: Vec::new(),
            wmo_names: Vec::new(),
            doodad_placements: Vec::new(),
            wmo_placements: Vec::new(),
            chunks,
        }
    }

    fn bord_par_cle(m: &quest3d_formats::adt::AdtTerrainMesh, t: (i32, i32)) -> HashMap<Cle, (f32, [f32; 3])> {
        sommets_de_bord(&m.positions, &m.normals, t)
            .into_iter()
            .map(|s| (s.cle, (m.positions[s.indice as usize][1], m.normals[s.indice as usize])))
            .collect()
    }

    /// TSK-1416 : deux tuiles voisines (nord-sud puis est-ouest, et niveau fin contre niveau
    /// grossier) ont, apres couture, la meme hauteur ET la meme normale sur chaque sommet du bord
    /// partage ; avant couture, la normale differait.
    #[test]
    fn tsk1416_hauteur_et_normale_continues_sur_le_bord_partage() {
        let (ox, oy) = (-5300.0, -700.0);
        let a = (42, 33);
        for (b, grossier_b) in [((43, 33), false), ((42, 34), false), ((42, 34), true)] {
            let ta = tuile(a.0, a.1, [0.3, 0.0]);
            let tb = tuile(b.0, b.1, [-0.2, 0.25]);
            let mut ma = ta.triangulate_niveau(a.0, a.1, ox, oy, false, false);
            let mut mb = tb.triangulate_niveau(b.0, b.1, ox, oy, false, grossier_b);
            let (ba, bb) = (sommets_de_bord(&ma.positions, &ma.normals, a), sommets_de_bord(&mb.positions, &mb.normals, b));
            // 4 x 128 sommets distincts ; ceux des jonctions de chunks existent deux fois (15 par cote).
            for bord in [&ba, &bb] {
                assert_eq!(bord.len(), 4 * 128 + 4 * 15);
                assert_eq!(bord.iter().map(|s| s.cle).collect::<HashSet<_>>().len(), 4 * 128);
            }

            let (avant_a, avant_b) = (bord_par_cle(&ma, a), bord_par_cle(&mb, b));
            let partages: Vec<Cle> = avant_a.keys().filter(|k| avant_b.contains_key(*k)).copied().collect();
            assert_eq!(partages.len(), 129, "un cote complet de 129 sommets est partage");
            assert!(partages.iter().any(|k| avant_a[k].1 != avant_b[k].1), "le cas de test doit partir d'une couture");

            let cousues = normales_cousues([ba.as_slice(), bb.as_slice()]);
            assert_eq!(cousues.len(), 129);
            assert_eq!(appliquer(&mut ma.normals, &ba, &cousues), 129 + 15);
            assert_eq!(appliquer(&mut mb.normals, &bb, &cousues), 129 + 15);
            let (apres_a, apres_b) = (bord_par_cle(&ma, a), bord_par_cle(&mb, b));
            for k in &partages {
                let ((ha, na), (hb, nb)) = (apres_a[k], apres_b[k]);
                assert!((ha - hb).abs() < 1e-3, "hauteur {k:?} : {ha} contre {hb}");
                assert_eq!(na, nb, "normale {k:?} (B grossier : {grossier_b})");
                assert!((Vec3::from_array(na).length() - 1.0).abs() < 1e-4);
            }
            // Les sommets non partages gardent leur normale d'origine.
            for (k, (_, n)) in &apres_a {
                if !partages.contains(k) {
                    assert_eq!(*n, avant_a[k].1);
                }
            }
        }
    }

    /// Recoudre depuis les normales d'origine est idempotent, et un coin partage par quatre tuiles
    /// recoit la meme normale dans les quatre.
    #[test]
    fn tsk1416_coin_de_quatre_tuiles_et_idempotence() {
        let tuiles = [((42, 33), [0.3, 0.0]), ((43, 33), [-0.2, 0.1]), ((42, 34), [0.0, 0.4]), ((43, 34), [0.1, -0.3])];
        let mut maillages: Vec<_> = tuiles.iter().map(|(t, biais)| (*t, tuile(t.0, t.1, *biais).triangulate(t.0, t.1, 0.0, 0.0, false))).collect();
        let bords: Vec<_> = maillages.iter().map(|(t, m)| sommets_de_bord(&m.positions, &m.normals, *t)).collect();
        let cousues = normales_cousues(bords.iter().map(|b| b.as_slice()));
        let coin: Cle = (43 * 128, 34 * 128);
        assert!(cousues.contains_key(&coin));
        for _ in 0..2 {
            for ((_, m), b) in maillages.iter_mut().zip(&bords) {
                appliquer(&mut m.normals, b, &cousues);
            }
        }
        let au_coin: Vec<[f32; 3]> = maillages
            .iter()
            .zip(&bords)
            .map(|((_, m), b)| m.normals[b.iter().find(|s| s.cle == coin).unwrap().indice as usize])
            .collect();
        assert!(au_coin.windows(2).all(|w| w[0] == w[1]), "{au_coin:?}");
    }
}
