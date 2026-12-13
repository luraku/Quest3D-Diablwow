//! TSK-1044 : butin du mode survie (fiche § 9). Tables par source, raretes ponderees deplacees
//! par le palier et la fortune, legendaires rares avec compteur de malchance, pieces
//! d'ensemble a bonus. Les caracteristiques sont celles du mode ; l'apparence viendra
//! d'`Item.dbc` du client (affichage), choisie par l'adaptateur de session.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use super::regles::Alea;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Rarete {
    Commun,
    Inhabituel,
    Rare,
    Epique,
    Legendaire,
}

impl Rarete {
    pub const TOUTES: [Rarete; 5] = [Rarete::Commun, Rarete::Inhabituel, Rarete::Rare, Rarete::Epique, Rarete::Legendaire];
    pub fn nombre_d_affixes(self) -> usize {
        match self {
            Rarete::Commun => 0,
            Rarete::Inhabituel => 1,
            Rarete::Rare => 2,
            Rarete::Epique | Rarete::Legendaire => 3,
        }
    }
    /// Qualite WoW (couleur du nom) : 1 blanc ... 5 orange.
    pub fn qualite_wow(self) -> u32 {
        self as u32 + 1
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Emplacement {
    Arme,
    MainGauche,
    Tete,
    Epaules,
    Torse,
    Mains,
    Taille,
    Jambes,
    Pieds,
    Anneau,
    Bijou,
}

impl Emplacement {
    pub const TOUS: [Emplacement; 11] = [
        Emplacement::Arme, Emplacement::MainGauche, Emplacement::Tete, Emplacement::Epaules, Emplacement::Torse,
        Emplacement::Mains, Emplacement::Taille, Emplacement::Jambes, Emplacement::Pieds, Emplacement::Anneau, Emplacement::Bijou,
    ];

    /// TSK-1189 : nom affiche de l'emplacement.
    pub fn libelle(self) -> &'static str {
        match self {
            Emplacement::Arme => "Arme",
            Emplacement::MainGauche => "Main gauche",
            Emplacement::Tete => "Tête",
            Emplacement::Epaules => "Épaules",
            Emplacement::Torse => "Torse",
            Emplacement::Mains => "Mains",
            Emplacement::Taille => "Taille",
            Emplacement::Jambes => "Jambes",
            Emplacement::Pieds => "Pieds",
            Emplacement::Anneau => "Anneau",
            Emplacement::Bijou => "Bijou",
        }
    }
}

/// TSK-1157 Q4 : plafond du facteur de niveau d'objet des affixes (fiche § 5, valide le 2026-11-30).
pub const FACTEUR_DE_NIVEAU_MAX: f32 = 6.0;
/// Plus haute valeur d'affixe tiree avec ce plafond (4 % x 6) : borne aussi les objets tires avant lui.
pub const VALEUR_D_AFFIXE_MAX: f32 = 4.0 * FACTEUR_DE_NIVEAU_MAX;

/// Facteur de niveau d'objet d'un affixe : niveau / 10, entre 1 et `FACTEUR_DE_NIVEAU_MAX`.
pub fn facteur_de_niveau(niveau: u32) -> f32 {
    (niveau as f32 / 10.0).clamp(1.0, FACTEUR_DE_NIVEAU_MAX)
}

impl Affixe {
    /// TSK-1189 : l'affixe en clair, avec sa valeur (« +3 % de vitesse d'attaque »).
    pub fn texte(self, v: f32) -> String {
        let v = v.round();
        match self {
            Affixe::DegatsPourcent => format!("+{v} % de dégâts"),
            Affixe::Vie => format!("+{v} points de vie"),
            Affixe::VitesseDAttaque => format!("+{v} % de vitesse d'attaque"),
            Affixe::Recharge => format!("-{v} % de temps de recharge"),
            Affixe::Critique => format!("+{v} % de chances de critique"),
            Affixe::DegatsCritiques => format!("+{v} % de dégâts critiques"),
            Affixe::Ramassage => format!("+{v} % de rayon de ramassage"),
            Affixe::VitesseDeCourse => format!("+{v} % de vitesse de course"),
            Affixe::Zone => format!("+{v} % de taille des zones"),
            Affixe::Duree => format!("+{v} % de durée des effets"),
            Affixe::CibleSupplementaire => format!("+{v} cible(s) supplémentaire(s)"),
            Affixe::Regeneration => format!("+{v} points de vie par seconde"),
            Affixe::Epines => format!("{v} % des dégâts subis renvoyés"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Affixe {
    DegatsPourcent,
    Vie,
    VitesseDAttaque,
    Recharge,
    Critique,
    DegatsCritiques,
    Ramassage,
    VitesseDeCourse,
    Zone,
    Duree,
    CibleSupplementaire,
    Regeneration,
    Epines,
}

impl Emplacement {
    /// TSK-1189 C03 : nom d'objet de l'emplacement (« Bottes », « Lame »).
    pub fn objet(self) -> &'static str {
        match self {
            Emplacement::Arme => "Lame",
            Emplacement::MainGauche => "Bouclier",
            Emplacement::Tete => "Heaume",
            Emplacement::Epaules => "Spallières",
            Emplacement::Torse => "Cuirasse",
            Emplacement::Mains => "Gantelets",
            Emplacement::Taille => "Ceinture",
            Emplacement::Jambes => "Jambières",
            Emplacement::Pieds => "Bottes",
            Emplacement::Anneau => "Anneau",
            Emplacement::Bijou => "Talisman",
        }
    }
}

impl Affixe {
    /// TSK-1189 C03 : complement de nom que donne l'affixe principal (« de la célérité »).
    pub fn suffixe(self) -> &'static str {
        match self {
            Affixe::DegatsPourcent => "de puissance",
            Affixe::Vie => "de vigueur",
            Affixe::VitesseDAttaque => "de célérité",
            Affixe::Recharge => "de concentration",
            Affixe::Critique => "de précision",
            Affixe::DegatsCritiques => "de férocité",
            Affixe::Ramassage => "du glaneur",
            Affixe::VitesseDeCourse => "du vent",
            Affixe::Zone => "de l'onde",
            Affixe::Duree => "de persistance",
            Affixe::CibleSupplementaire => "de ricochet",
            Affixe::Regeneration => "de renouveau",
            Affixe::Epines => "des épines",
        }
    }

    pub const TOUS: [Affixe; 13] = [
        Affixe::DegatsPourcent, Affixe::Vie, Affixe::VitesseDAttaque, Affixe::Recharge, Affixe::Critique,
        Affixe::DegatsCritiques, Affixe::Ramassage, Affixe::VitesseDeCourse, Affixe::Zone, Affixe::Duree,
        Affixe::CibleSupplementaire, Affixe::Regeneration, Affixe::Epines,
    ];
}

/// Un ensemble : ses pieces (une par emplacement) et ses bonus a 2, 4 et 5 pieces.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Ensemble {
    pub id: String,
    pub nom: String,
    pub pieces: Vec<Emplacement>,
    /// (nombre de pieces, description du bonus, identifiant d'effet lu par la partie).
    pub bonus: Vec<(usize, String, String)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Legendaire {
    pub id: String,
    pub nom: String,
    pub emplacement: Emplacement,
    pub effet: String,
}

/// Table d'une source de butin (coffre de gardien, de boss, final, elite).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableDeSource {
    pub objets: (u32, u32),
    /// Rang de rarete minimum garanti pour le premier objet.
    pub rarete_min: Rarete,
    pub chance_d_ensemble: f32,
    /// Chance de legendaire de cette source (avant palier et fortune).
    pub chance_legendaire: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TablesDeButin {
    /// Poids de base (commun, inhabituel, rare, epique) au palier 1, fortune nulle.
    pub poids: [f32; 4],
    /// Points retires au commun par palier au-dela du premier, repartis sur les raretes superieures.
    pub glissement_par_palier: f32,
    pub legendaire_max: f32,
    pub malchance_legendaire: u32,
    pub sources: HashMap<String, TableDeSource>,
    pub ensembles: Vec<Ensemble>,
    pub legendaires: Vec<Legendaire>,
}

impl Default for TablesDeButin {
    fn default() -> Self {
        let source = |a, b, r, e, l| TableDeSource { objets: (a, b), rarete_min: r, chance_d_ensemble: e, chance_legendaire: l };
        let sources = HashMap::from([
            ("elite".to_string(), source(0, 1, Rarete::Commun, 0.0, 0.0005)),
            ("coffre_gardien".to_string(), source(1, 2, Rarete::Inhabituel, 0.10, 0.003)),
            ("coffre_boss".to_string(), source(2, 3, Rarete::Rare, 0.20, 0.003)),
            ("coffre_final".to_string(), source(3, 4, Rarete::Epique, 0.35, 0.006)),
        ]);
        let ensemble = |id: &str, nom: &str, bonus: [(&str, &str); 3]| Ensemble {
            id: id.into(),
            nom: nom.into(),
            pieces: vec![Emplacement::Tete, Emplacement::Epaules, Emplacement::Torse, Emplacement::Mains, Emplacement::Jambes],
            bonus: [2, 4, 5].iter().zip(bonus).map(|(n, (d, e))| (*n, d.to_string(), e.to_string())).collect(),
        };
        let ensembles = vec![
            ensemble("elementaire", "Atours de l'orage naissant", [("+1 rang aux sorts de zone", "rang_zone"), ("+20 % de zone", "zone_20"), ("Un éclair frappe un ennemi toutes les 3 s", "eclair_3s")]),
            ensemble("sanglant", "Harnois de la curée", [("+10 % de dégâts critiques", "dc_10"), ("Chaque mise à mort soigne 1 % de la vie", "soin_mort"), ("Les critiques saignent 3 s", "saignee")]),
            ensemble("gardien", "Égide du rempart", [("+10 % de vie", "vie_10"), ("Épines : 15 % des dégâts subis renvoyés", "epines_15"), ("Bouclier absorbant toutes les 20 s", "bouclier_20s")]),
            ensemble("rapide", "Tenue du vent de traverse", [("+8 % de vitesse de course", "course_8"), ("−10 % de recharge", "recharge_10"), ("Après 3 s de course, le prochain sort double", "elan")]),
            ensemble("invocateur", "Robes du cercle d'appel", [("+1 cible aux sorts", "cible_1"), ("+25 % de durée", "duree_25"), ("Un esprit allié combat à vos côtés", "esprit")]),
            ensemble("fortune", "Parure du chercheur d'or", [("+30 % de rayon de ramassage", "ramassage_30"), ("Les cartes proposent une option de plus", "carte_plus"), ("L'aimant se déclenche toutes les 60 s", "aimant_60s")]),
        ];
        let legendaire = |id: &str, nom: &str, e, effet: &str| Legendaire { id: id.into(), nom: nom.into(), emplacement: e, effet: effet.into() };
        let legendaires = vec![
            legendaire("echo", "Lame de l'écho sans fin", Emplacement::Arme, "le sort principal se dédouble"),
            legendaire("nova", "Cœur de la nova", Emplacement::Bijou, "une nova de givre à chaque critique"),
            legendaire("phenix", "Plume du phénix", Emplacement::Epaules, "une résurrection par partie"),
            legendaire("tempete", "Anneau de l'œil de la tempête", Emplacement::Anneau, "les ennemis tués explosent"),
            legendaire("rempart", "Rempart de l'aube", Emplacement::MainGauche, "immunité 2 s après un coup de plus de 20 % de la vie"),
            legendaire("traque", "Bottes de la traque", Emplacement::Pieds, "+30 % de vitesse, la course laisse une traînée de feu"),
            legendaire("moisson", "Gantelets de la moisson", Emplacement::Mains, "chaque mise à mort réduit les recharges de 0,2 s"),
            legendaire("couronne", "Couronne du roi déchu", Emplacement::Tete, "+1 emplacement de sort"),
            legendaire("abime", "Ceinture de l'abîme", Emplacement::Taille, "les ennemis proches sont ralentis de 30 %"),
        ];
        Self { poids: [55.0, 30.0, 12.0, 2.7], glissement_par_palier: 5.0, legendaire_max: 0.015, malchance_legendaire: 150, sources, ensembles, legendaires }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Objet {
    pub emplacement: Emplacement,
    pub rarete: Rarete,
    /// Niveau d'objet de partie (palier × 10 + rarete × 2) : met les valeurs a l'echelle.
    pub niveau: u32,
    pub affixes: Vec<(Affixe, f32)>,
    pub ensemble: Option<String>,
    pub legendaire: Option<String>,
}

/// Ce qui survit entre deux parties et touche le butin.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EtatDuButin {
    pub coffres_sans_legendaire: u32,
    pub legendaires_obtenus: Vec<String>,
}

impl TablesDeButin {
    pub fn lire(json: &str) -> Result<Self, String> {
        serde_json::from_str(json).map_err(|e| format!("butin.json : {e}"))
    }

    /// Poids (commun, inhabituel, rare, epique) apres palier et fortune (0 = neutre).
    pub fn poids_effectifs(&self, palier: u32, fortune: f32) -> [f32; 4] {
        let mut p = self.poids;
        let glisse = (self.glissement_par_palier * palier.saturating_sub(1) as f32).min(p[0] - 5.0).max(0.0);
        p[0] -= glisse;
        // 60 % vers l'inhabituel, 30 % vers le rare, 10 % vers l'epique.
        p[1] += glisse * 0.6;
        p[2] += glisse * 0.3;
        p[3] += glisse * 0.1;
        for v in &mut p[1..] {
            *v *= 1.0 + fortune;
        }
        p
    }

    /// Chance de legendaire d'un tirage : celle de la source, multipliee par le palier et la fortune,
    /// plafonnee.
    pub fn chance_legendaire(&self, source: &TableDeSource, palier: u32, fortune: f32) -> f32 {
        (source.chance_legendaire * (1.0 + 0.5 * palier.saturating_sub(1) as f32) * (1.0 + fortune)).min(self.legendaire_max)
    }

    fn tirer_rarete(&self, alea: &mut Alea, palier: u32, fortune: f32, minimum: Rarete) -> Rarete {
        let p = self.poids_effectifs(palier, fortune);
        let total: f32 = p.iter().sum();
        let mut x = alea.reel() * total;
        let mut r = Rarete::Epique;
        for (i, v) in p.iter().enumerate() {
            if x < *v {
                r = Rarete::TOUTES[i];
                break;
            }
            x -= v;
        }
        r.max(minimum)
    }

    pub fn affixes(alea: &mut Alea, n: usize, niveau: u32) -> Vec<(Affixe, f32)> {
        let mut pool = Affixe::TOUS.to_vec();
        let mut r = Vec::new();
        for _ in 0..n.min(pool.len()) {
            let a = pool.swap_remove(alea.sous(pool.len()));
            // Valeur de 2 a 4 % par tranche de 10 niveaux d'objet, au hasard dans la fourchette.
            // TSK-1157 Q4 (valide le 2026-11-30) : facteur de niveau plafonne a x 6 (2 a 4 % jusqu'a 12 a 24 %).
            let valeur = (2.0 + 2.0 * alea.reel()) * facteur_de_niveau(niveau);
            r.push((a, (valeur * 10.0).round() / 10.0));
        }
        r
    }

    /// Ouvre un coffre (ou une elite) de `source` : objets tires, etat de malchance mis a jour.
    pub fn ouvrir(&self, source: &str, palier: u32, fortune: f32, alea: &mut Alea, etat: &mut EtatDuButin) -> Vec<Objet> {
        let Some(table) = self.sources.get(source) else { return Vec::new() };
        let (a, b) = table.objets;
        let nombre = a + alea.sous((b.saturating_sub(a) + 1) as usize) as u32;
        let mut objets = Vec::new();
        let est_coffre = source.starts_with("coffre");
        // Un seul tirage de legendaire par ouverture (la chance est « par coffre », fiche § 9).
        let chance = self.chance_legendaire(table, palier, fortune);
        let force = est_coffre && etat.coffres_sans_legendaire + 1 >= self.malchance_legendaire;
        let mut legendaire_tire = nombre > 0 && (force || alea.reel() < chance);
        let mut legendaire_donne = false;
        for i in 0..nombre {
            let restants: Vec<&Legendaire> = {
                let neufs: Vec<&Legendaire> = self.legendaires.iter().filter(|l| !etat.legendaires_obtenus.contains(&l.id)).collect();
                if neufs.is_empty() { self.legendaires.iter().collect() } else { neufs }
            };
            if legendaire_tire && !restants.is_empty() {
                legendaire_tire = false;
                let l = restants[alea.sous(restants.len())];
                let niveau = palier * 10 + 10;
                objets.push(Objet {
                    emplacement: l.emplacement,
                    rarete: Rarete::Legendaire,
                    niveau,
                    affixes: Self::affixes(alea, 3, niveau),
                    ensemble: None,
                    legendaire: Some(l.id.clone()),
                });
                etat.legendaires_obtenus.push(l.id.clone());
                legendaire_donne = true;
                continue;
            }
            let minimum = if i == 0 { table.rarete_min } else { Rarete::Commun };
            let mut rarete = self.tirer_rarete(alea, palier, fortune, minimum);
            let mut ensemble = None;
            let mut emplacement = Emplacement::TOUS[alea.sous(Emplacement::TOUS.len())];
            if !self.ensembles.is_empty() && alea.reel() < table.chance_d_ensemble {
                let e = &self.ensembles[alea.sous(self.ensembles.len())];
                if !e.pieces.is_empty() {
                    emplacement = e.pieces[alea.sous(e.pieces.len())];
                    ensemble = Some(e.id.clone());
                    rarete = Rarete::Epique;
                }
            }
            let niveau = palier * 10 + 2 * rarete as u32;
            objets.push(Objet { emplacement, rarete, niveau, affixes: Self::affixes(alea, rarete.nombre_d_affixes(), niveau), ensemble, legendaire: None });
        }
        if est_coffre {
            if legendaire_donne { etat.coffres_sans_legendaire = 0 } else { etat.coffres_sans_legendaire += 1 }
        }
        objets
    }

    /// Bonus d'ensemble actifs pour l'equipement porte : identifiants d'effet.
    pub fn bonus_actifs(&self, porte: &[Objet]) -> Vec<String> {
        let mut r = Vec::new();
        for e in &self.ensembles {
            let n = porte.iter().filter(|o| o.ensemble.as_deref() == Some(&e.id)).count();
            for (seuil, _, effet) in &e.bonus {
                if n >= *seuil {
                    r.push(effet.clone());
                }
            }
        }
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_palier_et_la_fortune_deplacent_les_raretes_vers_le_haut() {
        let t = TablesDeButin::default();
        let p1 = t.poids_effectifs(1, 0.0);
        let p9 = t.poids_effectifs(9, 0.0);
        assert_eq!(p1, [55.0, 30.0, 12.0, 2.7]);
        assert!(p9[0] < p1[0] && p9[2] > p1[2] && p9[3] > p1[3]);
        assert!((p9.iter().sum::<f32>() - p1.iter().sum::<f32>()).abs() < 1e-3, "sans fortune, le total ne change pas");
        let f = t.poids_effectifs(1, 0.5);
        assert!((f[3] - 2.7 * 1.5).abs() < 1e-4 && f[0] == 55.0);
    }

    #[test]
    fn les_legendaires_restent_rares_et_plafonnes() {
        let t = TablesDeButin::default();
        let boss = &t.sources["coffre_boss"];
        assert!((t.chance_legendaire(boss, 1, 0.0) - 0.003).abs() < 1e-6);
        assert!(t.chance_legendaire(boss, 9, 3.0) <= 0.015);
        // Mesure sur 20 000 coffres de boss au palier 1, sans malchance : ~0,3 %.
        let mut t2 = t.clone();
        t2.malchance_legendaire = u32::MAX;
        let mut alea = Alea::new(7);
        let mut etat = EtatDuButin::default();
        let mut leg = 0;
        for _ in 0..20_000 {
            etat.legendaires_obtenus.clear();
            leg += t2.ouvrir("coffre_boss", 1, 0.0, &mut alea, &mut etat).iter().filter(|o| o.rarete == Rarete::Legendaire).count();
        }
        let taux = leg as f32 / 20_000.0;
        assert!((0.0015..0.0045).contains(&taux), "taux de legendaire : {taux}");
    }

    #[test]
    fn la_malchance_garantit_un_legendaire_puis_repart_de_zero() {
        let t = TablesDeButin::default();
        let mut alea = Alea::new(3);
        let mut etat = EtatDuButin { coffres_sans_legendaire: 149, ..Default::default() };
        let objets = t.ouvrir("coffre_gardien", 1, 0.0, &mut alea, &mut etat);
        assert_eq!(objets.iter().filter(|o| o.rarete == Rarete::Legendaire).count(), 1);
        assert_eq!(etat.coffres_sans_legendaire, 0);
        assert_eq!(etat.legendaires_obtenus.len(), 1);
    }

    #[test]
    fn pas_de_doublon_de_legendaire_tant_que_la_table_n_est_pas_complete() {
        let t = TablesDeButin::default();
        let mut alea = Alea::new(11);
        let mut etat = EtatDuButin::default();
        for _ in 0..t.legendaires.len() {
            etat.coffres_sans_legendaire = t.malchance_legendaire;
            t.ouvrir("coffre_boss", 1, 0.0, &mut alea, &mut etat);
        }
        let mut ids = etat.legendaires_obtenus.clone();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), t.legendaires.len(), "les 9 legendaires, sans doublon");
    }

    #[test]
    fn un_coffre_respecte_son_minimum_et_ses_affixes() {
        let t = TablesDeButin::default();
        let mut alea = Alea::new(5);
        let mut etat = EtatDuButin::default();
        for _ in 0..500 {
            let objets = t.ouvrir("coffre_final", 4, 0.0, &mut alea, &mut etat);
            assert!((3..=4).contains(&objets.len()));
            assert!(objets[0].rarete >= Rarete::Epique, "premier objet du coffre final : epique au moins");
            for o in &objets {
                assert_eq!(o.affixes.len(), o.rarete.nombre_d_affixes());
                let mut a: Vec<_> = o.affixes.iter().map(|x| x.0).collect();
                a.sort_by_key(|x| *x as u8);
                a.dedup();
                assert_eq!(a.len(), o.affixes.len(), "affixes sans doublon");
                if let Some(e) = &o.ensemble {
                    let ens = t.ensembles.iter().find(|x| &x.id == e).unwrap();
                    assert!(ens.pieces.contains(&o.emplacement));
                }
            }
        }
        assert!(t.ouvrir("inconnue", 1, 0.0, &mut alea, &mut etat).is_empty());
    }

    #[test]
    fn les_bonus_d_ensemble_s_activent_a_2_4_et_5_pieces() {
        let t = TablesDeButin::default();
        let piece = |e: Emplacement| Objet { emplacement: e, rarete: Rarete::Epique, niveau: 10, affixes: vec![], ensemble: Some("fortune".into()), legendaire: None };
        let mut porte = vec![piece(Emplacement::Tete)];
        assert!(t.bonus_actifs(&porte).is_empty());
        porte.push(piece(Emplacement::Torse));
        assert_eq!(t.bonus_actifs(&porte), vec!["ramassage_30"]);
        porte.extend([piece(Emplacement::Mains), piece(Emplacement::Jambes)]);
        assert_eq!(t.bonus_actifs(&porte), vec!["ramassage_30", "carte_plus"]);
        porte.push(piece(Emplacement::Epaules));
        assert_eq!(t.bonus_actifs(&porte).len(), 3);
    }

    #[test]
    fn les_tables_par_defaut_se_relisent_depuis_leur_json() {
        let t = TablesDeButin::default();
        let json = serde_json::to_string(&t).unwrap();
        let relu = TablesDeButin::lire(&json).unwrap();
        assert_eq!(relu.ensembles.len(), 6);
        assert_eq!(relu.legendaires.len(), 9);
        assert!(TablesDeButin::lire("{ \"poids\": 3 }").is_err(), "erreur explicite");
    }

    /// TSK-1157 Q4 : le facteur de niveau d'objet des affixes est plafonne a x 6 : de 2 a 4 % par 10
    /// niveaux, jusqu'a 12 a 24 % (zone 20 et au-dela).
    #[test]
    fn la_valeur_des_affixes_plafonne_au_facteur_six() {
        assert_eq!((facteur_de_niveau(5), facteur_de_niveau(40), facteur_de_niveau(60), facteur_de_niveau(200)), (1.0, 4.0, 6.0, 6.0));
        let mut alea = Alea::new(9);
        for niveau in [200, 290, 500] {
            for _ in 0..50 {
                for (_, v) in TablesDeButin::affixes(&mut alea, 4, niveau) {
                    assert!((12.0..=VALEUR_D_AFFIXE_MAX).contains(&v), "niveau {niveau} : {v}");
                }
            }
        }
        // Sous le plafond, inchange : niveau 30, 6 a 12 %.
        for (_, v) in TablesDeButin::affixes(&mut alea, 4, 30) {
            assert!((6.0..=12.0).contains(&v));
        }
    }
}
