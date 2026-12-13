//! TSK-819 -- transports : navires et zeppelins (`GAMEOBJECT_TYPE_MO_TRANSPORT`, type 15), ascenseurs et tram
//! (`GAMEOBJECT_TYPE_TRANSPORT`, type 11), et position d'un passager.
//!
//! Le serveur n'envoie pas la position d'un transport en mouvement : il envoie sa **progression sur le trajet**
//! (`UPDATEFLAG_TRANSPORT`) et chaque client calcule la position avec les memes donnees. Ce module porte le calcul
//! d'AzerothCore (`TransportMgr::GeneratePath`, `MotionTransport::CalculateSegmentPos`, `StaticTransport::RelocateToProgress`,
//! `TransportBase::CalculatePassengerPosition`), lui-meme tire du client d'origine. Coordonnees du serveur
//! (x vers le nord, y vers l'ouest) : la conversion vers la scene est faite ailleurs (`coords`).
//!
//! Aucun lien avec le moteur de rendu : ce sont des fonctions pures, testables sans fenetre.

use glam::Vec3;

use std::f32::consts::{PI, TAU};

// ---------------------------------------------------------------------------------------------------------------
// Spline de Catmull-Rom (`Movement::Spline<double>` de G3D/AzerothCore)
// ---------------------------------------------------------------------------------------------------------------

/// Matrice de Catmull-Rom de `Spline.cpp` (lignes de la matrice 4x4).
const CATMULL_ROM: [[f32; 4]; 4] = [
    [-0.5, 1.5, -1.5, 0.5],
    [1.0, -2.5, 2.0, -0.5],
    [-0.5, 0.0, 0.5, 0.0],
    [0.0, 1.0, 0.0, 0.0],
];

/// `STEPS_PER_SEGMENT` : nombre d'echantillons pour la longueur d'un segment.
const PAS_PAR_SEGMENT: u32 = 3;

fn poids(t_vec: [f32; 4]) -> [f32; 4] {
    let mut w = [0.0f32; 4];
    for (j, wj) in w.iter_mut().enumerate() {
        *wj = t_vec[0] * CATMULL_ROM[0][j] + t_vec[1] * CATMULL_ROM[1][j] + t_vec[2] * CATMULL_ROM[2][j] + t_vec[3] * CATMULL_ROM[3][j];
    }
    w
}

fn combiner(p: &[Vec3], w: [f32; 4]) -> Vec3 {
    p[0] * w[0] + p[1] * w[1] + p[2] * w[2] + p[3] * w[3]
}

/// `C_Evaluate` : quatre points de controle consecutifs.
fn evaluer(p: &[Vec3], t: f32) -> Vec3 {
    combiner(p, poids([t * t * t, t * t, t, 1.0]))
}

/// `C_Evaluate_Derivative`.
fn derivee(p: &[Vec3], t: f32) -> Vec3 {
    combiner(p, poids([3.0 * t * t, 2.0 * t, 1.0, 0.0]))
}

/// Une spline ouverte avec ses longueurs cumulees. `lo` vaut 1 : `points[0]` et le dernier sont des points virtuels.
#[derive(Debug, Clone)]
pub struct Spline {
    points: Vec<Vec3>,
    lo: usize,
    hi: usize,
    /// Longueurs cumulees (`double` dans le serveur), indexees comme les points.
    longueurs: Vec<f64>,
}

impl Spline {
    /// `init_spline` en mode Catmull-Rom, sans cycle, orientation initiale 0.
    fn depuis_points(controles: &[Vec3]) -> Self {
        let n = controles.len();
        let mut points = vec![Vec3::ZERO; n + 2];
        points[1..=n].copy_from_slice(controles);
        // Point virtuel de tete : on recule d'une unite le long de l'axe de l'orientation 0.
        points[0] = controles[0] - Vec3::new(1.0, 0.0, 0.0);
        points[n + 1] = controles[n - 1];
        let mut s = Self { points, lo: 1, hi: n, longueurs: Vec::new() };
        s.initialiser_longueurs();
        s
    }

    /// `init_spline_custom` : points deja complets (avec leurs trois points virtuels), `lo = 1`, `hi = n - 2`.
    fn brute(points: Vec<Vec3>) -> Self {
        let hi = points.len() - 2;
        Self { points, lo: 1, hi, longueurs: Vec::new() }
    }

    fn longueur_segment(&self, index: usize) -> f64 {
        let p = &self.points[index - 1..];
        let mut courant = p[1];
        let mut total = 0.0f64;
        for i in 1..=PAS_PAR_SEGMENT {
            let suivant = evaluer(p, i as f32 / PAS_PAR_SEGMENT as f32);
            total += f64::from((suivant - courant).length());
            courant = suivant;
        }
        total
    }

    fn initialiser_longueurs(&mut self) {
        self.longueurs = vec![0.0; self.hi + 1];
        let mut cumul = 0.0f64;
        let mut i = self.lo;
        while i < self.hi {
            cumul += self.longueur_segment(i);
            i += 1;
            self.longueurs[i] = cumul;
        }
    }

    /// Distance entre deux indices de la spline.
    fn longueur(&self, de: usize, a: usize) -> f64 {
        self.longueurs[a] - self.longueurs[de]
    }

    pub fn evaluer(&self, index: usize, t: f32) -> Vec3 {
        evaluer(&self.points[index - 1..], t)
    }

    pub fn derivee(&self, index: usize, t: f32) -> Vec3 {
        derivee(&self.points[index - 1..], t)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Trajet d'un navire ou d'un zeppelin
// ---------------------------------------------------------------------------------------------------------------

/// Un point de `TaxiPathNode.dbc`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NoeudDeTrajet {
    pub carte: u32,
    pub position: Vec3,
    /// `actionFlag` : bit 0 « changement de carte », valeur 2 « arret ».
    pub drapeau: u32,
    /// Duree de l'arret, en secondes.
    pub delai: u32,
}

/// Vitesse et acceleration du modele (`Data1` et `Data2` du gabarit d'objet).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cinetique {
    pub vitesse: f32,
    pub acceleration: f32,
}

#[derive(Debug, Clone)]
struct Cadre {
    carte: u32,
    position: Vec3,
    orientation_initiale: f32,
    spline: usize,
    index: usize,
    teleport: bool,
    arret: bool,
    dist_depuis_precedent: f32,
    dist_prochain: f32,
    dist_depuis_arret: f32,
    dist_jusqu_arret: f32,
    temps_depuis: f32,
    temps_jusqu: f32,
    arrivee_ms: u32,
    depart_ms: u32,
    prochaine_arrivee_ms: u32,
    delai: u32,
}

/// Etat d'un transport a un instant donne.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EtatTransport {
    pub carte: u32,
    pub position: Vec3,
    /// Radians, 0 vers le nord du serveur, dans [0, 2 pi).
    pub orientation: f32,
    /// A quai (arret) ou apres un changement de carte : le transport ne se deplace pas.
    pub immobile: bool,
}

#[derive(Debug, Clone)]
pub struct Trajet {
    cadres: Vec<Cadre>,
    splines: Vec<Spline>,
    cinetique: Cinetique,
    duree_ms: u32,
    temps_acceleration: f32,
    dist_acceleration: f32,
}

fn normaliser(o: f32) -> f32 {
    let r = o.rem_euclid(TAU);
    if r.is_nan() { 0.0 } else { r }
}

impl Trajet {
    /// Duree d'un tour complet, en millisecondes : le modulo de `PathProgress`.
    pub fn duree_ms(&self) -> u32 {
        self.duree_ms
    }

    /// Cartes traversees par le trajet.
    pub fn cartes(&self) -> Vec<u32> {
        let mut v: Vec<u32> = self.cadres.iter().map(|c| c.carte).collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    /// Port de `TransportMgr::GeneratePath`. `None` si le trajet est inutilisable (moins de deux noeuds,
    /// vitesse ou acceleration nulle).
    pub fn generer(noeuds: &[NoeudDeTrajet], c: Cinetique) -> Option<Self> {
        if noeuds.len() < 2 || c.vitesse <= 0.0 || c.acceleration <= 0.0 {
            return None;
        }
        // Points supplementaires pour que la derivee existe a chaque noeud.
        let mut tous: Vec<Vec3> = noeuds.iter().map(|n| n.position).collect();
        tous.insert(0, tous[0].lerp(tous[1], -0.2));
        let n = tous.len();
        tous.push(tous[n - 1].lerp(tous[n - 2], -0.2));
        let n = tous.len();
        tous.push(tous[n - 1].lerp(tous[n - 2], -1.0));
        let orientation = Spline::brute(tous);

        let mut cadres: Vec<Cadre> = Vec::new();
        let mut chemin: Vec<Vec3> = Vec::new();
        let mut changement_de_carte = false;
        for (i, noeud) in noeuds.iter().enumerate() {
            if changement_de_carte {
                changement_de_carte = false;
                continue;
            }
            if i != noeuds.len() - 1 && (noeud.drapeau & 1 != 0 || noeud.carte != noeuds[i + 1].carte) {
                if let Some(dernier) = cadres.last_mut() {
                    dernier.teleport = true;
                }
                changement_de_carte = true;
                continue;
            }
            let h = orientation.derivee(i + 1, 0.0);
            cadres.push(Cadre {
                carte: noeud.carte,
                position: noeud.position,
                orientation_initiale: normaliser(h.y.atan2(h.x) + PI),
                spline: 0,
                index: 0,
                teleport: false,
                arret: noeud.drapeau == 2,
                dist_depuis_precedent: -1.0,
                dist_prochain: 0.0,
                dist_depuis_arret: -1.0,
                dist_jusqu_arret: -1.0,
                temps_depuis: 0.0,
                temps_jusqu: 0.0,
                arrivee_ms: 0,
                depart_ms: 0,
                prochaine_arrivee_ms: 0,
                delai: noeud.delai,
            });
            chemin.push(noeud.position);
        }
        if chemin.len() >= 2 {
            // Les premier et dernier noeuds ne servent que de points de controle.
            chemin.remove(0);
            cadres.remove(0);
            chemin.pop();
            cadres.pop();
        }
        if cadres.is_empty() {
            return None;
        }
        let nb = cadres.len();
        let dernier = nb - 1;
        cadres[dernier].teleport = true;

        let vitesse = c.vitesse;
        let acceleration = c.acceleration;
        let dist_acceleration = 0.5 * vitesse * vitesse / acceleration;
        let temps_acceleration = vitesse / acceleration;

        let mut premier_arret: i64 = -1;
        let mut dernier_arret: i64 = -1;
        cadres[0].dist_depuis_precedent = 0.0;
        cadres[0].index = 1;
        if cadres[0].arret {
            premier_arret = 0;
            dernier_arret = 0;
        }

        let mut splines: Vec<Spline> = Vec::new();
        let mut debut = 0usize;
        for i in 1..nb {
            if cadres[i - 1].teleport || i + 1 == nb {
                let extra = usize::from(!cadres[i - 1].teleport);
                let compte = i - debut + extra;
                let spline = Spline::depuis_points(&chemin[debut..debut + compte]);
                let id = splines.len();
                for j in debut..i + extra {
                    cadres[j].index = j - debut + 1;
                    cadres[j].dist_depuis_precedent = spline.longueur(j - debut, j + 1 - debut) as f32;
                    if j > 0 {
                        cadres[j - 1].dist_prochain = cadres[j].dist_depuis_precedent;
                    }
                    cadres[j].spline = id;
                }
                if cadres[i - 1].teleport {
                    cadres[i].index = i - debut + 1;
                    cadres[i].dist_depuis_precedent = 0.0;
                    cadres[i - 1].dist_prochain = 0.0;
                    cadres[i].spline = id;
                }
                splines.push(spline);
                debut = i;
            }
            if cadres[i].arret {
                if premier_arret == -1 {
                    premier_arret = i as i64;
                }
                dernier_arret = i as i64;
            }
        }
        cadres[dernier].dist_prochain = cadres[0].dist_depuis_precedent;
        if premier_arret == -1 || dernier_arret == -1 {
            premier_arret = 0;
            dernier_arret = 0;
        }

        // Distance parcourue depuis le dernier arret, et jusqu'au prochain.
        let mut cumul = 0.0f32;
        for i in 0..nb {
            let j = (i + dernier_arret as usize) % nb;
            if cadres[j].arret || j as i64 == dernier_arret {
                cumul = 0.0;
            } else {
                cumul += cadres[j].dist_depuis_precedent;
            }
            cadres[j].dist_depuis_arret = cumul;
        }
        cumul = 0.0;
        for i in (0..nb).rev() {
            let j = (i + premier_arret as usize) % nb;
            cumul += cadres[(j + 1) % nb].dist_depuis_precedent;
            cadres[j].dist_jusqu_arret = cumul;
            if cadres[j].arret || j as i64 == premier_arret {
                cumul = 0.0;
            }
        }

        // Temps jusqu'a l'image suivante, selon le profil acceleration / croisiere / freinage.
        for c in cadres.iter_mut() {
            let total = c.dist_depuis_arret + c.dist_jusqu_arret;
            c.temps_jusqu = if total < 2.0 * dist_acceleration {
                if c.dist_depuis_arret < c.dist_jusqu_arret {
                    let segment = 2.0 * ((c.dist_jusqu_arret + c.dist_depuis_arret) / acceleration).sqrt();
                    segment - (2.0 * c.dist_depuis_arret / acceleration).sqrt()
                } else {
                    (2.0 * c.dist_jusqu_arret / acceleration).sqrt()
                }
            } else if c.dist_depuis_arret < dist_acceleration {
                let segment = (c.dist_jusqu_arret + c.dist_depuis_arret) / vitesse + vitesse / acceleration;
                segment - (2.0 * c.dist_depuis_arret / acceleration).sqrt()
            } else if c.dist_jusqu_arret < dist_acceleration {
                (2.0 * c.dist_jusqu_arret / acceleration).sqrt()
            } else {
                c.dist_jusqu_arret / vitesse + 0.5 * vitesse / acceleration
            };
        }
        let mut segment = 0.0f32;
        for i in 0..nb {
            let j = (i + dernier_arret as usize) % nb;
            if cadres[j].arret || j as i64 == dernier_arret {
                segment = cadres[j].temps_jusqu;
            }
            cadres[j].temps_depuis = segment - cadres[j].temps_jusqu;
        }

        // Horloge du trajet.
        cadres[0].arrivee_ms = 0;
        let mut temps = 0.0f32;
        if cadres[0].arret {
            temps = cadres[0].delai as f32;
            cadres[0].depart_ms = (temps * 1000.0) as u32;
        }
        for i in 1..nb {
            temps += cadres[i - 1].temps_jusqu;
            if cadres[i].arret {
                cadres[i].arrivee_ms = (temps * 1000.0) as u32;
                cadres[i - 1].prochaine_arrivee_ms = cadres[i].arrivee_ms;
                temps += cadres[i].delai as f32;
                cadres[i].depart_ms = (temps * 1000.0) as u32;
            } else {
                temps -= cadres[i].temps_jusqu;
                cadres[i].arrivee_ms = (temps * 1000.0) as u32;
                cadres[i - 1].prochaine_arrivee_ms = cadres[i].arrivee_ms;
                cadres[i].depart_ms = cadres[i].arrivee_ms;
            }
        }
        cadres[dernier].prochaine_arrivee_ms = cadres[dernier].depart_ms;
        let duree_ms = cadres[dernier].depart_ms;

        Some(Self { cadres, splines, cinetique: c, duree_ms, temps_acceleration, dist_acceleration })
    }

    /// `MotionTransport::CalculateSegmentPos` : fraction du segment courant, de 0 a 1.
    fn position_dans_le_segment(&self, c: &Cadre, maintenant_s: f32) -> f32 {
        let vitesse = self.cinetique.vitesse;
        let acceleration = self.cinetique.acceleration;
        let ecoule = maintenant_s - c.depart_ms as f32 / 1000.0;
        let depuis = c.temps_depuis + ecoule;
        let jusqu = c.temps_jusqu - ecoule;
        let position = if depuis < jusqu {
            let dist = if depuis < self.temps_acceleration {
                0.5 * acceleration * depuis * depuis
            } else {
                self.dist_acceleration + (depuis - self.temps_acceleration) * vitesse
            };
            dist - c.dist_depuis_arret
        } else {
            let dist = if jusqu < self.temps_acceleration {
                0.5 * acceleration * jusqu * jusqu
            } else {
                self.dist_acceleration + (jusqu - self.temps_acceleration) * vitesse
            };
            c.dist_jusqu_arret - dist
        };
        position / c.dist_prochain
    }

    /// Etat du transport pour une progression donnee (`PathProgress` du serveur, en ms).
    pub fn etat(&self, progression_ms: u64) -> EtatTransport {
        let minuterie = (progression_ms % u64::from(self.duree_ms.max(1))) as u32;
        // Dernier cadre deja arrive.
        let i = self.cadres.iter().rposition(|c| c.arrivee_ms <= minuterie).unwrap_or(0);
        let c = &self.cadres[i];
        let immobile_ici = EtatTransport { carte: c.carte, position: c.position, orientation: c.orientation_initiale, immobile: true };
        if minuterie < c.depart_ms {
            return immobile_ici;
        }
        if c.teleport {
            // Le serveur retire le transport de la carte puis le replace sur le noeud suivant (autre carte).
            let suivant = &self.cadres[(i + 1) % self.cadres.len()];
            return EtatTransport { carte: suivant.carte, position: suivant.position, orientation: suivant.orientation_initiale, immobile: true };
        }
        if c.dist_prochain <= 0.0 {
            return immobile_ici;
        }
        let t = self.position_dans_le_segment(c, minuterie as f32 * 0.001).clamp(0.0, 1.0);
        let spline = &self.splines[c.spline];
        // Le dernier segment d'une spline n'a pas de suivant a evaluer.
        let index = c.index.min(spline.hi.saturating_sub(1)).max(spline.lo);
        let p = spline.evaluer(index, t);
        let d = spline.derivee(index, t);
        EtatTransport { carte: c.carte, position: p, orientation: normaliser(d.y.atan2(d.x) + PI), immobile: false }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Ascenseurs et tram (`TransportAnimation.dbc`)
// ---------------------------------------------------------------------------------------------------------------

/// Les points d'animation d'un transport statique, tries par temps (ms).
#[derive(Debug, Clone, Default)]
pub struct AnimationPlateforme {
    noeuds: Vec<(u32, Vec3)>,
}

impl AnimationPlateforme {
    pub fn depuis_noeuds(mut noeuds: Vec<(u32, Vec3)>) -> Option<Self> {
        if noeuds.is_empty() {
            return None;
        }
        noeuds.sort_by_key(|n| n.0);
        Some(Self { noeuds })
    }

    /// Duree du trajet complet : le temps du dernier point (`TotalTime`).
    pub fn duree_ms(&self) -> u32 {
        self.noeuds.last().map_or(0, |n| n.0)
    }

    /// Decalage par rapport a la position de depart, pour une progression donnee (`GetAnimNode` + interpolation lineaire).
    pub fn decalage(&self, progression_ms: u32) -> Vec3 {
        let Some(i) = self.noeuds.iter().rposition(|n| progression_ms >= n.0) else { return self.noeuds[0].1 };
        let (t0, p0) = self.noeuds[i];
        let Some(&(t1, p1)) = self.noeuds.get(i + 1) else { return p0 };
        if t1 == t0 {
            return p0;
        }
        p0 + (p1 - p0) * ((progression_ms - t0) as f32 / (t1 - t0) as f32)
    }

    /// Position dans le monde : position de depart (celle du bloc de creation) + decalage tourne de l'angle du trajet.
    pub fn position(&self, depart: Vec3, angle_trajet: f32, progression_ms: u32) -> Vec3 {
        let d = self.decalage(progression_ms);
        let (s, c) = angle_trajet.sin_cos();
        depart + Vec3::new(d.x * c - d.y * s, d.x * s + d.y * c, d.z)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Passagers (`TransportBase::CalculatePassengerPosition` / `Offset`)
// ---------------------------------------------------------------------------------------------------------------

/// Position et orientation dans le monde (x, y, z, o).
pub type Pose = (Vec3, f32);

/// Pose d'un passager dans le monde, d'apres son decalage local et la pose du transport.
pub fn pose_monde(transport: Pose, local: Pose) -> Pose {
    let (tp, to) = transport;
    let (lp, lo) = local;
    let (s, c) = to.sin_cos();
    (Vec3::new(tp.x + lp.x * c - lp.y * s, tp.y + lp.y * c + lp.x * s, tp.z + lp.z), normaliser(lo + to))
}

/// Decalage local d'un passager, d'apres sa pose dans le monde et celle du transport (l'inverse de `pose_monde`).
pub fn pose_locale(transport: Pose, monde: Pose) -> Pose {
    let (tp, to) = transport;
    let (mp, mo) = monde;
    let (dx, dy) = (mp.x - tp.x, mp.y - tp.y);
    let (s, c) = to.sin_cos();
    (Vec3::new(dx * c + dy * s, dy * c - dx * s, mp.z - tp.z), normaliser(mo - to))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noeud(carte: u32, x: f32, y: f32, z: f32, drapeau: u32, delai: u32) -> NoeudDeTrajet {
        NoeudDeTrajet { carte, position: Vec3::new(x, y, z), drapeau, delai }
    }

    /// Un va-et-vient sur une seule carte avec un quai a chaque bout.
    fn aller_retour() -> Trajet {
        let n = vec![
            noeud(0, 0.0, 0.0, 0.0, 0, 0),
            noeud(0, 100.0, 0.0, 0.0, 2, 30),
            noeud(0, 300.0, 0.0, 0.0, 0, 0),
            noeud(0, 500.0, 0.0, 0.0, 2, 30),
            noeud(0, 600.0, 0.0, 0.0, 0, 0),
        ];
        Trajet::generer(&n, Cinetique { vitesse: 30.0, acceleration: 1.0 }).expect("trajet")
    }

    #[test]
    fn un_trajet_inutilisable_est_refuse() {
        let un = [noeud(0, 0.0, 0.0, 0.0, 0, 0)];
        assert!(Trajet::generer(&un, Cinetique { vitesse: 30.0, acceleration: 1.0 }).is_none());
        let deux = [noeud(0, 0.0, 0.0, 0.0, 0, 0), noeud(0, 1.0, 0.0, 0.0, 0, 0)];
        assert!(Trajet::generer(&deux, Cinetique { vitesse: 0.0, acceleration: 1.0 }).is_none());
        assert!(Trajet::generer(&deux, Cinetique { vitesse: 30.0, acceleration: 0.0 }).is_none());
    }

    #[test]
    fn le_navire_attend_a_quai_le_delai_du_noeud_puis_repart() {
        let t = aller_retour();
        let quai: Vec<&Cadre> = t.cadres.iter().filter(|c| c.arret).collect();
        assert_eq!(quai.len(), 2);
        for q in &quai {
            assert_eq!(q.depart_ms - q.arrivee_ms, 30_000, "arret de 30 s");
        }
        // A l'arret, le navire est exactement sur le noeud et immobile.
        let milieu = (quai[0].arrivee_ms + quai[0].depart_ms) / 2;
        let e = t.etat(u64::from(milieu));
        assert!(e.immobile && (e.position - quai[0].position).length() < 1e-3, "{e:?}");
        // En route, il bouge.
        let en_route = t.etat(u64::from(quai[0].depart_ms) + 20_000);
        assert!(!en_route.immobile && en_route.position.x > quai[0].position.x);
    }

    #[test]
    fn la_position_est_continue_et_ne_depasse_pas_la_vitesse_du_modele() {
        let t = aller_retour();
        let pas = 250u64;
        let mut precedent = t.etat(0);
        for k in 1..(u64::from(t.duree_ms()) / pas) {
            let e = t.etat(k * pas);
            if !precedent.immobile && !e.immobile {
                let v = (e.position - precedent.position).length() / (pas as f32 / 1000.0);
                assert!(v <= 30.0 * 1.05, "vitesse {v} m/s a t={}", k * pas);
            }
            precedent = e;
        }
    }

    #[test]
    fn le_tour_est_periodique() {
        let t = aller_retour();
        let d = u64::from(t.duree_ms());
        let a = t.etat(12_345);
        let b = t.etat(12_345 + 3 * d);
        assert_eq!((a.position, a.carte), (b.position, b.carte), "progression modulo la duree");
    }

    #[test]
    fn un_changement_de_carte_replace_le_navire_sur_la_carte_suivante() {
        // Quai de depart sur la carte 1, trajet jusqu'a un quai sur la carte 0.
        let n = vec![
            noeud(1, 0.0, 0.0, 0.0, 0, 0),
            noeud(1, 100.0, 0.0, 0.0, 2, 20),
            noeud(1, 300.0, 0.0, 0.0, 0, 0),
            noeud(1, 500.0, 0.0, 0.0, 0, 0),
            noeud(0, 1000.0, 1000.0, 0.0, 0, 0),
            noeud(0, 1100.0, 1000.0, 0.0, 0, 0),
            noeud(0, 1300.0, 1000.0, 0.0, 2, 20),
            noeud(0, 1500.0, 1000.0, 0.0, 0, 0),
            noeud(0, 1600.0, 1000.0, 0.0, 0, 0),
        ];
        let t = Trajet::generer(&n, Cinetique { vitesse: 30.0, acceleration: 1.0 }).expect("trajet");
        assert_eq!(t.cartes(), vec![0, 1]);
        // Aucune position ne tombe sur la mauvaise carte : la carte annoncee correspond a la position.
        for k in 0..(u64::from(t.duree_ms()) / 500) {
            let e = t.etat(k * 500);
            if e.carte == 0 {
                assert!(e.position.y > 500.0, "carte 0 : {e:?}");
            } else {
                assert!(e.position.y < 500.0, "carte 1 : {e:?}");
            }
        }
        assert!((0..t.duree_ms() as u64 / 500).any(|k| t.etat(k * 500).carte == 0));
        assert!((0..t.duree_ms() as u64 / 500).any(|k| t.etat(k * 500).carte == 1));
    }

    #[test]
    fn le_cap_suit_le_sens_de_la_marche() {
        let t = aller_retour();
        let q = t.cadres.iter().find(|c| c.arret).unwrap();
        let e = t.etat(u64::from(q.depart_ms) + 15_000);
        // Vers +x : la derivee pointe vers +x ; le cap est celui de la derivee plus un demi-tour (convention du serveur).
        assert!((e.orientation - PI).abs() < 0.05, "cap {}", e.orientation);
    }

    #[test]
    fn la_plateforme_interpole_et_reste_sur_le_dernier_point() {
        let a = AnimationPlateforme::depuis_noeuds(vec![(0, Vec3::ZERO), (1000, Vec3::new(0.0, 10.0, 0.0)), (2000, Vec3::new(0.0, 10.0, 8.0))]).unwrap();
        assert_eq!(a.duree_ms(), 2000);
        assert_eq!(a.decalage(500), Vec3::new(0.0, 5.0, 0.0));
        assert_eq!(a.decalage(1500), Vec3::new(0.0, 10.0, 4.0));
        assert_eq!(a.decalage(5000), Vec3::new(0.0, 10.0, 8.0), "au dela du dernier point : on y reste");
        assert!(AnimationPlateforme::depuis_noeuds(vec![]).is_none());
        // Le trajet tourne de son angle autour de la position de depart.
        let p = a.position(Vec3::new(100.0, 200.0, 5.0), std::f32::consts::FRAC_PI_2, 1000);
        assert!((p - Vec3::new(90.0, 200.0, 5.0)).length() < 1e-3, "{p:?}");
    }

    #[test]
    fn un_passager_garde_sa_place_sur_le_pont_quand_le_navire_tourne() {
        let navire: Pose = (Vec3::new(1000.0, -500.0, 10.0), 1.0);
        let local: Pose = (Vec3::new(4.0, -2.0, 3.0), 0.5);
        let monde = pose_monde(navire, local);
        let retour = pose_locale(navire, monde);
        assert!((retour.0 - local.0).length() < 1e-4 && (retour.1 - local.1).abs() < 1e-4, "{retour:?}");
        // Le navire avance : le passager suit, son decalage ne change pas.
        let navire2: Pose = (Vec3::new(1010.0, -500.0, 10.0), 1.2);
        let monde2 = pose_monde(navire2, local);
        assert!((pose_locale(navire2, monde2).0 - local.0).length() < 1e-4);
        assert!((monde2.0 - monde.0).length() > 1.0, "il a bouge dans le monde");
        // Cap 0 : le decalage s'ajoute tel quel.
        assert_eq!(pose_monde((Vec3::new(1.0, 2.0, 3.0), 0.0), (Vec3::new(10.0, 20.0, 30.0), 0.0)).0, Vec3::new(11.0, 22.0, 33.0));
    }
}
