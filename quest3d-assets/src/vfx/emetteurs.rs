//! TSK-1009 etape 5, partie 2 -- les emetteurs de particules et de rubans des modeles d'effet, et la
//! table complete `spell_vfx_full_table.json`. Portage a l'identique de `wow_m2_particles.py`
//! (en-tete M2 WotLK, `M2ParticleEmitter` de 0x1DC octets, `M2RibbonEmitter` de 0xAC, pistes
//! animees reduites a leur sous-piste 0, blocs `FBlock`) et de
//! `wow_spell_vfx_table.py::build_full_table` (modeles de toutes les phases, manifeste schema 2).
//! Les flottants non finis sont ramenes a 0 (`_sanitize_floats`) : serde_json les refuse.

use std::collections::{BTreeMap, BTreeSet};

use quest3d_mpq::MpqSet;
use serde::Serialize;

use super::chaine::{chaine_des_visuels, Couverture, VisuelDeSort};

const TAILLE_EN_TETE: usize = 304;
const TAILLE_EMETTEUR: usize = 0x1DC;
const TAILLE_RUBAN: usize = 0xAC;

// Positions dans l'en-tete M2 WotLK (`M2Header` de WoWee, tout en u32 / f32).
const VERSION: usize = 4;
const N_TEXTURES: usize = 80;
const N_RENDER_FLAGS: usize = 112;
const N_RUBANS: usize = 288;
const N_EMETTEURS: usize = 296;

fn u16_a(d: &[u8], o: usize) -> Option<u16> {
    d.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]))
}
fn i16_a(d: &[u8], o: usize) -> Option<i16> {
    u16_a(d, o).map(|v| v as i16)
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
/// Un rapport calcule en double puis rendu en f32, comme Python ecrit le double que le client relit.
fn rapport(v: f64, diviseur: f64) -> f32 {
    propre((v / diviseur) as f32)
}

/// `(n_ts, ofs_ts, n_keys, ofs_keys)` d'un `M2TrackDisk` (20 octets, interpolation et sequence
/// globale ignorees).
fn piste(d: &[u8], o: usize) -> Option<(u32, u32, u32, u32)> {
    if o + 20 > d.len() {
        return None;
    }
    Some((u32_a(d, o + 4)?, u32_a(d, o + 8)?, u32_a(d, o + 12)?, u32_a(d, o + 16)?))
}

/// Sous-piste 0 d'une piste : `(nombre, position)` des cles.
fn cles_de_la_piste(d: &[u8], o: usize) -> Option<(usize, usize)> {
    let (n_ts, ofs_ts, n_keys, ofs_keys) = piste(d, o)?;
    if n_ts == 0 || n_keys == 0 || ofs_ts as usize + 8 > d.len() || ofs_keys as usize + 8 > d.len() {
        return None;
    }
    let nombre = u32_a(d, ofs_keys as usize)? as usize;
    let position = u32_a(d, ofs_keys as usize + 4)? as usize;
    (nombre > 0).then_some((nombre, position))
}

/// `_read_track_first_subarray` : flottants de la sous-piste 0.
fn piste_f32(d: &[u8], o: usize) -> Vec<f32> {
    let Some((n, p)) = cles_de_la_piste(d, o) else { return Vec::new() };
    if p + n * 4 > d.len() {
        return Vec::new();
    }
    (0..n).filter_map(|i| f32_a(d, p + i * 4)).map(propre).collect()
}

/// `_read_track_vec3`.
fn piste_vec3(d: &[u8], o: usize) -> Vec<[f32; 3]> {
    let Some((n, p)) = cles_de_la_piste(d, o) else { return Vec::new() };
    if p + n * 12 > d.len() {
        return Vec::new();
    }
    (0..n).map(|i| [0, 4, 8].map(|k| propre(f32_a(d, p + i * 12 + k).unwrap_or(0.0)))).collect()
}

/// `_read_track_fixed16` : int16 / 32767 borne a 0..1.
fn piste_fixe16(d: &[u8], o: usize) -> Vec<f32> {
    let Some((n, p)) = cles_de_la_piste(d, o) else { return Vec::new() };
    if p + n * 2 > d.len() {
        return Vec::new();
    }
    (0..n).filter_map(|i| i16_a(d, p + i * 2)).map(|v| (f64::from(v) / 32767.0).clamp(0.0, 1.0) as f32).collect()
}

/// `_read_track_times` : temps (u32) de la sous-piste 0.
fn temps_de_la_piste(d: &[u8], o: usize) -> Vec<u32> {
    let Some((n_ts, ofs_ts, _, _)) = piste(d, o) else { return Vec::new() };
    if n_ts == 0 || ofs_ts as usize + 8 > d.len() {
        return Vec::new();
    }
    let (Some(n), Some(p)) = (u32_a(d, ofs_ts as usize), u32_a(d, ofs_ts as usize + 4)) else { return Vec::new() };
    let (n, p) = (n as usize, p as usize);
    if n == 0 || p + n * 4 > d.len() {
        return Vec::new();
    }
    (0..n).filter_map(|i| u32_a(d, p + i * 4)).collect()
}

/// `_read_fblock_with_times` : valeurs (genre 0 couleur /255, 1 alpha u16/32767, 2 echelle x) et
/// temps (u16).
fn bloc<T>(d: &[u8], o: usize, lire: impl Fn(&[u8], usize, usize) -> Option<Vec<T>>) -> (Vec<T>, Vec<u32>) {
    let (Some(n_ts), Some(ofs_ts), Some(n_keys), Some(ofs_keys)) = (u32_a(d, o), u32_a(d, o + 4), u32_a(d, o + 8), u32_a(d, o + 12)) else {
        return (Vec::new(), Vec::new());
    };
    let (n_ts, ofs_ts, n_keys, ofs_keys) = (n_ts as usize, ofs_ts as usize, n_keys as usize, ofs_keys as usize);
    if n_ts == 0 || n_keys == 0 || n_ts > 1024 || n_keys > 1024 || ofs_ts + n_ts * 2 > d.len() {
        return (Vec::new(), Vec::new());
    }
    let temps = (0..n_ts).filter_map(|i| u16_a(d, ofs_ts + i * 2)).map(u32::from).collect();
    (lire(d, ofs_keys, n_keys).unwrap_or_default(), temps)
}

fn bloc_couleur(d: &[u8], p: usize, n: usize) -> Option<Vec<[f32; 3]>> {
    (p + n * 12 <= d.len()).then(|| (0..n).map(|i| [0, 4, 8].map(|k| rapport(f64::from(f32_a(d, p + i * 12 + k).unwrap_or(0.0)), 255.0))).collect())
}
fn bloc_alpha(d: &[u8], p: usize, n: usize) -> Option<Vec<f32>> {
    (p + n * 2 <= d.len()).then(|| (0..n).filter_map(|i| u16_a(d, p + i * 2)).map(|a| rapport(f64::from(a), 32767.0)).collect())
}
fn bloc_echelle(d: &[u8], p: usize, n: usize) -> Option<Vec<f32>> {
    (p + n * 8 <= d.len()).then(|| (0..n).filter_map(|i| f32_a(d, p + i * 8)).map(propre).collect())
}

/// Un emetteur de particules (`_emitter_to_dict`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Emetteur {
    pub particle_id: i32,
    pub bone: u16,
    pub texture_path: String,
    pub blending_type: u8,
    pub emitter_type: u8,
    pub texture_rows: u16,
    pub texture_cols: u16,
    pub position: [f32; 3],
    pub emission_speed: Vec<f32>,
    pub speed_variation: Vec<f32>,
    /// TSK-1191 : angles d'emission (M2ParticleOld 0x5C, 0x70), comme WoWee.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub vertical_range: Vec<f32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub horizontal_range: Vec<f32>,
    pub gravity: Vec<f32>,
    pub lifespan: Vec<f32>,
    pub emission_rate: Vec<f32>,
    pub emission_area_length: Vec<f32>,
    pub emission_area_width: Vec<f32>,
    pub color_keys: Vec<[f32; 3]>,
    pub color_times: Vec<u32>,
    pub alpha_keys: Vec<f32>,
    pub alpha_times: Vec<u32>,
    pub scale_keys: Vec<f32>,
    pub scale_times: Vec<u32>,
}

/// Un emetteur de rubans (`_ribbon_to_dict`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Ruban {
    pub ribbon_id: i32,
    pub bone: u32,
    pub texture_lookup_index: u16,
    pub texture_path: String,
    pub material_index: u16,
    pub position: [f32; 3],
    pub color_keys: Vec<[f32; 3]>,
    pub color_times: Vec<u32>,
    pub alpha_keys: Vec<f32>,
    pub alpha_times: Vec<u32>,
    pub height_above: Vec<f32>,
    pub height_below: Vec<f32>,
    pub edges_per_second: f32,
    pub edge_lifetime: f32,
    pub gravity: f32,
    pub texture_rows: u16,
    pub texture_cols: u16,
    pub blending_type: u16,
}

/// Les emetteurs d'un modele (`parse_m2_vfx`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ModeleVfx {
    pub version: u32,
    pub particle_emitters: Vec<Emetteur>,
    pub ribbon_emitters: Vec<Ruban>,
}

fn position(d: &[u8], o: usize) -> [f32; 3] {
    [0, 4, 8].map(|k| propre(f32_a(d, o + k).unwrap_or(0.0)))
}

/// TSK-1270 : un modele du client 4.4 (`MD21` : un MD20 version 272 a 274 suivi des chunks `SFID`, `TXID`...)
/// ramene a la forme que lisent les emetteurs et la geometrie : le MD20 seul, version 264 (l'en-tete n'a pas
/// change depuis WotLK), et le nom `fdid:<n>` pose sur chaque texture de fichier donnee par `TXID`. Rend aussi
/// les FileDataID des vues (`.skin`). `None` : pas un `MD21`.
pub fn md21_en_md20(d: &[u8]) -> Option<(Vec<u8>, Vec<u32>)> {
    if d.len() < 8 || &d[..4] != b"MD21" {
        return None;
    }
    let taille = u32_a(d, 4)? as usize;
    let mut md20 = d.get(8..8 + taille)?.to_vec();
    if md20.len() < TAILLE_EN_TETE || &md20[..4] != b"MD20" {
        return None;
    }
    let (vues, txid) = quest3d_formats::m2::lire_les_chunks_md21(&d[8 + taille..], 0);
    md20[VERSION..VERSION + 4].copy_from_slice(&264u32.to_le_bytes());
    let (n, o) = (u32_a(&md20, N_TEXTURES)? as usize, u32_a(&md20, N_TEXTURES + 4)? as usize);
    for (i, &f) in txid.iter().enumerate().take(n) {
        let b = o + i * 16;
        if f == 0 || b + 16 > md20.len() || u32_a(&md20, b)? != 0 {
            continue;
        }
        let nom = format!("fdid:{f}\0");
        let p = md20.len() as u32;
        md20.extend(nom.as_bytes());
        md20[b + 8..b + 12].copy_from_slice(&(nom.len() as u32).to_le_bytes());
        md20[b + 12..b + 16].copy_from_slice(&p.to_le_bytes());
    }
    Some((md20, vues))
}

/// Les noms de fichier des textures du modele (`parse_textures`).
fn textures(d: &[u8]) -> Vec<String> {
    let (Some(n), Some(o)) = (u32_a(d, N_TEXTURES), u32_a(d, N_TEXTURES + 4)) else { return Vec::new() };
    let (n, o) = (n as usize, o as usize);
    if n == 0 || o == 0 || n > 4096 || o + n * 16 > d.len() {
        return Vec::new();
    }
    (0..n)
        .map(|i| {
            let b = o + i * 16;
            let (l, p) = (u32_a(d, b + 8).unwrap_or(0) as usize, u32_a(d, b + 12).unwrap_or(0) as usize);
            if l > 0 && p > 0 && p + l <= d.len() {
                let brut = &d[p..p + l];
                let fin = brut.iter().position(|&c| c == 0).unwrap_or(brut.len());
                brut[..fin].iter().map(|&c| c as char).collect()
            } else {
                String::new()
            }
        })
        .collect()
}

/// `(drapeaux, melange)` des materiaux (`parse_render_flags`).
fn materiaux(d: &[u8]) -> Vec<(u16, u16)> {
    let (Some(n), Some(o)) = (u32_a(d, N_RENDER_FLAGS), u32_a(d, N_RENDER_FLAGS + 4)) else { return Vec::new() };
    let (n, o) = (n as usize, o as usize);
    if n == 0 || o == 0 || o + n * 4 > d.len() {
        return Vec::new();
    }
    (0..n).map(|i| (u16_a(d, o + i * 4).unwrap_or(0), u16_a(d, o + i * 4 + 2).unwrap_or(0))).collect()
}

/// Lit les emetteurs d'un `.m2` WotLK (`None` : pas un M2, ou version < 264).
pub fn lire_les_emetteurs(d: &[u8]) -> Option<ModeleVfx> {
    if let Some((md20, _)) = md21_en_md20(d) {
        return lire_les_emetteurs(&md20);
    }
    if d.len() < TAILLE_EN_TETE || &d[..4] != b"MD20" {
        return None;
    }
    let version = u32_a(d, VERSION)?;
    if version < 264 {
        return None;
    }
    let tex = textures(d);
    let mats = materiaux(d);
    let chemin = |i: usize| tex.get(i).cloned().unwrap_or_default();

    let mut particle_emitters = Vec::new();
    let (n, o) = (u32_a(d, N_EMETTEURS)? as usize, u32_a(d, N_EMETTEURS + 4)? as usize);
    if n > 0 && o > 0 && n <= 256 && o + n * TAILLE_EMETTEUR <= d.len() {
        for i in 0..n {
            let b = o + i * TAILLE_EMETTEUR;
            let texture = u16_a(d, b + 0x16)?;
            let (color_keys, color_times) = bloc(d, b + 0x104, bloc_couleur);
            let (alpha_keys, alpha_times) = bloc(d, b + 0x114, bloc_alpha);
            let (scale_keys, scale_times) = bloc(d, b + 0x124, bloc_echelle);
            particle_emitters.push(Emetteur {
                particle_id: u32_a(d, b)? as i32,
                bone: u16_a(d, b + 0x14)?,
                texture_path: chemin(texture as usize),
                blending_type: d[b + 0x28],
                emitter_type: d[b + 0x29],
                texture_rows: u16_a(d, b + 0x30)?.max(1),
                texture_cols: u16_a(d, b + 0x32)?.max(1),
                position: position(d, b + 0x08),
                emission_speed: piste_f32(d, b + 0x34),
                speed_variation: piste_f32(d, b + 0x48),
                vertical_range: piste_f32(d, b + 0x5C),
                horizontal_range: piste_f32(d, b + 0x70),
                gravity: piste_f32(d, b + 0x84),
                lifespan: piste_f32(d, b + 0x98),
                emission_rate: piste_f32(d, b + 0xB0),
                emission_area_length: piste_f32(d, b + 0xC8),
                emission_area_width: piste_f32(d, b + 0xDC),
                color_keys,
                color_times,
                alpha_keys,
                alpha_times,
                scale_keys,
                scale_times,
            });
        }
    }

    let mut ribbon_emitters = Vec::new();
    let (n, o) = (u32_a(d, N_RUBANS)? as usize, u32_a(d, N_RUBANS + 4)? as usize);
    if n > 0 && o > 0 && n <= 64 && o + n * TAILLE_RUBAN <= d.len() {
        for i in 0..n {
            let b = o + i * TAILLE_RUBAN;
            let bone = u32_a(d, b + 4)?;
            if bone == u32::MAX {
                continue; // emetteur invalide, comme WoWee
            }
            let index_a = |no: usize| -> u16 {
                let (n, p) = (u32_a(d, b + no).unwrap_or(0), u32_a(d, b + no + 4).unwrap_or(0) as usize);
                if n > 0 && p + 2 <= d.len() {
                    u16_a(d, p).unwrap_or(0)
                } else {
                    0
                }
            };
            let tex_index = index_a(0x14);
            let mat_index = index_a(0x1C);
            let mut eps = f32_a(d, b + 0x74).unwrap_or(15.0);
            let mut vie = f32_a(d, b + 0x78).unwrap_or(0.5);
            if !(1.0..=200.0).contains(&eps) {
                eps = 15.0;
            }
            if !(0.05..=10.0).contains(&vie) {
                vie = 0.5;
            }
            ribbon_emitters.push(Ruban {
                ribbon_id: u32_a(d, b)? as i32,
                bone,
                texture_lookup_index: tex_index,
                texture_path: chemin(tex_index as usize),
                material_index: mat_index,
                position: position(d, b + 0x08),
                color_keys: piste_vec3(d, b + 0x24),
                color_times: temps_de_la_piste(d, b + 0x24),
                alpha_keys: piste_fixe16(d, b + 0x38),
                alpha_times: temps_de_la_piste(d, b + 0x38),
                height_above: piste_f32(d, b + 0x4C),
                height_below: piste_f32(d, b + 0x60),
                edges_per_second: eps,
                edge_lifetime: vie,
                gravity: propre(f32_a(d, b + 0x7C).unwrap_or(0.0)),
                texture_rows: u16_a(d, b + 0x80).unwrap_or(1).max(1),
                texture_cols: u16_a(d, b + 0x82).unwrap_or(1).max(1),
                blending_type: mats.get(mat_index as usize).map_or(2, |m| m.1),
            });
        }
    }
    Some(ModeleVfx { version, particle_emitters, ribbon_emitters })
}

/// Le manifeste de la table (schema 2).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ManifesteDeTable {
    pub schema_version: u32,
    pub source: String,
    pub data_dir: String,
    pub spell_count: usize,
    pub model_count: usize,
    pub coverage: Couverture,
}

/// `spell_vfx_full_table.json`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TableComplete {
    pub manifest: ManifesteDeTable,
    pub spells: BTreeMap<u32, VisuelDeSort>,
    pub models: BTreeMap<String, ModeleVfx>,
}

impl TableComplete {
    /// Tous les modeles cites par les sorts (phases et missiles), tries.
    pub fn modeles_cites(spells: &BTreeMap<u32, VisuelDeSort>) -> BTreeSet<String> {
        let mut m = BTreeSet::new();
        for v in spells.values() {
            for liste in [&v.precast, &v.cast, &v.impact, &v.state, &v.channel, &v.area] {
                m.extend(liste.iter().cloned());
            }
            if !v.missile.is_empty() {
                m.insert(v.missile.clone());
            }
        }
        m
    }
}

/// `build_full_table` : la chaine, puis les emetteurs de chaque modele cite qui en a.
pub fn table_complete(set: &MpqSet, source: &str, data_dir: &str, progres: &mut dyn FnMut(String)) -> Result<TableComplete, String> {
    let (spells, coverage) = chaine_des_visuels(set)?;
    let cites = TableComplete::modeles_cites(&spells);
    let mut models = BTreeMap::new();
    for (i, chemin) in cites.iter().enumerate() {
        if i % 250 == 0 {
            progres(format!("emetteurs {i}/{} ({} utilisables)", cites.len(), models.len()));
        }
        let Some(octets) = set.read(chemin) else { continue };
        let Some(m) = lire_les_emetteurs(&octets) else { continue };
        if !m.particle_emitters.is_empty() || !m.ribbon_emitters.is_empty() {
            models.insert(chemin.clone(), m);
        }
    }
    Ok(TableComplete {
        manifest: ManifesteDeTable { schema_version: 2, source: source.into(), data_dir: data_dir.into(), spell_count: spells.len(), model_count: models.len(), coverage },
        spells,
        models,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Constructeur d'un M2 de test : en-tete, puis donnees ajoutees a la suite.
    pub struct M2 {
        pub d: Vec<u8>,
    }
    impl M2 {
        pub fn nouveau(version: u32) -> Self {
            let mut d = vec![0u8; TAILLE_EN_TETE];
            d[..4].copy_from_slice(b"MD20");
            d[4..8].copy_from_slice(&version.to_le_bytes());
            Self { d }
        }
        pub fn poser_u32(&mut self, o: usize, v: u32) {
            self.d[o..o + 4].copy_from_slice(&v.to_le_bytes());
        }
        pub fn poser_u16(&mut self, o: usize, v: u16) {
            self.d[o..o + 2].copy_from_slice(&v.to_le_bytes());
        }
        pub fn poser_f32(&mut self, o: usize, v: f32) {
            self.poser_u32(o, v.to_bits());
        }
        /// Ajoute des octets, rend leur position.
        pub fn ajouter(&mut self, octets: &[u8]) -> usize {
            let p = self.d.len();
            self.d.extend_from_slice(octets);
            p
        }
        /// Une piste a une sous-piste : temps et cles (octets bruts).
        pub fn piste(&mut self, o: usize, temps: &[u32], cles: &[u8], n_cles: u32) {
            let pt = self.ajouter(&temps.iter().flat_map(|t| t.to_le_bytes()).collect::<Vec<_>>());
            let pk = self.ajouter(cles);
            let st = self.ajouter(&[(temps.len() as u32).to_le_bytes(), (pt as u32).to_le_bytes()].concat());
            let sk = self.ajouter(&[n_cles.to_le_bytes(), (pk as u32).to_le_bytes()].concat());
            self.poser_u32(o + 4, 1);
            self.poser_u32(o + 8, st as u32);
            self.poser_u32(o + 12, 1);
            self.poser_u32(o + 16, sk as u32);
        }
        /// Un FBlock : temps u16 et cles brutes.
        pub fn bloc(&mut self, o: usize, temps: &[u16], cles: &[u8], n_cles: u32) {
            let pt = self.ajouter(&temps.iter().flat_map(|t| t.to_le_bytes()).collect::<Vec<_>>());
            let pk = self.ajouter(cles);
            self.poser_u32(o, temps.len() as u32);
            self.poser_u32(o + 4, pt as u32);
            self.poser_u32(o + 8, n_cles);
            self.poser_u32(o + 12, pk as u32);
        }
    }

    fn f32s(v: &[f32]) -> Vec<u8> {
        v.iter().flat_map(|f| f.to_le_bytes()).collect()
    }

    /// Un modele d'effet : une texture, un materiau (melange 4), un emetteur, un ruban et un ruban invalide.
    pub fn modele_d_effet() -> Vec<u8> {
        let mut m = M2::nouveau(264);
        let nom = m.ajouter(b"SPELLS\\Fire_Particle.blp\0");
        let tex = m.ajouter(&[0u32.to_le_bytes(), 0u32.to_le_bytes(), 25u32.to_le_bytes(), (nom as u32).to_le_bytes()].concat());
        m.poser_u32(N_TEXTURES, 1);
        m.poser_u32(N_TEXTURES + 4, tex as u32);
        let mat = m.ajouter(&[0u16.to_le_bytes(), 4u16.to_le_bytes()].concat());
        m.poser_u32(N_RENDER_FLAGS, 1);
        m.poser_u32(N_RENDER_FLAGS + 4, mat as u32);
        // Emetteur.
        let e = m.ajouter(&vec![0u8; TAILLE_EMETTEUR]);
        m.poser_u32(N_EMETTEURS, 1);
        m.poser_u32(N_EMETTEURS + 4, e as u32);
        m.poser_u32(e, 7);
        m.poser_f32(e + 8, 1.5);
        m.poser_u16(e + 0x14, 3);
        m.d[e + 0x28] = 4;
        m.d[e + 0x29] = 2;
        m.poser_u16(e + 0x30, 0);
        m.poser_u16(e + 0x32, 4);
        m.piste(e + 0x34, &[0], &f32s(&[2.5]), 1);
        m.piste(e + 0x98, &[0, 500], &f32s(&[1.0, 2.0]), 2);
        m.bloc(e + 0x104, &[0, 16384, 32767], &f32s(&[255.0, 0.0, 0.0, 255.0, 255.0, 0.0, 0.0, 0.0, 255.0]), 3);
        m.bloc(e + 0x114, &[0, 32767], &[0xFF, 0x7F, 0, 0], 2);
        m.bloc(e + 0x124, &[0], &f32s(&[0.5, 9.0]), 1);
        // Rubans : un valide, un a os invalide.
        let r = m.ajouter(&vec![0u8; TAILLE_RUBAN * 2]);
        m.poser_u32(N_RUBANS, 2);
        m.poser_u32(N_RUBANS + 4, r as u32);
        m.poser_u32(r, 11);
        m.poser_u32(r + 4, 2);
        let idx = m.ajouter(&0u16.to_le_bytes());
        m.poser_u32(r + 0x14, 1);
        m.poser_u32(r + 0x18, idx as u32);
        m.poser_u32(r + 0x1C, 1);
        m.poser_u32(r + 0x20, idx as u32);
        m.piste(r + 0x24, &[0], &f32s(&[1.0, 0.5, 0.25]), 1);
        m.piste(r + 0x38, &[0], &(-5i16).to_le_bytes(), 1);
        m.poser_f32(r + 0x74, 500.0); // hors bornes -> 15
        m.poser_f32(r + 0x78, 1.0);
        m.poser_f32(r + 0x7C, f32::NAN); // non fini -> 0
        m.poser_u32(r + TAILLE_RUBAN + 4, u32::MAX);
        m.d
    }

    #[test]
    fn les_emetteurs_se_lisent_comme_le_script_python() {
        let m = lire_les_emetteurs(&modele_d_effet()).unwrap();
        assert_eq!(m.version, 264);
        let e = &m.particle_emitters[0];
        assert_eq!((e.particle_id, e.bone, e.blending_type, e.emitter_type, e.texture_rows, e.texture_cols), (7, 3, 4, 2, 1, 4));
        assert_eq!(e.texture_path, "SPELLS\\Fire_Particle.blp");
        assert_eq!(e.position, [1.5, 0.0, 0.0]);
        assert_eq!((e.emission_speed.clone(), e.lifespan.clone(), e.gravity.clone()), (vec![2.5], vec![1.0, 2.0], vec![]));
        assert_eq!(e.color_keys, vec![[1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
        assert_eq!(e.color_times, vec![0, 16384, 32767]);
        assert_eq!(e.alpha_keys, vec![1.0, 0.0]);
        assert_eq!((e.scale_keys.clone(), e.scale_times.clone()), (vec![0.5], vec![0]));
        assert_eq!(m.ribbon_emitters.len(), 1, "os 0xFFFFFFFF ecarte");
        let r = &m.ribbon_emitters[0];
        assert_eq!((r.ribbon_id, r.bone, r.blending_type, r.texture_path.as_str()), (11, 2, 4, "SPELLS\\Fire_Particle.blp"));
        assert_eq!(r.color_keys, vec![[1.0, 0.5, 0.25]]);
        assert_eq!(r.alpha_keys, vec![0.0], "fixe16 negatif borne a 0");
        assert_eq!((r.edges_per_second, r.edge_lifetime, r.gravity), (15.0, 1.0, 0.0));
        assert!(serde_json::to_string(&m).is_ok(), "aucun flottant non fini");
        assert!(lire_les_emetteurs(&M2::nouveau(256).d).is_none(), "vanilla ecarte");
    }

    #[test]
    fn la_table_complete_reunit_les_sorts_et_leurs_modeles() {
        let mut fichiers = super::super::chaine::tests::archives();
        fichiers.push(("Spells\\Fire_Impact.m2".into(), modele_d_effet()));
        fichiers.push(("Spells\\FireBall_Missile.m2".into(), M2::nouveau(264).d)); // sans emetteur : ecarte
        let (set, d) = super::super::chaine::tests::ensemble("table", &fichiers);
        let t = table_complete(&set, "wotlk", "Data", &mut |_| {}).unwrap();
        assert_eq!(t.manifest.schema_version, 2);
        assert_eq!((t.manifest.spell_count, t.manifest.model_count), (2, 1));
        assert!(t.models.contains_key("Spells\\Fire_Impact.m2"));
        let json = serde_json::to_value(&t).unwrap();
        assert_eq!(json["spells"]["133"]["visual_id"], 7);
        assert_eq!(json["manifest"]["coverage"]["spells_with_visual_id"], 3);
        let _ = quest3d_plateforme::fs::remove_dir_all(d);
    }
}
