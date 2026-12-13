//! TSK-839 -- Descriptions de sorts : les jetons de `Spell.dbc` (`$s1`, `$d`, `$o1`, `$a1`, `$t1`, `$x1`,
//! `$h`, `$u`, `$n`, `$75593s1`, `${$m1*$d/3}`, `$l singulier:pluriel;`, `$g il:elle;`) remplaces par les valeurs
//! du sort, comme le fait le client d'origine.
//!
//! Les valeurs viennent de la table 3.3.5a (234 colonnes) ; les decalages ont ete releves sur des sorts connus
//! (Chain Lightning : de 27, base 190, chaine 3 ; Ferocious Inspiration : rayon 12 = 100 m ; Serpent Sting :
//! periode 3000). Ce qui depend de la puissance du joueur (`$AP`, `$RAP`, `$SP`...) n'est pas calcule : le
//! jeton, ou l'expression entiere, reste tel quel plutot qu'un nombre invente.

use std::collections::HashMap;

/// Ce qu'une description peut demander a un sort, par effet (1 a 3).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EffetsDuSort {
    /// `EffectBasePoints` (le DBC garde la valeur moins un : l'affichage ajoute un).
    pub base: [i32; 3],
    /// `EffectDieSides` : au-dela de 1, la valeur est une plage (`base+1` a `base+des`).
    pub des: [i32; 3],
    /// `EffectAmplitude` : periode des effets periodiques, en millisecondes.
    pub periode_ms: [u32; 3],
    /// Rayon en metres (`SpellRadius.dbc`), 0 sans rayon.
    pub rayon: [f32; 3],
    /// `EffectChainTarget`.
    pub chaines: [u32; 3],
    /// Duree en millisecondes (`SpellDuration.dbc`), 0 sans duree, -1 jusqu'a annulation.
    pub duree_ms: i64,
    pub chance_de_declenchement: u32,
    pub charges: u32,
    pub pile_max: u32,
}

/// TSK-513 : `SpellModOp` (AC `SpellDefines.h`) qui changent ce qu'une description affiche.
pub const SPELLMOD_DUREE: u8 = 1;
pub const SPELLMOD_EFFET1: u8 = 3;
pub const SPELLMOD_TOUS_LES_EFFETS: u8 = 8;
pub const SPELLMOD_EFFET2: u8 = 12;
pub const SPELLMOD_EFFET3: u8 = 23;

impl EffetsDuSort {
    /// TSK-513 : les effets apres modificateurs de talents, comme `Player::ApplySpellMod` :
    /// `(valeur + plat) x (1 + pourcentage / 100)`, tronque. `modif(op)` rend (plat, pourcentage) du
    /// sort pour l'operation. Points de base : `SPELLMOD_ALL_EFFECTS` puis `SPELLMOD_EFFECTn`, chacun
    /// applique a la valeur affichee (base + 1) et au maximum d'une plage ; duree : `SPELLMOD_DURATION`.
    /// `SPELLMOD_DAMAGE` n'est pas applique : le serveur l'ajoute au calcul des degats
    /// (`SpellDamageBonusDone`), pas aux points de base que la description cite.
    pub fn avec_modificateurs(&self, modif: impl Fn(u8) -> (i32, i32)) -> EffetsDuSort {
        let appliquer = |v: f64, (plat, pct): (i32, i32)| -> f64 {
            ((v + f64::from(plat)) as f32 * (1.0f32 + pct as f32 / 100.0).max(0.0)) as i64 as f64
        };
        let mut e = self.clone();
        let tous = modif(SPELLMOD_TOUS_LES_EFFETS);
        for (i, op) in [SPELLMOD_EFFET1, SPELLMOD_EFFET2, SPELLMOD_EFFET3].into_iter().enumerate() {
            let propre = modif(op);
            if tous == (0, 0) && propre == (0, 0) {
                continue;
            }
            let minimum = f64::from(self.base[i]) + 1.0;
            let maximum = f64::from(self.base[i]) + f64::from(self.des[i].max(1));
            let (min2, max2) = (appliquer(appliquer(minimum, tous), propre), appliquer(appliquer(maximum, tous), propre));
            e.base[i] = min2 as i32 - 1;
            e.des[i] = if self.des[i] > 1 { (max2 - min2) as i32 + 1 } else { self.des[i] };
        }
        let duree = modif(SPELLMOD_DUREE);
        if self.duree_ms > 0 && duree != (0, 0) {
            e.duree_ms = appliquer(self.duree_ms as f64, duree).max(0.0) as i64;
        }
        e
    }
}

/// Decalages de `Spell.dbc` 3.3.5a (234 colonnes).
pub mod colonnes {
    pub const CHANCE: usize = 35;
    pub const CHARGES: usize = 36;
    pub const DUREE: usize = 40;
    pub const PILE: usize = 49;
    pub const DES: usize = 74;
    pub const BASE: usize = 80;
    pub const RAYON: usize = 92;
    pub const PERIODE: usize = 98;
    pub const CHAINE: usize = 104;
}

fn nombre(v: f64) -> String {
    if (v - v.round()).abs() < 1e-9 {
        format!("{}", v.round() as i64)
    } else {
        format!("{v:.1}")
    }
}

fn duree(ms: i64) -> String {
    match ms {
        m if m < 0 => "until cancelled".to_string(),
        m if m < 60_000 => format!("{} sec", nombre(m as f64 / 1000.0)),
        m if m < 3_600_000 => format!("{} min", nombre(m as f64 / 60_000.0)),
        m => format!("{} hour", nombre(m as f64 / 3_600_000.0)),
    }
}

/// Valeur numerique d'un jeton `s/m/o/t/a/x/d/h/u/n` (`None` : inconnu ou non calculable).
fn valeur(lettre: char, effet: usize, sort: &EffetsDuSort) -> Option<f64> {
    let i = effet.checked_sub(1).filter(|i| *i < 3).unwrap_or(0);
    let minimum = f64::from(sort.base[i].saturating_add(1)).abs();
    Some(match lettre.to_ascii_lowercase() {
        's' | 'm' => minimum,
        'o' => {
            let ticks = if sort.periode_ms[i] > 0 && sort.duree_ms > 0 { sort.duree_ms as f64 / f64::from(sort.periode_ms[i]) } else { 1.0 };
            minimum * ticks
        }
        't' => f64::from(sort.periode_ms[i]) / 1000.0,
        'a' => f64::from(sort.rayon[i]),
        'x' => f64::from(sort.chaines[i]),
        'd' => sort.duree_ms as f64 / 1000.0,
        'h' => f64::from(sort.chance_de_declenchement),
        'u' => f64::from(sort.pile_max),
        'n' => f64::from(sort.charges),
        _ => return None,
    })
}

struct Jeton {
    sort: u32,
    lettre: char,
    effet: usize,
    longueur: usize,
}

/// Lit `[id]lettre[effet]` apres un `$` (le texte commence juste apres le `$`).
fn lire_jeton(s: &[char]) -> Option<Jeton> {
    let mut i = 0;
    let mut id = 0u32;
    while i < s.len() && s[i].is_ascii_digit() {
        id = id.saturating_mul(10).saturating_add(s[i].to_digit(10)?);
        i += 1;
    }
    let lettre = *s.get(i)?;
    if !"smoMtaxduhn".contains(lettre) && !"SMOTAXDUHN".contains(lettre) {
        return None;
    }
    // Deux majuscules ou plus (`$AP`, `$RAP`, `$SP`) sont des puissances : jamais un de nos jetons.
    if lettre.is_ascii_uppercase() && s.get(i + 1).is_some_and(|c| c.is_ascii_uppercase()) {
        return None;
    }
    i += 1;
    let mut effet = 0;
    if let Some(c) = s.get(i).filter(|c| ('1'..='3').contains(*c)) {
        effet = c.to_digit(10)? as usize;
        i += 1;
    }
    Some(Jeton { sort: id, lettre, effet, longueur: i })
}

/// Evalue `+ - * /` et parentheses ; `None` si l'expression est mal formee.
fn evaluer(expr: &str) -> Option<f64> {
    struct P<'a>(&'a [u8], usize);
    impl P<'_> {
        fn espaces(&mut self) {
            while self.0.get(self.1).is_some_and(|c| c.is_ascii_whitespace()) {
                self.1 += 1;
            }
        }
        fn somme(&mut self) -> Option<f64> {
            let mut v = self.produit()?;
            loop {
                self.espaces();
                match self.0.get(self.1) {
                    Some(b'+') => { self.1 += 1; v += self.produit()?; }
                    Some(b'-') => { self.1 += 1; v -= self.produit()?; }
                    _ => return Some(v),
                }
            }
        }
        fn produit(&mut self) -> Option<f64> {
            let mut v = self.facteur()?;
            loop {
                self.espaces();
                match self.0.get(self.1) {
                    Some(b'*') => { self.1 += 1; v *= self.facteur()?; }
                    Some(b'/') => { self.1 += 1; let d = self.facteur()?; if d == 0.0 { return None; } v /= d; }
                    _ => return Some(v),
                }
            }
        }
        fn facteur(&mut self) -> Option<f64> {
            self.espaces();
            match self.0.get(self.1)? {
                b'(' => { self.1 += 1; let v = self.somme()?; self.espaces(); if self.0.get(self.1) != Some(&b')') { return None; } self.1 += 1; Some(v) }
                b'-' => { self.1 += 1; Some(-self.facteur()?) }
                c if c.is_ascii_digit() || *c == b'.' => {
                    let debut = self.1;
                    while self.0.get(self.1).is_some_and(|c| c.is_ascii_digit() || *c == b'.') { self.1 += 1; }
                    std::str::from_utf8(&self.0[debut..self.1]).ok()?.parse().ok()
                }
                _ => None,
            }
        }
    }
    let mut p = P(expr.as_bytes(), 0);
    let v = p.somme()?;
    p.espaces();
    (p.1 == expr.len()).then_some(v)
}

/// Remplace les jetons de `texte` (description du sort `id`) ; `autres` donne les valeurs des sorts cites
/// (`$75593s1`).
pub fn interpoler(texte: &str, id: u32, table: &HashMap<u32, EffetsDuSort>) -> String {
    interpoler_avec(texte, table.get(&id), table)
}

/// TSK-513 : comme [`interpoler`], mais les jetons du sort lui-meme prennent `courant` (par exemple ses
/// effets apres les modificateurs de talents du joueur) ; les sorts cites restent ceux de la table.
pub fn interpoler_avec(texte: &str, courant: Option<&EffetsDuSort>, table: &HashMap<u32, EffetsDuSort>) -> String {
    let chars: Vec<char> = texte.chars().collect();
    let mut sortie = String::with_capacity(texte.len());
    let mut dernier_nombre: Option<f64> = None;
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '$' {
            sortie.push(chars[i]);
            i += 1;
            continue;
        }
        let reste = &chars[i + 1..];
        match reste.first() {
            Some('$') => { sortie.push('$'); i += 2; }
            // `${expression}`.
            Some('{') => {
                let Some(fin) = reste.iter().position(|c| *c == '}') else { sortie.push('$'); i += 1; continue };
                let corps: String = reste[1..fin].iter().collect();
                let mut calculable = true;
                let mut remplace = String::new();
                let cs: Vec<char> = corps.chars().collect();
                let mut k = 0;
                while k < cs.len() {
                    if cs[k] == '$' {
                        match lire_jeton(&cs[k + 1..]) {
                            Some(j) => {
                                let sort = if j.sort == 0 { courant } else { table.get(&j.sort) };
                                match sort.and_then(|s| valeur(j.lettre, j.effet, s)) {
                                    Some(v) => remplace.push_str(&format!("{v}")),
                                    None => calculable = false,
                                }
                                k += 1 + j.longueur;
                            }
                            None => { calculable = false; k += 1; }
                        }
                    } else {
                        remplace.push(cs[k]);
                        k += 1;
                    }
                }
                match calculable.then(|| evaluer(&remplace)).flatten() {
                    Some(v) => { dernier_nombre = Some(v.floor()); sortie.push_str(&nombre(v.floor())); }
                    None => { sortie.push_str(&format!("${{{corps}}}")); }
                }
                i += 2 + fin;
            }
            // `$l singulier:pluriel;` selon le dernier nombre ecrit ; `$g masculin:feminin;` prend le premier.
            Some('l') | Some('L') | Some('g') | Some('G') => {
                let lettre = reste[0].to_ascii_lowercase();
                let Some(fin) = reste.iter().position(|c| *c == ';') else { sortie.push('$'); i += 1; continue };
                let corps: String = reste[1..fin].iter().collect();
                let mut formes = corps.trim_start().splitn(2, ':');
                let (premiere, seconde) = (formes.next().unwrap_or(""), formes.next().unwrap_or(""));
                let choix = if lettre == 'l' && dernier_nombre.is_some_and(|n| (n - 1.0).abs() > 1e-9) { seconde } else { premiere };
                sortie.push_str(choix);
                i += 2 + fin;
            }
            _ => match lire_jeton(reste) {
                Some(j) => {
                    let sort = if j.sort == 0 { courant } else { table.get(&j.sort) };
                    let ecrit = sort.and_then(|s| {
                        if j.lettre.eq_ignore_ascii_case(&'d') {
                            return Some((duree(s.duree_ms), None));
                        }
                        let e = j.effet.max(1) - 1;
                        let v = valeur(j.lettre, j.effet, s)?;
                        // `$s1` d'un effet a des : une plage « min to max ».
                        if j.lettre.eq_ignore_ascii_case(&'s') && s.des[e.min(2)] > 1 {
                            let maximum = f64::from(s.base[e.min(2)].saturating_add(s.des[e.min(2)])).abs();
                            return Some((format!("{} to {}", nombre(v), nombre(maximum)), Some(v)));
                        }
                        Some((nombre(v), Some(v)))
                    });
                    match ecrit {
                        Some((t, v)) => { sortie.push_str(&t); if v.is_some() { dernier_nombre = v; } }
                        None => { sortie.push('$'); sortie.extend(&reste[..j.longueur]); }
                    }
                    i += 1 + j.longueur;
                }
                None => { sortie.push('$'); i += 1; }
            },
        }
    }
    sortie
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> HashMap<u32, EffetsDuSort> {
        let mut t = HashMap::new();
        // Chain Lightning : de 27, base 190, chaine 3.
        t.insert(421, EffetsDuSort { base: [190, 0, 0], des: [27, 0, 0], chaines: [3, 0, 0], chance_de_declenchement: 101, ..Default::default() });
        // Arcane Missiles : periode 1000, 5 s ; le sort 7268 porte les degats (base 23).
        t.insert(5143, EffetsDuSort { base: [0, 0, 0], periode_ms: [0, 1000, 0], duree_ms: 5000, ..Default::default() });
        t.insert(7268, EffetsDuSort { base: [23, 0, 0], des: [1, 0, 0], ..Default::default() });
        // Ferocious Inspiration (effet de groupe) : 1 %, rayon 100.
        t.insert(75593, EffetsDuSort { base: [2, 0, 0], des: [1, 0, 0], rayon: [100.0, 0.0, 0.0], ..Default::default() });
        // Mark of the Wild : 25 d'armure pendant une heure.
        t.insert(1126, EffetsDuSort { base: [24, 0, 0], des: [1, 0, 0], duree_ms: 3_600_000, ..Default::default() });
        t
    }

    #[test]
    fn les_jetons_simples_prennent_la_valeur_du_sort() {
        let t = table();
        assert_eq!(
            interpoler("Hurls a lightning bolt, dealing $s1 Nature damage, jumping to $x1 targets. ($h% chance)", 421, &t),
            "Hurls a lightning bolt, dealing 191 to 217 Nature damage, jumping to 3 targets. (101% chance)"
        );
        assert_eq!(interpoler("Increases armor by $s1 for $d.", 1126, &t), "Increases armor by 25 for 1 hour.");
    }

    #[test]
    fn un_jeton_peut_viser_un_autre_sort() {
        let t = table();
        assert_eq!(interpoler("causing $7268s1 damage every $5143t2 sec for $5143d.", 5143, &t), "causing 24 damage every 1 sec for 5 sec.");
        assert_eq!(interpoler("increased by $75593s1% within $75593a1 yards", 34455, &t), "increased by 3% within 100 yards");
    }

    #[test]
    fn les_expressions_et_les_pluriels_se_calculent() {
        let t = table();
        // 25 x 2 / 5 = 10 ; le pluriel suit le dernier nombre ecrit.
        assert_eq!(interpoler("${$m1*2/5} $lpoint:points;", 1126, &t), "10 points");
        // Valeur dependante de la puissance d'attaque : jamais inventee.
        assert_eq!(interpoler("causing ${$RAP*0.2+$m1}", 1126, &t), "causing ${$RAP*0.2+$m1}");
        assert_eq!(interpoler("5$$ de $g il:elle;", 1126, &t), "5$ de il");
    }

    /// TSK-513 : un talent qui augmente les effets du sort change les nombres de sa description.
    #[test]
    fn tsk513_les_modificateurs_de_talents_changent_les_valeurs_affichees() {
        let t = table();
        let chaine = &t[&421];
        // +10 % a tous les effets : 191..217 devient 210..238.
        let plus_dix = chaine.avec_modificateurs(|op| if op == SPELLMOD_TOUS_LES_EFFETS { (0, 10) } else { (0, 0) });
        assert_eq!(interpoler_avec("dealing $s1 Nature damage", Some(&plus_dix), &t), "dealing 210 to 238 Nature damage");
        // Plat sur l'effet 1 seul, puis duree +50 % : Mark of the Wild 25 -> 30 d'armure, 1 h -> 1,5 h.
        let marque = t[&1126].avec_modificateurs(|op| match op {
            SPELLMOD_EFFET1 => (5, 0),
            SPELLMOD_DUREE => (0, 50),
            _ => (0, 0),
        });
        assert_eq!(interpoler_avec("Increases armor by $s1 for $d.", Some(&marque), &t), "Increases armor by 30 for 1.5 hour.");
        // Sans modificateur, rien ne bouge.
        assert_eq!(t[&1126].avec_modificateurs(|_| (0, 0)), t[&1126]);
    }

    #[test]
    fn un_sort_inconnu_garde_son_jeton() {
        assert_eq!(interpoler("$99999s1 et $s1", 5, &HashMap::new()), "$99999s1 et $s1");
    }
}
