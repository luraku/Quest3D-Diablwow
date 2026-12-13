//! TSK-1044 : regles chiffrees du mode survie (fiche `docs/conception/mode-survie.md`, § 3 et 4).
//! Toutes les valeurs sont des points de depart a equilibrer ; aucune ne vient d'un autre jeu.

use serde::{Deserialize, Serialize};

/// Generateur deterministe (xorshift64*) : une graine donne toujours la meme partie, ce qui
/// rend les tests et les rejeux reproductibles.
#[derive(Debug, Clone)]
pub struct Alea(u64);

impl Alea {
    pub fn new(graine: u64) -> Self {
        Self(graine.max(1))
    }
    pub fn suivant(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    /// Reel dans [0, 1).
    pub fn reel(&mut self) -> f32 {
        (self.suivant() >> 40) as f32 / (1u64 << 24) as f32
    }
    /// Entier dans [0, n).
    pub fn sous(&mut self, n: usize) -> usize {
        if n == 0 { 0 } else { (self.suivant() % n as u64) as usize }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Regles {
    pub duree_s: f32,
    pub rayon_aire: f32,
    pub niveau_max: u32,
    pub rayon_ramassage: f32,
    pub vivants_max: usize,
    pub intervalle_base_s: f32,
    pub acceleration_par_minute: f32,
    pub vie_ennemi_par_minute: f32,
    pub degats_ennemi_par_minute: f32,
    pub multiplicateur_par_palier: f32,
    pub critique_base: f32,
    pub multiplicateur_critique: f32,
    pub vie_par_niveau: f32,
    pub degats_par_niveau: f32,
    pub reduction_max: f32,
    pub emplacements_de_sort: usize,
    pub rang_max: u32,
    pub cartes_par_niveau: usize,
}

impl Default for Regles {
    fn default() -> Self {
        Self {
            duree_s: 900.0,
            rayon_aire: 90.0,
            niveau_max: 60,
            rayon_ramassage: 8.0,
            vivants_max: 180,
            intervalle_base_s: 1.5,
            acceleration_par_minute: 0.25,
            vie_ennemi_par_minute: 0.12,
            degats_ennemi_par_minute: 0.08,
            // TSK-1157 Q3 : le palier est le rang de la zone ; TSK-1427 : 28 zones (donjons et raids
            // intercales), 1,10 par rang donne ×13 a la derniere, comme 1,15 sur les 20 zones d'avant (×14) ;
            // 31 zones depuis l'ajout d'Uldaman, de Stratholme et d'Onyxia : ×17,4 au rang 31.
            // (1,35 visait 9 paliers et donnerait ×300.)
            multiplicateur_par_palier: 1.10,
            critique_base: 0.05,
            multiplicateur_critique: 2.0,
            vie_par_niveau: 8.0,
            degats_par_niveau: 0.03,
            reduction_max: 0.55,
            emplacements_de_sort: 6,
            rang_max: 5,
            cartes_par_niveau: 3,
        }
    }
}

impl Regles {
    /// Experience pour passer du niveau `niveau` (1 = depart) au suivant : 6 + 3n + n²/2.
    pub fn xp_pour_suivant(&self, niveau: u32) -> u32 {
        let n = niveau.saturating_sub(1) as f32;
        (6.0 + 3.0 * n + n * n / 2.0).round() as u32
    }
    /// Secondes entre deux apparitions a la minute `m` de partie.
    pub fn intervalle_d_apparition(&self, t_s: f32) -> f32 {
        self.intervalle_base_s / (1.0 + self.acceleration_par_minute * t_s / 60.0)
    }
    /// Multiplicateurs (vie, degats) d'un ennemi apparu a `t_s`, sur un lieu de `palier`.
    pub fn puissance_ennemie(&self, t_s: f32, palier: u32) -> (f32, f32) {
        let m = t_s / 60.0;
        let p = self.multiplicateur_par_palier.powi(palier.saturating_sub(1) as i32);
        ((1.0 + self.vie_ennemi_par_minute * m) * p, (1.0 + self.degats_ennemi_par_minute * m) * p)
    }
}

/// Role d'une classe, qui fixe la vie de base du modele.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    Tank,
    Melee,
    Distance,
    Soigneur,
}

/// Armure portee par la classe, qui fixe la reduction des degats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Armure {
    Plaques,
    Mailles,
    Cuir,
    Tissu,
}

/// Modele de classe jouable (le heros est un modele, pas le personnage du joueur).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModeleDeClasse {
    /// `ChrClasses.dbc` (1 guerrier ... 11 druide).
    pub classe: u32,
    pub role: Role,
    pub armure: Armure,
    /// Sort de depart (Spell.dbc), lance automatiquement.
    pub sort_de_depart: u32,
    /// Sorts de la classe que les cartes peuvent apprendre.
    pub sorts: Vec<u32>,
    /// Portee de l'attaque (m) ; une classe de melee frappe au contact.
    pub portee: f32,
}

impl ModeleDeClasse {
    pub fn vie_de_base(&self) -> f32 {
        match self.role {
            Role::Tank => 260.0,
            Role::Melee => 220.0,
            Role::Distance => 190.0,
            Role::Soigneur => 200.0,
        }
    }
    pub fn reduction(&self, regles: &Regles) -> f32 {
        let r: f32 = match self.armure {
            Armure::Plaques => 0.20,
            Armure::Mailles => 0.15,
            Armure::Cuir => 0.12,
            Armure::Tissu => 0.06,
        };
        r.min(regles.reduction_max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_courbe_d_experience_monte_et_commence_a_six() {
        let r = Regles::default();
        assert_eq!(r.xp_pour_suivant(1), 6);
        assert_eq!(r.xp_pour_suivant(2), 10); // 6 + 3 + 0,5 arrondi
        assert_eq!(r.xp_pour_suivant(11), 86); // 6 + 30 + 50
        assert!((1..60).all(|n| r.xp_pour_suivant(n + 1) > r.xp_pour_suivant(n)));
    }

    #[test]
    fn la_cadence_et_la_puissance_croissent_avec_le_temps_et_le_palier() {
        let r = Regles::default();
        assert!((r.intervalle_d_apparition(0.0) - 1.5).abs() < 1e-6);
        assert!((r.intervalle_d_apparition(240.0) - 0.75).abs() < 1e-6, "deux fois plus vite a 4 min");
        let (v0, d0) = r.puissance_ennemie(0.0, 1);
        assert_eq!((v0, d0), (1.0, 1.0));
        let (v10, _) = r.puissance_ennemie(600.0, 1);
        assert!((v10 - 2.2).abs() < 1e-5);
        let (v_p3, _) = r.puissance_ennemie(0.0, 3);
        assert!((v_p3 - 1.10 * 1.10).abs() < 1e-5);
    }

    #[test]
    fn l_alea_est_deterministe_et_borne() {
        let (mut a, mut b) = (Alea::new(42), Alea::new(42));
        for _ in 0..1000 {
            let x = a.reel();
            assert_eq!(x, b.reel());
            assert!((0.0..1.0).contains(&x));
            assert!(a.sous(7) < 7);
            b.sous(7);
        }
    }
}
