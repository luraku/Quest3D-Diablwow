//! TSK-1427 suite, decision de l'utilisateur du 2026-11-30 (« Oui contourner ») : les ennemis d'une
//! partie en instance contournent les murs au lieu de charger en ligne droite.
//!
//! La grille est l'aire praticable deja calculee par `Sol::aire_de_jeu` (pas de 3 m, sol des WMO,
//! atteinte a pied depuis le depart) : une cellule par point, et un lien entre deux cellules voisines
//! (quatre directions) quand on passe de l'une a l'autre sans traverser de triangle ni monter de plus
//! d'une marche. Tous les ennemis poursuivent la meme cible (le heros) : au lieu d'un A* par ennemi,
//! un seul parcours en largeur depuis la cellule du heros donne la distance de chaque cellule a la cible
//! (`Champ`), donc le plus court chemin de chaque ennemi d'un coup (meme resultat qu'un A* a cout
//! uniforme, pour tous les ennemis a la fois). Le chemin suivi est ensuite lisse (`ligne_libre` : on
//! saute les points intermediaires tant que le segment ne passe que par des cellules liees).
//!
//! Budget : le champ n'est refait que si le heros change de cellule, au plus toutes les
//! `RECALCUL_DU_CHAMP_S`, et coute au plus une visite par cellule (12 000 au plus) ; un pas ne
//! recalcule qu'au plus `TRAJETS_PAR_PAS` chemins d'ennemis, les autres gardent le leur jusqu'au pas
//! suivant. Sans chemin (ennemi hors de la grille ou cellule sans lien vers la cible), l'ennemi reste
//! sur place : il ne traverse jamais un mur.

use std::collections::{HashMap, VecDeque};

use super::partie::Point;

type Cellule = (i32, i32);

/// Le champ n'est pas recalcule plus souvent (secondes).
pub const RECALCUL_DU_CHAMP_S: f32 = 0.5;
/// Chemins d'ennemis recalcules au plus par pas de simulation.
pub const TRAJETS_PAR_PAS: usize = 16;

const DIRECTIONS: [Cellule; 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];

fn bit(d: Cellule) -> u8 {
    match d {
        (1, 0) => 1,
        (-1, 0) => 2,
        (0, 1) => 4,
        _ => 8,
    }
}

/// La grille praticable d'une instance : cellules (hauteur du sol) et liens entre voisines.
#[derive(Clone, Default)]
pub struct Grille {
    pub origine: Point,
    pub pas: f32,
    hauteurs: HashMap<Cellule, f32>,
    /// Directions franchissables depuis chaque cellule (bits de `DIRECTIONS`).
    liens: HashMap<Cellule, u8>,
    /// Collision des WMO de l'instance : une ligne droite qui saute des cellules (lissage, charge
    /// directe) doit aussi ne traverser aucun triangle, a 1 m au-dessus du sol (un coin de pilier peut
    /// mordre sur un segment qui ne passe que par des cellules liees).
    murs: Option<std::sync::Arc<crate::sol_wmo::Collision>>,
}

impl std::fmt::Debug for Grille {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Grille").field("origine", &self.origine).field("pas", &self.pas).field("cellules", &self.hauteurs.len()).field("murs", &self.murs.is_some()).finish()
    }
}

impl Grille {
    pub fn nouvelle(origine: Point, pas: f32) -> Self {
        Self { origine, pas, hauteurs: HashMap::new(), liens: HashMap::new(), murs: None }
    }

    /// La collision des WMO, verifiee par `ligne_libre` en plus des liens.
    pub fn avec_les_murs(mut self, murs: std::sync::Arc<crate::sol_wmo::Collision>) -> Self {
        self.murs = Some(murs);
        self
    }

    pub fn ajouter(&mut self, c: Cellule, hauteur: f32) {
        self.hauteurs.insert(c, hauteur);
    }

    /// Lien dans les deux sens entre deux cellules voisines (ignore s'il ne sont pas voisines).
    pub fn lier(&mut self, a: Cellule, b: Cellule) {
        let d = (b.0 - a.0, b.1 - a.1);
        if !DIRECTIONS.contains(&d) {
            return;
        }
        *self.liens.entry(a).or_default() |= bit(d);
        *self.liens.entry(b).or_default() |= bit((-d.0, -d.1));
    }

    pub fn len(&self) -> usize {
        self.hauteurs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.hauteurs.is_empty()
    }

    fn lie(&self, a: Cellule, d: Cellule) -> bool {
        self.liens.get(&a).is_some_and(|l| l & bit(d) != 0)
    }

    pub fn centre(&self, c: Cellule) -> Point {
        (self.origine.0 + c.0 as f32 * self.pas, self.origine.1 + c.1 as f32 * self.pas)
    }

    pub fn hauteur(&self, c: Cellule) -> Option<f32> {
        self.hauteurs.get(&c).copied()
    }

    fn arrondi(&self, p: Point) -> Cellule {
        (((p.0 - self.origine.0) / self.pas).round() as i32, ((p.1 - self.origine.1) / self.pas).round() as i32)
    }

    /// La cellule de `p` : celle sous lui, sinon la plus proche a moins de deux pas.
    pub fn cellule(&self, p: Point) -> Option<Cellule> {
        let c = self.arrondi(p);
        if self.hauteurs.contains_key(&c) {
            return Some(c);
        }
        let mut meilleure: Option<(f32, Cellule)> = None;
        for di in -2..=2 {
            for dj in -2..=2 {
                let n = (c.0 + di, c.1 + dj);
                if self.hauteurs.contains_key(&n) {
                    let q = self.centre(n);
                    let d = (q.0 - p.0).hypot(q.1 - p.1);
                    if meilleure.is_none_or(|(m, _)| d < m) {
                        meilleure = Some((d, n));
                    }
                }
            }
        }
        meilleure.map(|(_, n)| n)
    }

    /// La cellule de la grille la plus proche de `p`, ou qu'il soit (cible hors de l'aire).
    pub fn cellule_la_plus_proche(&self, p: Point) -> Option<Cellule> {
        self.cellule(p).or_else(|| {
            self.hauteurs.keys().copied().min_by(|a, b| {
                let (qa, qb) = (self.centre(*a), self.centre(*b));
                (qa.0 - p.0).hypot(qa.1 - p.1).total_cmp(&(qb.0 - p.0).hypot(qb.1 - p.1))
            })
        })
    }

    /// Le segment `a`-`b` ne passe que par des cellules de la grille, chacune liee a la suivante (en
    /// diagonale, par l'un des deux coins), et (avec les murs) ne traverse aucun triangle a 0,75 m ni a
    /// 1,25 m au-dessus du sol de ses extremites : on le parcourt a pied sans traverser de mur.
    pub fn ligne_libre(&self, a: Point, b: Point) -> bool {
        let (Some(debut), Some(fin)) = (self.cellule(a), self.cellule(b)) else { return false };
        if !self.ligne_liee(a, b, debut, fin) {
            return false;
        }
        match (&self.murs, self.hauteur(debut), self.hauteur(fin)) {
            // Deux hauteurs (0,75 et 1,25 m) : une marge pour les hauteurs arrondies au quart de metre du
            // `SMSG_MONSTER_MOVE`, et une bosse du sol entre les deux extremites.
            (Some(m), Some(ha), Some(hb)) => [0.75, 1.25].iter().all(|dz| !m.coupe([a.0, a.1, ha + dz], [b.0, b.1, hb + dz])),
            _ => true,
        }
    }

    fn ligne_liee(&self, a: Point, b: Point, debut: Cellule, fin: Cellule) -> bool {
        let mut c = debut;
        let longueur = (b.0 - a.0).hypot(b.1 - a.1);
        let n = (longueur / (self.pas * 0.25)).ceil().max(1.0) as usize;
        for k in 1..=n {
            let t = k as f32 / n as f32;
            let q = self.arrondi((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
            if q == c {
                continue;
            }
            let d = (q.0 - c.0, q.1 - c.1);
            let passe = match (d.0.abs(), d.1.abs()) {
                (1, 0) | (0, 1) => self.lie(c, d),
                // Diagonale : par l'un des deux coins.
                (1, 1) => (self.lie(c, (d.0, 0)) && self.lie((c.0 + d.0, c.1), (0, d.1))) || (self.lie(c, (0, d.1)) && self.lie((c.0, c.1 + d.1), (d.0, 0))),
                _ => false,
            };
            if !passe {
                return false;
            }
            c = q;
        }
        c == fin || self.lie_ou_meme(c, fin)
    }

    fn lie_ou_meme(&self, a: Cellule, b: Cellule) -> bool {
        a == b || DIRECTIONS.iter().any(|d| (a.0 + d.0, a.1 + d.1) == b && self.lie(a, *d))
    }

    /// Distances (en cellules) de toute cellule a `cible`, par un parcours en largeur sur les liens.
    pub fn champ(&self, cible: Cellule) -> Champ {
        let mut distances = HashMap::with_capacity(self.hauteurs.len());
        if !self.hauteurs.contains_key(&cible) {
            return Champ { cible, distances };
        }
        distances.insert(cible, 0u32);
        let mut file = VecDeque::from([cible]);
        while let Some(c) = file.pop_front() {
            let dc = distances[&c];
            for d in DIRECTIONS {
                let n = (c.0 + d.0, c.1 + d.1);
                if self.lie(c, d) && !distances.contains_key(&n) {
                    distances.insert(n, dc + 1);
                    file.push_back(n);
                }
            }
        }
        Champ { cible, distances }
    }

    /// Le plus court chemin de `de` vers la cible du champ, en centres de cellules (sans `de`), puis
    /// lisse. `None` si `de` est hors de la grille ou n'a aucun lien vers la cible.
    pub fn chemin(&self, champ: &Champ, de: Point) -> Option<Vec<Point>> {
        let mut c = self.cellule(de)?;
        let mut dc = *champ.distances.get(&c)?;
        let mut cellules = vec![c];
        while dc > 0 {
            let (n, dn) = DIRECTIONS.iter().filter(|d| self.lie(c, **d)).map(|d| (c.0 + d.0, c.1 + d.1)).filter_map(|n| champ.distances.get(&n).map(|dn| (n, *dn))).min_by_key(|(_, dn)| *dn)?;
            if dn >= dc {
                return None;
            }
            c = n;
            dc = dn;
            cellules.push(c);
        }
        let points: Vec<Point> = cellules.iter().map(|c| self.centre(*c)).collect();
        Some(self.lisser(de, &points))
    }

    /// Retire les points intermediaires que l'on peut sauter en ligne droite (« string pulling »).
    fn lisser(&self, de: Point, points: &[Point]) -> Vec<Point> {
        let mut sortie = Vec::new();
        let mut depuis = de;
        let mut i = 0;
        while i < points.len() {
            // Le point le plus loin atteignable en ligne droite depuis `depuis`.
            let mut j = i;
            for k in (i..points.len()).rev() {
                if self.ligne_libre(depuis, points[k]) {
                    j = k;
                    break;
                }
            }
            sortie.push(points[j]);
            depuis = points[j];
            i = j + 1;
        }
        sortie
    }
}

/// Distances de chaque cellule a la cellule cible (`Grille::champ`).
#[derive(Debug, Clone, Default)]
pub struct Champ {
    pub cible: Cellule,
    distances: HashMap<Cellule, u32>,
}

impl Champ {
    pub fn atteint(&self, c: Cellule) -> bool {
        self.distances.contains_key(&c)
    }
}

/// La navigation d'une partie : la grille, le champ vers le heros et son age.
#[derive(Debug, Clone, Default)]
pub struct Navigation {
    pub grille: Grille,
    pub champ: Option<Champ>,
    /// Version du champ : un ennemi dont le chemin vient d'un champ plus ancien le recalcule.
    pub version: u32,
    pub depuis_le_calcul: f32,
}

impl Navigation {
    pub fn nouvelle(grille: Grille) -> Self {
        Self { grille, champ: None, version: 0, depuis_le_calcul: f32::INFINITY }
    }

    /// Refait le champ si le heros a change de cellule et que le dernier calcul date d'au moins
    /// `RECALCUL_DU_CHAMP_S`. Rend vrai s'il a ete refait.
    pub fn suivre(&mut self, heros: Point, dt: f32) -> bool {
        self.depuis_le_calcul += dt;
        let Some(cible) = self.grille.cellule_la_plus_proche(heros) else { return false };
        if self.champ.as_ref().is_some_and(|c| c.cible == cible) || self.depuis_le_calcul < RECALCUL_DU_CHAMP_S {
            return false;
        }
        self.champ = Some(self.grille.champ(cible));
        self.version = self.version.wrapping_add(1);
        self.depuis_le_calcul = 0.0;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Grille de `l` x `h` cellules (pas de 3 m), toutes liees, sauf les cellules de `mur`.
    fn grille(l: i32, h: i32, mur: &[Cellule]) -> Grille {
        let mut g = Grille::nouvelle((0.0, 0.0), 3.0);
        for i in 0..l {
            for j in 0..h {
                if !mur.contains(&(i, j)) {
                    g.ajouter((i, j), 0.0);
                }
            }
        }
        for i in 0..l {
            for j in 0..h {
                for d in [(1, 0), (0, 1)] {
                    let (a, b) = ((i, j), (i + d.0, j + d.1));
                    if g.hauteurs.contains_key(&a) && g.hauteurs.contains_key(&b) {
                        g.lier(a, b);
                    }
                }
            }
        }
        g
    }

    /// Mur vertical en x = 5 (cellules (5, 0) a (5, 8)), ouvert seulement en haut (j = 9).
    fn mur() -> Vec<Cellule> {
        (0..9).map(|j| (5, j)).collect()
    }

    /// Le chemin passe autour du mur : aucun de ses segments ne traverse une cellule du mur, et il
    /// passe par l'ouverture.
    #[test]
    fn le_chemin_contourne_un_mur() {
        let g = grille(11, 10, &mur());
        let champ = g.champ((9, 0));
        let de = g.centre((1, 0));
        let chemin = g.chemin(&champ, de).expect("un chemin");
        assert_eq!(*chemin.last().unwrap(), g.centre((9, 0)));
        assert!(chemin.iter().any(|p| (p.1 / 3.0).round() as i32 == 9), "par l'ouverture : {chemin:?}");
        let mut depuis = de;
        for p in &chemin {
            assert!(g.ligne_libre(depuis, *p), "{depuis:?} -> {p:?}");
            for k in 0..=20 {
                let t = k as f32 / 20.0;
                let q = g.arrondi((depuis.0 + (p.0 - depuis.0) * t, depuis.1 + (p.1 - depuis.1) * t));
                assert!(!mur().contains(&q), "segment {depuis:?} -> {p:?} dans le mur en {q:?}");
            }
            depuis = *p;
        }
        // Lisse : bien moins de points que de cellules parcourues (8 + 9 + 8 + 9).
        assert!(chemin.len() <= 4, "{chemin:?}");
        assert!(!g.ligne_libre(g.centre((1, 0)), g.centre((9, 0))), "la ligne droite traverse le mur");
    }

    /// Deux salles sans lien : aucun chemin (l'ennemi restera sur place) ; hors de la grille non plus.
    #[test]
    fn pas_de_chemin_entre_deux_salles_fermees() {
        let mur_plein: Vec<Cellule> = (0..10).map(|j| (5, j)).collect();
        let g = grille(11, 10, &mur_plein);
        let champ = g.champ((9, 0));
        assert!(g.chemin(&champ, g.centre((1, 0))).is_none());
        assert!(g.chemin(&champ, (500.0, 500.0)).is_none(), "hors de la grille");
        assert!(g.chemin(&champ, g.centre((8, 4))).is_some());
        assert!(!champ.atteint((1, 0)));
    }

    /// Le champ ne se refait que si le heros change de cellule, et pas plus souvent que la periode.
    #[test]
    fn le_champ_suit_le_heros_avec_retenue() {
        let mut n = Navigation::nouvelle(grille(10, 10, &[]));
        assert!(n.suivre((3.0, 3.0), 0.1), "premier calcul");
        assert!(!n.suivre((9.0, 9.0), 0.1), "trop tot");
        assert!(n.suivre((9.0, 9.0), 0.5));
        assert!(!n.suivre((9.5, 9.2), 1.0), "meme cellule");
        assert_eq!(n.version, 2);
        // Heros hors de l'aire : la cellule la plus proche.
        assert!(n.suivre((100.0, 3.0), 1.0));
        assert_eq!(n.champ.as_ref().unwrap().cible, (9, 1));
    }
}
