//! TSK-927 -- `Light.dbc`, `LightParams.dbc`, `LightIntBand.dbc`, `LightFloatBand.dbc`
//! (WotLK 3.3.5a) : l'ambiance d'une zone (ciel, brouillard, lumiere diffuse et ambiante)
//! selon la position et l'heure, telle que le client d'origine la compose.
//!
//! Formats (wowdev.wiki) :
//! - `Light.dbc` : id, carte, position x/y/z, debut et fin de fondu, 8 `LightParams` (un par
//!   type : normal, sous l'eau, ...). Les positions et rayons sont en 1/36 de yard, avec
//!   l'origine en (17066.666, 17066.666) : `monde = 17066.666 - dbc / 36`.
//! - `LightParams.dbc` : id, highlight sky, skybox, cloud type, glow, 4 alphas d'eau, drapeaux.
//! - `LightIntBand.dbc` : id = params * 18 - 17 + bande ; `num`, 16 instants (demi-minutes
//!   de la journee, 0..=2880) et 16 couleurs BGR empaquetees.
//! - `LightFloatBand.dbc` : id = params * 6 - 5 + bande ; memes instants, 16 flottants.

use std::collections::HashMap;

use crate::dbc::DbcTable;

/// Origine des positions de `Light.dbc` (yards).
pub const ORIGINE_LUMIERE: f32 = 17066.666;

/// Bandes entieres (couleurs) d'un jeu de parametres.
pub mod bande_int {
    pub const DIFFUSE: usize = 0;
    pub const AMBIANTE: usize = 1;
    pub const CIEL_HAUT: usize = 2;
    pub const CIEL_MILIEU: usize = 3;
    pub const CIEL_BANDE_1: usize = 4;
    pub const CIEL_BANDE_2: usize = 5;
    pub const CIEL_SMOG: usize = 6;
    pub const BROUILLARD: usize = 7;
    pub const SOLEIL: usize = 8;
    pub const NUAGE_SOLEIL: usize = 9;
    pub const NUAGE_EMISSIF: usize = 10;
    pub const NUAGE_COUCHE_1: usize = 11;
    pub const NUAGE_COUCHE_2: usize = 12;
    pub const OCEAN_PROCHE: usize = 13;
    pub const OCEAN_LOINTAIN: usize = 14;
    pub const RIVIERE_PROCHE: usize = 15;
    pub const RIVIERE_LOINTAINE: usize = 16;
    pub const OPACITE_DES_OMBRES: usize = 17;
    pub const NOMBRE: usize = 18;
}

/// Bandes flottantes d'un jeu de parametres.
pub mod bande_float {
    pub const DISTANCE_DE_BROUILLARD: usize = 0;
    pub const MULTIPLICATEUR_DE_BROUILLARD: usize = 1;
    pub const LUEUR_CELESTE: usize = 2;
    pub const DENSITE_DES_NUAGES: usize = 3;
    pub const NOMBRE: usize = 6;
}

/// Une bande : jusqu'a 16 couples (instant en demi-minutes, valeur), tries par instant.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Bande<T: Copy> {
    pub points: Vec<(u32, T)>,
}

/// Demi-minutes d'une journee.
pub const DEMI_MINUTES_PAR_JOUR: u32 = 2880;

impl Bande<[f32; 3]> {
    /// Couleur interpolee a `instant` (demi-minutes, cyclique) ; noir sans point.
    pub fn a(&self, instant: u32) -> [f32; 3] {
        interpoler(&self.points, instant, |a, b, t| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t], [0.0; 3])
    }
}

impl Bande<f32> {
    /// Valeur interpolee a `instant` (demi-minutes, cyclique) ; zero sans point.
    pub fn a(&self, instant: u32) -> f32 {
        interpoler(&self.points, instant, |a, b, t| a + (b - a) * t, 0.0)
    }
}

/// Interpolation lineaire cyclique entre les points d'une bande (le client boucle sur la journee).
fn interpoler<T: Copy>(points: &[(u32, T)], instant: u32, lerp: impl Fn(T, T, f32) -> T, defaut: T) -> T {
    match points.len() {
        0 => defaut,
        1 => points[0].1,
        n => {
            let instant = instant % DEMI_MINUTES_PAR_JOUR;
            let suivant = points.iter().position(|(t, _)| *t > instant).unwrap_or(0);
            let precedent = if suivant == 0 { n - 1 } else { suivant - 1 };
            let (t0, v0) = points[precedent];
            let (t1, v1) = points[suivant];
            let duree = if t1 > t0 { t1 - t0 } else { DEMI_MINUTES_PAR_JOUR + t1 - t0 };
            if duree == 0 {
                return v0;
            }
            let ecoule = if instant >= t0 { instant - t0 } else { DEMI_MINUTES_PAR_JOUR + instant - t0 };
            lerp(v0, v1, (ecoule as f32 / duree as f32).clamp(0.0, 1.0))
        }
    }
}

/// Un jeu de parametres (`LightParams`) avec ses bandes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParametresDeLumiere {
    pub id: u32,
    pub highlight_sky: bool,
    pub skybox_id: u32,
    pub lueur: f32,
    pub bandes_int: Vec<Bande<[f32; 3]>>,
    pub bandes_float: Vec<Bande<f32>>,
}

impl ParametresDeLumiere {
    pub fn couleur(&self, bande: usize, instant: u32) -> [f32; 3] {
        self.bandes_int.get(bande).map(|b| b.a(instant)).unwrap_or([0.0; 3])
    }

    pub fn valeur(&self, bande: usize, instant: u32) -> f32 {
        self.bandes_float.get(bande).map(|b| b.a(instant)).unwrap_or(0.0)
    }
}

/// Une entree de `Light.dbc` : une sphere d'influence sur une carte.
#[derive(Debug, Clone, PartialEq)]
pub struct Lumiere {
    pub id: u32,
    pub carte: u32,
    /// Position monde (yards, axes WoW) ; `(0, 0, 0)` pour la lumiere globale d'une carte.
    pub position: [f32; 3],
    pub debut_de_fondu: f32,
    pub fin_de_fondu: f32,
    /// Les 8 jeux de parametres (0 = normal, 1 = sous l'eau, 2 = mort, ...).
    pub parametres: [u32; 8],
}

impl Lumiere {
    /// Lumiere globale d'une carte : a l'origine, sans rayon fini (le client traite une
    /// position nulle comme « partout »).
    pub fn est_globale(&self) -> bool {
        self.position == [0.0; 3] || self.fin_de_fondu <= 0.0
    }

    /// Poids de cette lumiere a `distance` : 1 sous le debut du fondu, 0 au-dela de la fin.
    pub fn poids(&self, distance: f32) -> f32 {
        if self.est_globale() {
            return 1.0;
        }
        if distance <= self.debut_de_fondu {
            1.0
        } else if distance >= self.fin_de_fondu {
            0.0
        } else {
            1.0 - (distance - self.debut_de_fondu) / (self.fin_de_fondu - self.debut_de_fondu)
        }
    }
}

/// Ambiance composee a une position et un instant.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Ambiance {
    pub diffuse: [f32; 3],
    pub ambiante: [f32; 3],
    pub ciel_haut: [f32; 3],
    pub ciel_milieu: [f32; 3],
    pub ciel_bande_1: [f32; 3],
    pub ciel_bande_2: [f32; 3],
    pub horizon: [f32; 3],
    pub brouillard: [f32; 3],
    pub soleil: [f32; 3],
    pub nuages: [f32; 3],
    pub ocean_proche: [f32; 3],
    pub riviere_proche: [f32; 3],
    pub opacite_des_ombres: f32,
    /// Fin du brouillard (yards).
    pub distance_de_brouillard: f32,
    /// Debut du brouillard, en fraction de la fin.
    pub multiplicateur_de_brouillard: f32,
    pub lueur_celeste: f32,
    pub densite_des_nuages: f32,
    /// Nombre de lumieres (globale comprise) qui ont pese dans le melange.
    pub lumieres_melangees: usize,
}

impl Ambiance {
    fn depuis(p: &ParametresDeLumiere, instant: u32) -> Self {
        Self {
            diffuse: p.couleur(bande_int::DIFFUSE, instant),
            ambiante: p.couleur(bande_int::AMBIANTE, instant),
            ciel_haut: p.couleur(bande_int::CIEL_HAUT, instant),
            ciel_milieu: p.couleur(bande_int::CIEL_MILIEU, instant),
            ciel_bande_1: p.couleur(bande_int::CIEL_BANDE_1, instant),
            ciel_bande_2: p.couleur(bande_int::CIEL_BANDE_2, instant),
            horizon: p.couleur(bande_int::CIEL_SMOG, instant),
            brouillard: p.couleur(bande_int::BROUILLARD, instant),
            soleil: p.couleur(bande_int::SOLEIL, instant),
            nuages: p.couleur(bande_int::NUAGE_COUCHE_1, instant),
            ocean_proche: p.couleur(bande_int::OCEAN_PROCHE, instant),
            riviere_proche: p.couleur(bande_int::RIVIERE_PROCHE, instant),
            opacite_des_ombres: p.couleur(bande_int::OPACITE_DES_OMBRES, instant)[0],
            distance_de_brouillard: p.valeur(bande_float::DISTANCE_DE_BROUILLARD, instant) / 36.0,
            multiplicateur_de_brouillard: p.valeur(bande_float::MULTIPLICATEUR_DE_BROUILLARD, instant),
            lueur_celeste: p.valeur(bande_float::LUEUR_CELESTE, instant),
            densite_des_nuages: p.valeur(bande_float::DENSITE_DES_NUAGES, instant),
            lumieres_melangees: 1,
        }
    }

    fn melanger(&mut self, autre: &Ambiance, t: f32) {
        fn m3(a: &mut [f32; 3], b: [f32; 3], t: f32) {
            for i in 0..3 {
                a[i] += (b[i] - a[i]) * t;
            }
        }
        fn m1(a: &mut f32, b: f32, t: f32) {
            *a += (b - *a) * t;
        }
        m3(&mut self.diffuse, autre.diffuse, t);
        m3(&mut self.ambiante, autre.ambiante, t);
        m3(&mut self.ciel_haut, autre.ciel_haut, t);
        m3(&mut self.ciel_milieu, autre.ciel_milieu, t);
        m3(&mut self.ciel_bande_1, autre.ciel_bande_1, t);
        m3(&mut self.ciel_bande_2, autre.ciel_bande_2, t);
        m3(&mut self.horizon, autre.horizon, t);
        m3(&mut self.brouillard, autre.brouillard, t);
        m3(&mut self.soleil, autre.soleil, t);
        m3(&mut self.nuages, autre.nuages, t);
        m3(&mut self.ocean_proche, autre.ocean_proche, t);
        m3(&mut self.riviere_proche, autre.riviere_proche, t);
        m1(&mut self.opacite_des_ombres, autre.opacite_des_ombres, t);
        m1(&mut self.distance_de_brouillard, autre.distance_de_brouillard, t);
        m1(&mut self.multiplicateur_de_brouillard, autre.multiplicateur_de_brouillard, t);
        m1(&mut self.lueur_celeste, autre.lueur_celeste, t);
        m1(&mut self.densite_des_nuages, autre.densite_des_nuages, t);
        self.lumieres_melangees += 1;
    }
}

/// Les quatre tables indexees.
#[derive(Debug, Clone, Default)]
pub struct TableDesLumieres {
    pub lumieres: Vec<Lumiere>,
    pub parametres: HashMap<u32, ParametresDeLumiere>,
}

/// TSK-1008 : le rouge est dans l'octet haut (`0x00RRGGBB`), comme chez WoWee
/// (`lighting_manager.cpp`) ; le lire a l'envers teintait tout de bleu.
fn couleur_bgr(v: u32) -> [f32; 3] {
    [((v >> 16) & 0xFF) as f32 / 255.0, ((v >> 8) & 0xFF) as f32 / 255.0, (v & 0xFF) as f32 / 255.0]
}

fn lire_bande<T: Copy>(table: &DbcTable, id: u32, convertir: impl Fn(&crate::dbc::DbcRow<'_>, usize) -> T) -> Bande<T> {
    let mut points = Vec::new();
    if let Some(row) = table.get_row(id) {
        let n = (row.get_u32(1) as usize).min(16);
        for i in 0..n {
            let instant = row.get_u32(2 + i);
            points.push((instant.min(DEMI_MINUTES_PAR_JOUR), convertir(&row, 18 + i)));
        }
        points.sort_by_key(|(t, _)| *t);
    }
    Bande { points }
}

impl TableDesLumieres {
    /// Construit l'index depuis les octets des quatre DBC (`LightParams` peut manquer : les
    /// bandes suffisent).
    pub fn parse(light: &[u8], params: Option<&[u8]>, int_band: &[u8], float_band: &[u8]) -> std::io::Result<Self> {
        let light = DbcTable::parse(light)?;
        let int_band = DbcTable::parse(int_band)?;
        let float_band = DbcTable::parse(float_band)?;
        let params = params.map(DbcTable::parse).transpose()?;

        let mut lumieres = Vec::with_capacity(light.record_count);
        for i in 0..light.record_count {
            let Some(row) = light.get_row_by_index(i) else { continue };
            let mut parametres = [0u32; 8];
            for (k, p) in parametres.iter_mut().enumerate() {
                *p = row.get_u32(7 + k);
            }
            let x = row.get_f32(2);
            let y = row.get_f32(3);
            let z = row.get_f32(4);
            let position = if x == 0.0 && y == 0.0 && z == 0.0 {
                [0.0; 3]
            } else {
                [ORIGINE_LUMIERE - x / 36.0, ORIGINE_LUMIERE - y / 36.0, z / 36.0]
            };
            lumieres.push(Lumiere {
                id: row.get_u32(0),
                carte: row.get_u32(1),
                position,
                debut_de_fondu: row.get_f32(5) / 36.0,
                fin_de_fondu: row.get_f32(6) / 36.0,
                parametres,
            });
        }

        let mut ids: Vec<u32> = lumieres.iter().flat_map(|l| l.parametres.iter().copied()).filter(|p| *p != 0).collect();
        ids.sort_unstable();
        ids.dedup();
        let mut jeux = HashMap::with_capacity(ids.len());
        for id in ids {
            let mut jeu = ParametresDeLumiere { id, ..Default::default() };
            if let Some(row) = params.as_ref().and_then(|t| t.get_row(id)) {
                jeu.highlight_sky = row.get_u32(1) != 0;
                jeu.skybox_id = row.get_u32(2);
                jeu.lueur = row.get_f32(4);
            }
            jeu.bandes_int = (0..bande_int::NOMBRE as u32)
                .map(|b| lire_bande(&int_band, id * 18 - 17 + b, |r, i| couleur_bgr(r.get_u32(i))))
                .collect();
            jeu.bandes_float = (0..bande_float::NOMBRE as u32)
                .map(|b| lire_bande(&float_band, id * 6 - 5 + b, |r, i| r.get_f32(i)))
                .collect();
            jeux.insert(id, jeu);
        }
        Ok(Self { lumieres, parametres: jeux })
    }

    /// Ambiance a la position monde `(x, y, z)` (yards, axes WoW) de la carte `carte`, a
    /// `instant` (demi-minutes). La lumiere globale de la carte sert de base, puis chaque
    /// lumiere locale est melangee selon son poids, de la plus lointaine a la plus proche
    /// (comme le client). `None` si la carte n'a aucune lumiere exploitable.
    /// TSK-942 : l'ambiance d'une lumiere designee par son id (`SMSG_OVERRIDE_LIGHT`), sans
    /// melange de voisinage.
    pub fn ambiance_de_la_lumiere(&self, id: u32, instant: u32, jeu: usize) -> Option<Ambiance> {
        let jeu = jeu.min(7);
        let l = self.lumieres.iter().find(|l| l.id == id)?;
        let p = self.parametres.get(&l.parametres[jeu]).or_else(|| self.parametres.get(&l.parametres[0]))?;
        Some(Ambiance::depuis(p, instant))
    }

    pub fn ambiance(&self, carte: u32, position: [f32; 3], instant: u32, jeu: usize) -> Option<Ambiance> {
        let jeu = jeu.min(7);
        let parametres = |l: &Lumiere| self.parametres.get(&l.parametres[jeu]).or_else(|| self.parametres.get(&l.parametres[0]));
        let mut base: Option<Ambiance> = None;
        for l in self.lumieres.iter().filter(|l| l.carte == carte && l.est_globale()) {
            if let Some(p) = parametres(l) {
                base = Some(Ambiance::depuis(p, instant));
                break;
            }
        }
        let mut locales: Vec<(f32, &Lumiere)> = self
            .lumieres
            .iter()
            .filter(|l| l.carte == carte && !l.est_globale())
            .map(|l| {
                let d = ((position[0] - l.position[0]).powi(2) + (position[1] - l.position[1]).powi(2) + (position[2] - l.position[2]).powi(2)).sqrt();
                (d, l)
            })
            .filter(|(d, l)| *d < l.fin_de_fondu)
            .collect();
        locales.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut resultat = base;
        for (d, l) in locales {
            let Some(p) = parametres(l) else { continue };
            let locale = Ambiance::depuis(p, instant);
            match resultat.as_mut() {
                Some(r) => r.melanger(&locale, l.poids(d)),
                None => resultat = Some(locale),
            }
        }
        resultat
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fabrique un DBC WDBC a champs de 4 octets, sans bloc de chaines.
    fn dbc(rows: &[Vec<u32>]) -> Vec<u8> {
        let fields = rows.first().map(|r| r.len()).unwrap_or(1);
        let mut out = Vec::new();
        out.extend_from_slice(b"WDBC");
        out.extend_from_slice(&(rows.len() as u32).to_le_bytes());
        out.extend_from_slice(&(fields as u32).to_le_bytes());
        out.extend_from_slice(&((fields * 4) as u32).to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        for r in rows {
            for v in r {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        out.push(0);
        out
    }

    fn bande_int(id: u32, points: &[(u32, u32)]) -> Vec<u32> {
        let mut r = vec![id, points.len() as u32];
        let mut temps = vec![0u32; 16];
        let mut valeurs = vec![0u32; 16];
        for (i, (t, v)) in points.iter().enumerate() {
            temps[i] = *t;
            valeurs[i] = *v;
        }
        r.extend(temps);
        r.extend(valeurs);
        r
    }

    fn bande_float(id: u32, points: &[(u32, f32)]) -> Vec<u32> {
        let mut r = vec![id, points.len() as u32];
        let mut temps = vec![0u32; 16];
        let mut valeurs = vec![0u32; 16];
        for (i, (t, v)) in points.iter().enumerate() {
            temps[i] = *t;
            valeurs[i] = v.to_bits();
        }
        r.extend(temps);
        r.extend(valeurs);
        r
    }

    fn lumiere(id: u32, carte: u32, pos: [f32; 3], debut: f32, fin: f32, params: u32) -> Vec<u32> {
        let (x, y, z) = if pos == [0.0; 3] { (0.0, 0.0, 0.0) } else { ((ORIGINE_LUMIERE - pos[0]) * 36.0, (ORIGINE_LUMIERE - pos[1]) * 36.0, pos[2] * 36.0) };
        let mut r = vec![id, carte, x.to_bits(), y.to_bits(), z.to_bits(), (debut * 36.0).to_bits(), (fin * 36.0).to_bits()];
        r.extend([params, 0, 0, 0, 0, 0, 0, 0]);
        r
    }

    fn table_de_test() -> TableDesLumieres {
        // Jeu 1 : global, ciel bleu (0x00RRGGBB : 0x55AAFF = R 0x55, G 0xAA, B 0xFF) a midi, noir a minuit.
        // Jeu 2 : local, ciel vert toute la journee, brouillard court.
        let light = dbc(&[lumiere(1, 0, [0.0; 3], 0.0, 0.0, 1), lumiere(2, 0, [-9000.0, 500.0, 50.0], 100.0, 300.0, 2)]);
        let mut ints = Vec::new();
        for b in 0..18u32 {
            ints.push(bande_int(18 - 17 + b, &[(0, 0x000000), (1440, 0x55AAFF)]));
            ints.push(bande_int(2 * 18 - 17 + b, &[(0, 0x00FF00)]));
        }
        let mut floats = Vec::new();
        for b in 0..6u32 {
            floats.push(bande_float(6 - 5 + b, &[(0, 36.0 * 1000.0)]));
            floats.push(bande_float(2 * 6 - 5 + b, &[(0, 36.0 * 200.0)]));
        }
        TableDesLumieres::parse(&light, None, &dbc(&ints), &dbc(&floats)).expect("tables")
    }

    #[test]
    fn les_positions_et_rayons_sont_ramenes_en_yards() {
        let t = table_de_test();
        assert_eq!(t.lumieres.len(), 2);
        let l = &t.lumieres[1];
        assert!((l.position[0] + 9000.0).abs() < 0.5 && (l.position[1] - 500.0).abs() < 0.5 && (l.position[2] - 50.0).abs() < 0.01);
        assert!((l.debut_de_fondu - 100.0).abs() < 0.01 && (l.fin_de_fondu - 300.0).abs() < 0.01);
        assert!(t.lumieres[0].est_globale() && !l.est_globale());
        assert_eq!(t.parametres.len(), 2);
        assert_eq!(t.parametres[&1].bandes_int.len(), 18);
        assert_eq!(t.parametres[&1].bandes_float.len(), 6);
    }

    #[test]
    fn une_bande_s_interpole_et_boucle_sur_la_journee() {
        let t = table_de_test();
        let p = &t.parametres[&1];
        let midi = p.couleur(bande_int::CIEL_HAUT, 1440);
        assert!((midi[0] - 0x55 as f32 / 255.0).abs() < 1e-3 && (midi[1] - 0xAA as f32 / 255.0).abs() < 1e-3 && (midi[2] - 1.0).abs() < 1e-3);
        let six_heures = p.couleur(bande_int::CIEL_HAUT, 720);
        assert!((six_heures[2] - 0.5).abs() < 1e-3);
        // 18 h : a mi-chemin du retour vers minuit (cyclique).
        let dix_huit = p.couleur(bande_int::CIEL_HAUT, 2160);
        assert!((dix_huit[2] - 0.5).abs() < 1e-3);
        assert!((p.valeur(bande_float::DISTANCE_DE_BROUILLARD, 100) - 36000.0).abs() < 0.5);
    }

    #[test]
    fn la_lumiere_locale_se_melange_selon_la_distance() {
        let t = table_de_test();
        // Loin de la lumiere locale : la globale seule.
        let loin = t.ambiance(0, [-5000.0, 0.0, 0.0], 1440, 0).unwrap();
        assert_eq!(loin.lumieres_melangees, 1);
        assert!((loin.ciel_haut[2] - 1.0).abs() < 1e-3);
        assert!((loin.distance_de_brouillard - 1000.0).abs() < 0.01);
        // Au centre : la locale impose son vert.
        let centre = t.ambiance(0, [-9000.0, 500.0, 50.0], 1440, 0).unwrap();
        assert_eq!(centre.lumieres_melangees, 2);
        assert!((centre.ciel_haut[1] - 1.0).abs() < 1e-3 && centre.ciel_haut[2].abs() < 1e-3);
        assert!((centre.distance_de_brouillard - 200.0).abs() < 0.01);
        // A 200 yards : moitie du fondu (100..300).
        let moitie = t.ambiance(0, [-9200.0, 500.0, 50.0], 1440, 0).unwrap();
        assert!((moitie.ciel_haut[2] - 0.5).abs() < 1e-3 && (moitie.ciel_haut[1] - (0.5 + 0xAA as f32 / 255.0 * 0.5)).abs() < 1e-3);
        // Une autre carte n'a rien.
        assert!(t.ambiance(1, [0.0; 3], 0, 0).is_none());
    }
}
