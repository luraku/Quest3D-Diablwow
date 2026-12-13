//! TSK-1157 Q1 (proposition validee par l'utilisateur le 2026-11-30, « Ok pour les chiffres q1 et
//! q4 ») : les eclats et l'arbre des sorts, par heros (fiche `docs/conception/mode-survie.md` § 4).
//!
//! - Gains d'une partie (`eclats_de_partie`) : 1 par minute tenue, 5 par boss intermediaire, 15 pour le
//!   boss final, 25 a la premiere fin d'une zone sur le compte ; le total est multiplie par
//!   1 + 0,1 x (rang de la zone - 1) ; verses meme apres une defaite.
//! - Bonus de niveau (decision de l'utilisateur du 2026-11-30, « Donne un bonus », option du § 4.2) :
//!   +1 eclat par niveau du heros, ajoute aux gains de chaque partie terminee (victoire, defaite ou
//!   abandon), avant le multiplicateur de zone.
//! - Arbre (`Noeud`) : une branche de trois noeuds par sort du modele de classe (sort de depart, puis
//!   les sorts des cartes : quatre branches, cinq pour le mage), et une branche « Heros ». Les noeuds
//!   d'une branche s'achetent dans l'ordre ; pas de prerequis de niveau ; remboursement libre entre
//!   les parties ; pas d'arbre de compte.

use super::regles::ModeleDeClasse;

pub const ECLATS_PAR_MINUTE: u64 = 1;
pub const ECLATS_PAR_BOSS: u64 = 5;
pub const ECLATS_PAR_BOSS_FINAL: u64 = 15;
pub const ECLATS_DE_PREMIERE_FIN: u64 = 25;
/// TSK-1157 (« Donne un bonus », 2026-11-30) : eclats par niveau du heros, a chaque partie terminee.
pub const ECLATS_PAR_NIVEAU_DU_HEROS: u64 = 1;

/// Eclats d'une partie : `minutes` tenues (entieres), `boss` intermediaires vaincus, boss `final_`
/// vaincu, `premiere_fin` (la zone n'etait finie par aucun heros du compte), `rang` de la zone dans
/// la progression (`None` : partie sur place, sans zone, multiplicateur 1 et sans prime de premiere fin).
/// `niveau_du_heros` : bonus de niveau, 1 eclat par niveau (`ECLATS_PAR_NIVEAU_DU_HEROS`), ajoute avant
/// le multiplicateur. Le multiplicateur 1 + 0,1 x (rang - 1) est calcule en dixiemes, arrondi au plus
/// proche.
pub fn eclats_de_partie(temps_s: f32, boss: u32, final_: bool, premiere_fin: bool, rang: Option<u32>, niveau_du_heros: u32) -> u64 {
    let minutes = (temps_s.max(0.0) / 60.0).floor() as u64;
    let mut base = minutes * ECLATS_PAR_MINUTE + u64::from(boss) * ECLATS_PAR_BOSS + u64::from(niveau_du_heros) * ECLATS_PAR_NIVEAU_DU_HEROS;
    if final_ {
        base += ECLATS_PAR_BOSS_FINAL;
    }
    if premiere_fin && rang.is_some() {
        base += ECLATS_DE_PREMIERE_FIN;
    }
    let dixiemes = 9 + u64::from(rang.unwrap_or(1).max(1));
    (base * dixiemes + 5) / 10
}

/// Un noeud de l'arbre. `u8` : la branche du sort (0 le sort de depart, 1.. les sorts des cartes,
/// dans l'ordre du modele de classe).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Noeud {
    /// Degats du sort +10 %.
    Maitrise(u8),
    /// Le sort est connu des le depart, au rang 1 (sort de depart : rang 2 au depart).
    Eveil(u8),
    /// Rang maximal du sort 6 au lieu de 5.
    Apogee(u8),
    /// 4 cartes par niveau au lieu de 3.
    Choix,
    /// Une relance des cartes par partie.
    Relance,
    /// +5 % de vie maximale par branche de sort complete (au plus +20 %).
    SecondSouffle,
}

pub const BONUS_DE_MAITRISE: f32 = 0.10;
pub const VIE_PAR_BRANCHE_COMPLETE: f32 = 0.05;
pub const VIE_DU_SECOND_SOUFFLE_MAX: f32 = 0.20;

impl Noeud {
    /// Code court, celui de `.survie bonus <archetype> <code>` et du profil : `m0`, `e1`, `a2`, `h1`..`h3`.
    pub fn code(self) -> String {
        match self {
            Noeud::Maitrise(b) => format!("m{b}"),
            Noeud::Eveil(b) => format!("e{b}"),
            Noeud::Apogee(b) => format!("a{b}"),
            Noeud::Choix => "h1".into(),
            Noeud::Relance => "h2".into(),
            Noeud::SecondSouffle => "h3".into(),
        }
    }

    pub fn lire(t: &str) -> Option<Self> {
        let t = t.trim().to_ascii_lowercase();
        let (genre, reste) = t.split_at(t.len().min(1));
        Some(match (genre, reste) {
            ("h", "1") => Noeud::Choix,
            ("h", "2") => Noeud::Relance,
            ("h", "3") => Noeud::SecondSouffle,
            ("m", b) => Noeud::Maitrise(b.parse().ok()?),
            ("e", b) => Noeud::Eveil(b.parse().ok()?),
            ("a", b) => Noeud::Apogee(b.parse().ok()?),
            _ => return None,
        })
    }

    pub fn cout(self) -> u64 {
        match self {
            Noeud::Maitrise(_) => 15,
            Noeud::Eveil(_) => 40,
            Noeud::Apogee(_) => 90,
            Noeud::Choix => 60,
            Noeud::Relance => 80,
            Noeud::SecondSouffle => 120,
        }
    }

    /// Le noeud qui doit etre achete avant (ordre de la branche).
    pub fn prerequis(self) -> Option<Self> {
        match self {
            Noeud::Maitrise(_) | Noeud::Choix => None,
            Noeud::Eveil(b) => Some(Noeud::Maitrise(b)),
            Noeud::Apogee(b) => Some(Noeud::Eveil(b)),
            Noeud::Relance => Some(Noeud::Choix),
            Noeud::SecondSouffle => Some(Noeud::Relance),
        }
    }

    /// La branche du sort, `None` pour la branche « Heros ».
    pub fn branche(self) -> Option<u8> {
        match self {
            Noeud::Maitrise(b) | Noeud::Eveil(b) | Noeud::Apogee(b) => Some(b),
            _ => None,
        }
    }

    pub fn nom(self) -> &'static str {
        match self {
            Noeud::Maitrise(_) => "Maîtrise",
            Noeud::Eveil(_) => "Éveil",
            Noeud::Apogee(_) => "Apogée",
            Noeud::Choix => "Choix",
            Noeud::Relance => "Relance",
            Noeud::SecondSouffle => "Second souffle",
        }
    }

    pub fn effet(self) -> &'static str {
        match self {
            Noeud::Maitrise(_) => "+10 % de dégâts du sort",
            Noeud::Eveil(0) => "rang 2 dès le départ",
            Noeud::Eveil(_) => "sort connu dès le départ (rang 1)",
            Noeud::Apogee(_) => "rang maximal 6 au lieu de 5",
            Noeud::Choix => "4 cartes par niveau au lieu de 3",
            Noeud::Relance => "une relance des cartes par partie",
            Noeud::SecondSouffle => "+5 % de vie maximale par branche de sort complète (au plus +20 %)",
        }
    }
}

/// Sorts des branches d'un modele de classe : le sort de depart, puis ceux des cartes.
pub fn sorts_des_branches(m: &ModeleDeClasse) -> Vec<u32> {
    std::iter::once(m.sort_de_depart).chain(m.sorts.iter().copied()).collect()
}

/// Tous les noeuds d'un heros a `branches` branches de sort, dans l'ordre de l'affichage.
pub fn noeuds(branches: usize) -> Vec<Noeud> {
    let mut v: Vec<Noeud> = (0..branches as u8).flat_map(|b| [Noeud::Maitrise(b), Noeud::Eveil(b), Noeud::Apogee(b)]).collect();
    v.extend([Noeud::Choix, Noeud::Relance, Noeud::SecondSouffle]);
    v
}

/// Ce qu'un ensemble de noeuds achetes donne a la partie (lu par `Partie::appliquer_l_arbre`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EffetsDeLArbre {
    /// Sorts a +10 % de degats.
    pub maitrises: Vec<u32>,
    /// Sorts connus des le depart (le sort de depart : rang 2).
    pub eveils: Vec<u32>,
    /// Sorts au rang maximal 6.
    pub apogees: Vec<u32>,
    pub cartes_par_niveau: Option<usize>,
    pub relances: u32,
    /// Vie maximale en plus (fraction : 0,05 par branche complete, au plus 0,20).
    pub vie_en_plus: f32,
}

/// Les effets des noeuds `achetes` (codes du profil) pour le modele `m`.
pub fn effets(achetes: &std::collections::BTreeSet<String>, m: &ModeleDeClasse) -> EffetsDeLArbre {
    let sorts = sorts_des_branches(m);
    let a = |n: Noeud| achetes.contains(&n.code());
    let mut e = EffetsDeLArbre::default();
    let mut completes = 0u32;
    for (b, &sort) in sorts.iter().enumerate() {
        let b = b as u8;
        if a(Noeud::Maitrise(b)) {
            e.maitrises.push(sort);
        }
        if a(Noeud::Eveil(b)) {
            e.eveils.push(sort);
        }
        if a(Noeud::Apogee(b)) {
            e.apogees.push(sort);
        }
        if a(Noeud::Maitrise(b)) && a(Noeud::Eveil(b)) && a(Noeud::Apogee(b)) {
            completes += 1;
        }
    }
    if a(Noeud::Choix) {
        e.cartes_par_niveau = Some(4);
    }
    if a(Noeud::Relance) {
        e.relances = 1;
    }
    if a(Noeud::SecondSouffle) {
        e.vie_en_plus = (VIE_PAR_BRANCHE_COMPLETE * completes as f32).min(VIE_DU_SECOND_SOUFFLE_MAX);
    }
    e
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::survie::session::modele_de_classe;
    use std::collections::BTreeSet;

    /// Gains de la fiche : minute, boss, final, premiere fin ; defaite comprise.
    #[test]
    fn les_gains_d_eclats_suivent_la_fiche() {
        // Defaite a 8 min 40 en zone 1 avec un boss : 8 + 5.
        assert_eq!(eclats_de_partie(520.0, 1, false, false, Some(1), 0), 13);
        // Victoire en zone 1 (15 min, 4 boss, final) : 15 + 20 + 15 = 50 ; premiere fois : + 25.
        assert_eq!(eclats_de_partie(900.0, 4, true, false, Some(1), 0), 50);
        assert_eq!(eclats_de_partie(900.0, 4, true, true, Some(1), 0), 75);
        // Moins d'une minute, rien d'autre : 0.
        assert_eq!(eclats_de_partie(59.9, 0, false, false, Some(1), 0), 0);
    }

    /// Multiplicateur 1 + 0,1 x (rang - 1), arrondi au plus proche ; sans zone : x 1 et sans prime.
    #[test]
    fn le_rang_de_la_zone_multiplie_les_eclats() {
        assert_eq!(eclats_de_partie(900.0, 4, true, false, Some(10), 0), 95, "50 x 1,9");
        assert_eq!(eclats_de_partie(900.0, 4, true, false, Some(28), 0), 185, "50 x 3,7");
        assert_eq!(eclats_de_partie(300.0, 0, false, false, Some(2), 0), 6, "5 x 1,1 = 5,5 arrondi a 6");
        assert_eq!(eclats_de_partie(900.0, 4, true, true, None, 0), 50, "sans zone : ni multiplicateur ni prime");
        assert_eq!(eclats_de_partie(900.0, 4, true, true, Some(3), 0), 90, "75 x 1,2");
    }

    /// Bonus de niveau : +1 par niveau du heros, avant le multiplicateur, defaite comprise.
    #[test]
    fn le_niveau_du_heros_donne_un_bonus_avant_le_multiplicateur() {
        assert_eq!(eclats_de_partie(520.0, 1, false, false, Some(1), 4), 17, "defaite : 8 + 5 + 4");
        assert_eq!(eclats_de_partie(900.0, 4, true, false, Some(10), 10), 114, "(50 + 10) x 1,9");
        assert_eq!(eclats_de_partie(30.0, 0, false, false, None, 3), 3, "abandon sans zone : le bonus seul");
        assert_eq!(eclats_de_partie(30.0, 0, false, false, Some(31), 1), 4, "1 x 4,0");
    }

    #[test]
    fn les_noeuds_ont_les_couts_et_l_ordre_de_la_fiche() {
        let guerrier = noeuds(sorts_des_branches(&modele_de_classe(1)).len());
        let mage = noeuds(sorts_des_branches(&modele_de_classe(8)).len());
        assert_eq!(guerrier.len(), 4 * 3 + 3);
        assert_eq!(mage.len(), 5 * 3 + 3, "le mage a quatre sorts de cartes");
        let total = |v: &[Noeud]| v.iter().map(|n| n.cout()).sum::<u64>();
        assert_eq!(total(&guerrier), 4 * 145 + 260);
        assert_eq!(total(&mage), 5 * 145 + 260);
        assert_eq!([Noeud::Maitrise(2), Noeud::Eveil(2), Noeud::Apogee(2)].map(Noeud::cout), [15, 40, 90]);
        assert_eq!([Noeud::Choix, Noeud::Relance, Noeud::SecondSouffle].map(Noeud::cout), [60, 80, 120]);
        assert_eq!(Noeud::Apogee(1).prerequis(), Some(Noeud::Eveil(1)));
        assert_eq!(Noeud::Eveil(1).prerequis(), Some(Noeud::Maitrise(1)));
        assert_eq!(Noeud::SecondSouffle.prerequis(), Some(Noeud::Relance));
        assert_eq!(Noeud::Relance.prerequis(), Some(Noeud::Choix));
        for n in &mage {
            assert_eq!(Noeud::lire(&n.code()), Some(*n));
        }
        assert_eq!(Noeud::lire("x1"), None);
        assert_eq!(Noeud::lire("h4"), None);
    }

    /// Second souffle : +5 % par branche complete, plafonne a +20 % (le mage a cinq branches).
    #[test]
    fn les_effets_se_lisent_des_noeuds_achetes() {
        let mage = modele_de_classe(8);
        let mut achetes: BTreeSet<String> = BTreeSet::new();
        assert_eq!(effets(&achetes, &mage), EffetsDeLArbre::default());
        for b in 0..5u8 {
            for n in [Noeud::Maitrise(b), Noeud::Eveil(b), Noeud::Apogee(b)] {
                achetes.insert(n.code());
            }
        }
        achetes.insert(Noeud::SecondSouffle.code());
        let e = effets(&achetes, &mage);
        assert!((e.vie_en_plus - 0.20).abs() < 1e-6, "cinq branches completes : plafond 20 %");
        assert_eq!(e.maitrises, vec![133, 116, 2136, 120, 10]);
        achetes.remove(&Noeud::Apogee(4).code());
        achetes.remove(&Noeud::Apogee(3).code());
        assert!((effets(&achetes, &mage).vie_en_plus - 0.15).abs() < 1e-6, "trois branches completes");
        achetes.insert(Noeud::Choix.code());
        achetes.insert(Noeud::Relance.code());
        let e = effets(&achetes, &mage);
        assert_eq!((e.cartes_par_niveau, e.relances), (Some(4), 1));
    }
}
