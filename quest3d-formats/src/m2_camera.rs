//! TSK-745 -- caméras M2 (survols de cinématique, portraits).
//!
//! Format mesuré sur `Cameras\FlyByHuman.m2`, `FlybyNightElf.m2` et
//! `FlyByDeathKnight.m2` (3.3.5a, version 264) : une caméra de 100 octets,
//! `type u32 | fov f32 | far f32 | near f32 | piste position (20) | base
//! position (3 f32) | piste cible (20) | base cible (3 f32) | piste roulis (20)`.
//! Une piste est `interp u16 | séquence globale i16 | timestamps (n,ofs) |
//! valeurs (n,ofs)` ; chacun des deux tableaux contient un sous-tableau
//! `(n,ofs)` par séquence d'animation. Les `u32` des timestamps sont en
//! millisecondes. Interpolation 2 (Hermite) : 9 flottants par clé (valeur,
//! tangente entrante, tangente sortante) ; 1 (linéaire) et 0 (aucune) : 3.
//! Les valeurs de position et de cible sont des DÉCALAGES relatifs à leur base ;
//! le roulis est un angle (1 flottant par clé).
//!
//! Hors de ce module : la conversion de repère et l'origine monde viennent de
//! `CinematicCamera.dbc`.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::io;

/// Offset, dans l'en-tête MD20 3.3.5a, du couple `(nCameras, ofsCameras)`.
const ENTETE_CAMERAS: usize = 272;
/// Taille d'une caméra sur disque en 3.3.5a.
const TAILLE_CAMERA: usize = 100;
const VERSION_WOTLK: u32 = 264;
/// TSK-1286 : a partir de Cataclysm (MD20 272 et plus), la camera n'a plus de `fov` fixe ; une piste FoV
/// s'ajoute en fin (wowdev `M2Camera`, `>= Cata`) : 116 octets.
const VERSION_CATA: u32 = 272;
const TAILLE_CAMERA_CATA: usize = 116;
/// FoV d'une camera Cata sans cle de FoV (valeur de wowdev pour les cameras de scene).
const FOV_PAR_DEFAUT: f32 = 0.7;

fn invalide(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

fn u32_a(d: &[u8], o: usize) -> io::Result<u32> {
    d.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).ok_or_else(|| invalide(format!("lecture hors fichier à {o}")))
}
fn f32_a(d: &[u8], o: usize) -> io::Result<f32> {
    Ok(f32::from_bits(u32_a(d, o)?))
}

/// Clé d'une piste animée.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cle<T> {
    /// Millisecondes depuis le début de la séquence.
    pub temps_ms: u32,
    pub valeur: T,
    /// Tangentes de Hermite (interpolation 2), sinon la valeur elle-même.
    pub entrante: T,
    pub sortante: T,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Piste<T> {
    /// 0 aucune, 1 linéaire, 2 Hermite.
    pub interpolation: u16,
    /// `-1` : pas de séquence globale.
    pub sequence_globale: i16,
    /// Clés de la première séquence d'animation (les caméras de cinématique n'en ont qu'une).
    pub cles: Vec<Cle<T>>,
}

impl Piste<[f32; 3]> {
    /// Valeur à `t` ms (bornée au début et à la fin). Hermite cubique si
    /// l'interpolation vaut 2, linéaire sinon.
    pub fn echantillon(&self, t: u32) -> Option<[f32; 3]> {
        echantillonner(&self.cles, t, self.interpolation, |a, b, s| {
            [a[0] + (b[0] - a[0]) * s, a[1] + (b[1] - a[1]) * s, a[2] + (b[2] - a[2]) * s]
        }, |p0, m0, p1, m1, s| {
            let (s2, s3) = (s * s, s * s * s);
            let (h00, h10, h01, h11) = (2.0 * s3 - 3.0 * s2 + 1.0, s3 - 2.0 * s2 + s, -2.0 * s3 + 3.0 * s2, s3 - s2);
            std::array::from_fn(|i| h00 * p0[i] + h10 * m0[i] + h01 * p1[i] + h11 * m1[i])
        })
    }
}

impl Piste<f32> {
    pub fn echantillon(&self, t: u32) -> Option<f32> {
        echantillonner(&self.cles, t, self.interpolation, |a, b, s| a + (b - a) * s, |p0, m0, p1, m1, s| {
            let (s2, s3) = (s * s, s * s * s);
            (2.0 * s3 - 3.0 * s2 + 1.0) * p0 + (s3 - 2.0 * s2 + s) * m0 + (-2.0 * s3 + 3.0 * s2) * p1 + (s3 - s2) * m1
        })
    }
}

fn echantillonner<T: Copy>(
    cles: &[Cle<T>],
    t: u32,
    interpolation: u16,
    lineaire: impl Fn(T, T, f32) -> T,
    hermite: impl Fn(T, T, T, T, f32) -> T,
) -> Option<T> {
    let (premiere, derniere) = (cles.first()?, cles.last()?);
    if t <= premiere.temps_ms || cles.len() == 1 {
        return Some(premiere.valeur);
    }
    if t >= derniere.temps_ms {
        return Some(derniere.valeur);
    }
    let i = cles.partition_point(|c| c.temps_ms <= t) - 1;
    let (a, b) = (&cles[i], &cles[i + 1]);
    let duree = (b.temps_ms - a.temps_ms) as f32;
    let s = (t - a.temps_ms) as f32 / duree;
    Some(match interpolation {
        0 => a.valeur,
        2 => hermite(a.valeur, a.sortante, b.valeur, b.entrante, s),
        _ => lineaire(a.valeur, b.valeur, s),
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct CameraM2 {
    /// 0 portrait, 1 fiche de personnage, -1 autre (les survols).
    pub type_: i32,
    /// Radians.
    pub fov: f32,
    pub plan_lointain: f32,
    pub plan_proche: f32,
    pub position_base: [f32; 3],
    pub cible_base: [f32; 3],
    /// Décalages à ajouter à `position_base`.
    pub position: Piste<[f32; 3]>,
    /// Décalages à ajouter à `cible_base`.
    pub cible: Piste<[f32; 3]>,
    pub roulis: Piste<f32>,
}

impl CameraM2 {
    /// Durée de l'animation de position/cible, en ms.
    pub fn duree_ms(&self) -> u32 {
        let fin = |p: &[Cle<[f32; 3]>]| p.last().map_or(0, |c| c.temps_ms);
        fin(&self.position.cles).max(fin(&self.cible.cles))
    }

    /// Position et cible absolues (repère du M2) à `t` ms.
    pub fn a(&self, t: u32) -> Option<([f32; 3], [f32; 3])> {
        let p = self.position.echantillon(t)?;
        let c = self.cible.echantillon(t)?;
        let ajoute = |b: [f32; 3], d: [f32; 3]| [b[0] + d[0], b[1] + d[1], b[2] + d[2]];
        Some((ajoute(self.position_base, p), ajoute(self.cible_base, c)))
    }
}

/// Pistes `(timestamps, valeurs)` : tableau de sous-tableaux, on lit la première séquence.
fn lire_piste<T: Copy>(
    d: &[u8],
    o: usize,
    taille_valeur: usize,
    lire_valeur: impl Fn(&[u8], usize, u16) -> io::Result<(T, T, T)>,
) -> io::Result<Piste<T>> {
    let interpolation = u32_a(d, o)? as u16;
    let sequence_globale = (u32_a(d, o)? >> 16) as u16 as i16;
    let (n_ts, o_ts, n_val, o_val) = (u32_a(d, o + 4)?, u32_a(d, o + 8)? as usize, u32_a(d, o + 12)?, u32_a(d, o + 16)? as usize);
    if n_ts == 0 || n_val == 0 {
        return Ok(Piste { interpolation, sequence_globale, cles: Vec::new() });
    }
    let (n_cles, o_cles) = (u32_a(d, o_ts)? as usize, u32_a(d, o_ts + 4)? as usize);
    let (n_vals, o_vals) = (u32_a(d, o_val)? as usize, u32_a(d, o_val + 4)? as usize);
    if n_cles != n_vals {
        return Err(invalide(format!("piste incohérente : {n_cles} horodatages pour {n_vals} valeurs")));
    }
    let pas = if interpolation == 2 { taille_valeur * 3 } else { taille_valeur };
    let mut cles = Vec::with_capacity(n_cles);
    for k in 0..n_cles {
        let temps_ms = u32_a(d, o_cles + k * 4)?;
        let (valeur, entrante, sortante) = lire_valeur(d, o_vals + k * pas, interpolation)?;
        cles.push(Cle { temps_ms, valeur, entrante, sortante });
    }
    Ok(Piste { interpolation, sequence_globale, cles })
}

fn vec3(d: &[u8], o: usize) -> io::Result<[f32; 3]> {
    Ok([f32_a(d, o)?, f32_a(d, o + 4)?, f32_a(d, o + 8)?])
}

/// Lit les caméras d'un M2 3.3.5a (octets du fichier entier, magie `MD20`), ou d'un M2 Cataclysm et plus
/// (bloc `MD20` d'un `MD21`, version 272 et plus).
pub fn lire_cameras(m2: &[u8]) -> io::Result<Vec<CameraM2>> {
    if m2.get(0..4) != Some(b"MD20") {
        return Err(invalide("magie MD20 absente"));
    }
    let version = u32_a(m2, 4)?;
    let cata = version >= VERSION_CATA;
    if version != VERSION_WOTLK && !cata {
        return Err(invalide(format!("version M2 {version} non gérée (3.3.5a = {VERSION_WOTLK}, Cataclysm et plus >= {VERSION_CATA})")));
    }
    // Sans le `fov` fixe, les champs suivants remontent de 4 octets.
    let (taille, d) = if cata { (TAILLE_CAMERA_CATA, 4) } else { (TAILLE_CAMERA, 0) };
    let (n, ofs) = (u32_a(m2, ENTETE_CAMERAS)? as usize, u32_a(m2, ENTETE_CAMERAS + 4)? as usize);
    if n > 64 {
        return Err(invalide(format!("{n} caméras : valeur aberrante")));
    }
    let mut sortie = Vec::with_capacity(n);
    for i in 0..n {
        let c = ofs + i * taille;
        let vecteur = |d: &[u8], o: usize, interp: u16| -> io::Result<([f32; 3], [f32; 3], [f32; 3])> {
            let v = vec3(d, o)?;
            if interp == 2 { Ok((v, vec3(d, o + 12)?, vec3(d, o + 24)?)) } else { Ok((v, v, v)) }
        };
        let roulis = |d: &[u8], o: usize, interp: u16| -> io::Result<(f32, f32, f32)> {
            let v = f32_a(d, o)?;
            if interp == 2 { Ok((v, f32_a(d, o + 4)?, f32_a(d, o + 8)?)) } else { Ok((v, v, v)) }
        };
        let fov = if cata {
            lire_piste(m2, c + 96, 4, roulis)?.cles.first().map(|k| k.valeur).filter(|f| *f > 0.0).unwrap_or(FOV_PAR_DEFAUT)
        } else {
            f32_a(m2, c + 4)?
        };
        sortie.push(CameraM2 {
            type_: u32_a(m2, c)? as i32,
            fov,
            plan_lointain: f32_a(m2, c + 8 - d)?,
            plan_proche: f32_a(m2, c + 12 - d)?,
            position: lire_piste(m2, c + 16 - d, 12, vecteur)?,
            position_base: vec3(m2, c + 36 - d)?,
            cible: lire_piste(m2, c + 48 - d, 12, vecteur)?,
            cible_base: vec3(m2, c + 68 - d)?,
            roulis: lire_piste(m2, c + 80 - d, 4, roulis)?,
        });
    }
    Ok(sortie)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cle(t: u32, v: f32) -> Cle<f32> {
        Cle { temps_ms: t, valeur: v, entrante: 0.0, sortante: 0.0 }
    }

    #[test]
    fn l_echantillon_borne_et_interpole() {
        let p = Piste { interpolation: 1, sequence_globale: -1, cles: vec![cle(100, 0.0), cle(200, 10.0)] };
        assert_eq!(p.echantillon(0), Some(0.0), "avant la première clé");
        assert_eq!(p.echantillon(150), Some(5.0), "milieu, linéaire");
        assert_eq!(p.echantillon(999), Some(10.0), "après la dernière");
        assert_eq!(Piste::<f32>::default().echantillon(5), None, "piste vide");
    }

    #[test]
    fn hermite_passe_par_les_cles_et_suit_les_tangentes() {
        let p = Piste {
            interpolation: 2,
            sequence_globale: -1,
            cles: vec![
                Cle { temps_ms: 0, valeur: 0.0, entrante: 0.0, sortante: 4.0 },
                Cle { temps_ms: 100, valeur: 0.0, entrante: -4.0, sortante: 0.0 },
            ],
        };
        assert_eq!(p.echantillon(0), Some(0.0));
        assert_eq!(p.echantillon(100), Some(0.0));
        let milieu = p.echantillon(50).unwrap();
        assert!(milieu > 0.4, "les tangentes bombent la courbe : {milieu}");
    }

    #[test]
    fn un_fichier_qui_n_est_pas_un_m2_est_refuse() {
        assert!(lire_cameras(b"pas un m2").is_err());
        let mut m = vec![0u8; 400];
        m[0..4].copy_from_slice(b"MD20");
        m[4..8].copy_from_slice(&256u32.to_le_bytes());
        assert!(lire_cameras(&m).unwrap_err().to_string().contains("version"), "version vanilla refusée");
    }

    #[test]
    fn un_decalage_hors_fichier_est_une_erreur_pas_un_panic() {
        let mut m = vec![0u8; 400];
        m[0..4].copy_from_slice(b"MD20");
        m[4..8].copy_from_slice(&264u32.to_le_bytes());
        m[ENTETE_CAMERAS..ENTETE_CAMERAS + 4].copy_from_slice(&1u32.to_le_bytes());
        m[ENTETE_CAMERAS + 4..ENTETE_CAMERAS + 8].copy_from_slice(&390u32.to_le_bytes());
        assert!(lire_cameras(&m).is_err());
    }

    /// Les trois survols mesurés : une caméra, Hermite, durées 48 à 102 s, positions finies.
    #[test]
    fn les_survols_reels_du_client_se_lisent() {
        // Client réel : le test ne s'exécute que là où il est monté.
        let dir = std::path::PathBuf::from(quest3d_mpq::chemin_du_client_de_test());
        if !dir.est_dossier() {
            return;
        }
        let Ok(mpq) = quest3d_mpq::MpqSet::open(&dir, &[dir.join("enUS")]) else { return };
        for (nom, duree_min, duree_max) in [("FlyByHuman", 85_000, 90_000), ("FlybyNightElf", 100_000, 105_000), ("FlyByDeathKnight", 47_000, 50_000)] {
            let octets = mpq.read(&format!(r"Cameras\{nom}.m2")).unwrap_or_else(|| panic!("{nom}.m2 absent du client monté"));
            let cams = lire_cameras(&octets).unwrap_or_else(|e| panic!("{nom} : {e}"));
            assert_eq!(cams.len(), 1, "{nom}");
            let c = &cams[0];
            assert_eq!(c.type_, -1, "{nom} : survol");
            assert_eq!(c.position.interpolation, 2, "{nom}");
            assert!(c.position.cles.len() >= 16, "{nom} : {} clés", c.position.cles.len());
            assert!((duree_min..=duree_max).contains(&c.duree_ms()), "{nom} : durée {}", c.duree_ms());
            for t in (0..c.duree_ms()).step_by(1000) {
                let (p, cible) = c.a(t).expect("échantillon");
                assert!(p.iter().chain(cible.iter()).all(|v| v.is_finite()), "{nom} @ {t} : {p:?} {cible:?}");
            }
            // Le survol commence à la base (décalage 0).
            let (p0, _) = c.a(0).unwrap();
            assert_eq!(p0, c.position_base, "{nom} : départ = base");
        }
    }
}
