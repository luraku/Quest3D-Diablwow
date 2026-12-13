//! TSK-619 -- les conversions que le client 3.3.5 calcule lui-meme pour la fiche de personnage, a
//! partir des tables `gt*` du client et des champs du serveur.
//!
//! - `gtChanceToMeleeCrit.dbc` / `gtChanceToMeleeCritBase.dbc` : critique gagne par point d'agilite,
//!   par classe et par niveau, et critique de base de la classe ;
//! - `gtChanceToSpellCrit.dbc` / `gtChanceToSpellCritBase.dbc` : idem pour l'intelligence ;
//! - `gtOCTClassCombatRatingScalar.dbc` : multiplicateur de cote par classe (les hybrides gagnent
//!   30 % de hate en plus a cote egale, par exemple).
//!
//! Les formules sont celles d'AzerothCore (`Player::GetMeleeCritFromAgility`,
//! `GetSpellCritFromIntellect`, `GetRatingMultiplier`, `UpdateAttackPowerAndDamage`), qui lit les
//! memes tables que le client et lui sert de reference independante.

use std::collections::HashMap;

/// Niveaux couverts par les tables par classe (comme `gtCombatRatings.dbc`).
pub const NIVEAUX: usize = 100;
/// Classes couvertes (1 guerrier ... 11 druide ; 10 n'existe pas en 3.3.5 mais a sa ligne).
pub const CLASSES: usize = 11;
/// Cotes par classe dans `gtOCTClassCombatRatingScalar.dbc`.
pub const COTES: u32 = 32;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TablesDeConversion {
    /// 11 classes x 100 niveaux, indexe `(classe - 1) * 100 + niveau - 1`.
    pub crit_melee: Vec<f32>,
    /// Une valeur par classe.
    pub crit_melee_base: Vec<f32>,
    pub crit_sort: Vec<f32>,
    pub crit_sort_base: Vec<f32>,
    /// Identifiant de ligne -> multiplicateur, identifiant = `(classe - 1) * 32 + cote` (cote comptee
    /// a partir de 1, comme le FrameXML : AC `GetRatingMultiplier` ecrit `cr + 1` sur une cote comptee
    /// a partir de 0).
    pub scalaires: HashMap<u32, f32>,
}

impl TablesDeConversion {
    fn par_classe(table: &[f32], classe: u8, niveau: u32) -> Option<f32> {
        if classe == 0 || classe as usize > CLASSES || niveau == 0 || table.len() != CLASSES * NIVEAUX {
            return None;
        }
        let niveau = (niveau as usize).min(NIVEAUX);
        table.get((classe as usize - 1) * NIVEAUX + niveau - 1).copied()
    }

    fn base(table: &[f32], classe: u8) -> Option<f32> {
        if classe == 0 || table.len() != CLASSES {
            return None;
        }
        table.get(classe as usize - 1).copied()
    }

    /// Critique en melee (en %) : base de la classe plus agilite x ratio du niveau.
    /// `None` : table absente ou classe/niveau hors table.
    pub fn critique_de_l_agilite(&self, classe: u8, niveau: u32, agilite: f32) -> Option<f32> {
        let ratio = Self::par_classe(&self.crit_melee, classe, niveau)?;
        let base = Self::base(&self.crit_melee_base, classe)?;
        Some((base + agilite * ratio) * 100.0)
    }

    /// Critique des sorts (en %) : base de la classe plus intelligence x ratio du niveau.
    pub fn critique_de_l_intelligence(&self, classe: u8, niveau: u32, intelligence: f32) -> Option<f32> {
        let ratio = Self::par_classe(&self.crit_sort, classe, niveau)?;
        let base = Self::base(&self.crit_sort_base, classe)?;
        Some((base + intelligence * ratio) * 100.0)
    }

    /// Multiplicateur de la cote `cote` (comptee a partir de 1) pour la classe ; 1 hors table, comme
    /// AC quand la ligne manque.
    pub fn scalaire(&self, classe: u8, cote: u32) -> f32 {
        if classe == 0 || cote == 0 || cote > COTES {
            return 1.0;
        }
        self.scalaires.get(&((classe as u32 - 1) * COTES + cote)).copied().unwrap_or(1.0)
    }
}

/// Formes du druide qui changent la puissance d'attaque (`SpellShapeshiftForm.dbc`).
pub const FORME_FELIN: u8 = 1;
pub const FORME_OURS: u8 = 5;
pub const FORME_OURS_REDOUTABLE: u8 = 8;
pub const FORME_SELENIEN: u8 = 31;

/// `GetAttackPowerForStat(index, valeur)` : puissance d'attaque de melee apportee par `valeur`
/// points de la caracteristique `index` (1 force, 2 agilite), pour la classe et la forme du joueur.
///
/// Coefficients d'AC `Player::UpdateAttackPowerAndDamage` (3.3.5) : guerrier, paladin, chevalier
/// de la mort `force x 2 - 20` ; voleur, chasseur, chaman `force + agilite - 20` ; mage, pretre,
/// demoniste `force - 10` ; druide `force x 2 - 20`, en felin `force x 2 + agilite - 20`. Les dix
/// premiers points de chaque caracteristique ne comptent pas (le `- 20` / `- 10`), sauf l'agilite du
/// felin qui compte entiere. Le terme de niveau (`niveau x 2`, `x 3`) ne vient d'aucune
/// caracteristique et n'est pas compte ici.
pub fn puissance_d_attaque_de_la_caracteristique(classe: u8, forme: u8, index: i32, valeur: f64) -> f64 {
    let (force, agilite, agilite_entiere) = match classe {
        1 | 2 | 6 => (2.0, 0.0, false),
        3 | 4 | 7 => (1.0, 1.0, false),
        5 | 8 | 9 => (1.0, 0.0, false),
        11 => match forme {
            FORME_FELIN => (2.0, 1.0, true),
            _ => (2.0, 0.0, false),
        },
        _ => (0.0, 0.0, false),
    };
    let utile = (valeur - 10.0).max(0.0);
    match index {
        1 => utile * force,
        2 if agilite_entiere => valeur.max(0.0) * agilite,
        2 => utile * agilite,
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tables() -> TablesDeConversion {
        // Table temoin : un chiffre different par classe et par niveau, pour qu'un decalage se voie.
        let mut crit_melee = vec![0.0; CLASSES * NIVEAUX];
        for c in 0..CLASSES {
            for n in 0..NIVEAUX {
                crit_melee[c * NIVEAUX + n] = (c as f32 + 1.0) * 0.0001 + n as f32 * 0.000001;
            }
        }
        let mut t = TablesDeConversion {
            crit_melee: crit_melee.clone(),
            crit_melee_base: (0..CLASSES).map(|c| c as f32 * 0.01).collect(),
            crit_sort: crit_melee,
            crit_sort_base: (0..CLASSES).map(|c| c as f32 * 0.001).collect(),
            ..Default::default()
        };
        // Chaman (7), hate de melee (cote 18) : 1,3 ; id = 6 * 32 + 18.
        t.scalaires.insert(6 * 32 + 18, 1.3);
        t
    }

    #[test]
    fn la_critique_lit_la_ligne_de_la_classe_et_du_niveau() {
        let t = tables();
        // Voleur (4), niveau 80 : ratio = 4e-4 + 79e-6 ; base = 0,03.
        let attendu = (0.03 + 100.0 * (0.0004 + 0.000079)) * 100.0;
        let obtenu = t.critique_de_l_agilite(4, 80, 100.0).unwrap();
        assert!((obtenu - attendu).abs() < 1e-3, "{obtenu} contre {attendu}");
        // Au-dela de 100, la derniere ligne.
        assert_eq!(t.critique_de_l_agilite(4, 120, 1.0), t.critique_de_l_agilite(4, 100, 1.0));
        let sort = t.critique_de_l_intelligence(8, 1, 0.0).unwrap();
        assert!((sort - 0.7).abs() < 1e-4, "base du mage seule : {sort}");
    }

    #[test]
    fn hors_table_rien_n_est_invente() {
        let t = tables();
        assert_eq!(t.critique_de_l_agilite(0, 80, 10.0), None);
        assert_eq!(t.critique_de_l_agilite(12, 80, 10.0), None);
        assert_eq!(t.critique_de_l_agilite(4, 0, 10.0), None);
        assert_eq!(TablesDeConversion::default().critique_de_l_intelligence(8, 80, 10.0), None);
    }

    #[test]
    fn le_scalaire_de_classe_vise_la_bonne_ligne() {
        let t = tables();
        assert_eq!(t.scalaire(7, 18), 1.3);
        assert_eq!(t.scalaire(7, 17), 1.0, "voisine");
        assert_eq!(t.scalaire(8, 18), 1.0, "autre classe");
        assert_eq!(t.scalaire(7, 0), 1.0);
    }

    #[test]
    fn puissance_d_attaque_par_classe_et_forme() {
        // Guerrier : (force - 10) x 2, l'agilite ne donne rien.
        assert_eq!(puissance_d_attaque_de_la_caracteristique(1, 0, 1, 110.0), 200.0);
        assert_eq!(puissance_d_attaque_de_la_caracteristique(1, 0, 2, 110.0), 0.0);
        // Voleur : un pour un, au-dela de 10.
        assert_eq!(puissance_d_attaque_de_la_caracteristique(4, 0, 2, 110.0), 100.0);
        // Mage : force - 10.
        assert_eq!(puissance_d_attaque_de_la_caracteristique(8, 0, 1, 30.0), 20.0);
        // Druide : l'agilite ne compte qu'en felin, et entiere.
        assert_eq!(puissance_d_attaque_de_la_caracteristique(11, 0, 2, 100.0), 0.0);
        assert_eq!(puissance_d_attaque_de_la_caracteristique(11, FORME_OURS, 2, 100.0), 0.0);
        assert_eq!(puissance_d_attaque_de_la_caracteristique(11, FORME_FELIN, 2, 100.0), 100.0);
        assert_eq!(puissance_d_attaque_de_la_caracteristique(11, FORME_FELIN, 1, 60.0), 100.0);
        // Moins de dix points : rien, jamais negatif.
        assert_eq!(puissance_d_attaque_de_la_caracteristique(1, 0, 1, 5.0), 0.0);
    }
}
