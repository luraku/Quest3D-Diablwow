//! TSK-1044 : une partie de survie, simulee pas a pas, sans reseau ni Bevy. L'adaptateur de
//! session traduira les `Evenement` rendus par `avancer` en paquets WoW (creation, deplacement,
//! degats, mort) et en messages d'addon pour l'interface.
//!
//! Le plan est en 2D (x, y du monde WoW) : la hauteur du sol est l'affaire de l'adaptateur (TSK-1046).

use serde::{Deserialize, Serialize};

use super::butin::{EtatDuButin, Objet, TablesDeButin};
use super::evenements::{EvenementPrevu, Genre};
use super::regles::{Alea, ModeleDeClasse, Regles};

pub type Point = (f32, f32);

fn distance(a: Point, b: Point) -> f32 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Phase {
    EnCours,
    /// Le heros a gagne un niveau : la partie attend le choix d'une carte.
    ChoixDeCartes(Vec<Carte>),
    Victoire,
    Defaite,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Carte {
    Apprendre(u32),
    Ameliorer(u32),
    Vie,
    Vitesse,
    Ramassage,
    Critique,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Evenement {
    Apparu { id: u32, entree: u32, position: Point, boss: bool, vie: u32 },
    Deplace { id: u32, position: Point },
    /// TSK-1427 suite (« Oui contourner ») : nouveau chemin d'un ennemi autour des murs : `points`
    /// commence a sa position et passe par les coins, parcouru a `vitesse` (un `SMSG_MONSTER_MOVE` a
    /// plusieurs points).
    Trajet { id: u32, points: Vec<Point>, vitesse: f32 },
    /// TSK-1427 suite : position d'un ennemi qui suit son trajet (deja envoye au client) : rien a envoyer.
    Suit { id: u32, position: Point },
    Degats { cible: u32, montant: u32, critique: bool, sort: u32 },
    HerosTouche { montant: u32, vie: u32 },
    Mort { id: u32, xp: u32 },
    NiveauGagne { niveau: u32, cartes: Vec<Carte> },
    BossAnnonce { entree: u32, a_s: f32, final_: bool },
    /// TSK-1047 : texte d'un evenement (banniere, ou `texte` de n'importe quel evenement).
    Annonce { texte: String },
    /// TSK-1189 C01 : `position` du coffre pose dans le monde ; `grand` pour un boss.
    Coffre { objets: Vec<Objet>, position: Point, grand: bool },
    /// TSK-1190 C04 : un boss lance un de ses sorts sur le heros.
    SortEnnemi { id: u32, sort: u32 },
    /// TSK-1157 Q4 : degats sans lancer de sort : tic d'un effet durable (`sort` : le sort qui l'a pose),
    /// ou renvoi des Epines (`SORT_DES_EPINES`).
    Tic { cible: u32, montant: u32, sort: u32 },
    SortieRefusee,
    Fin { victoire: bool, temps_s: f32, niveau: u32, tues: u32 },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SortActif {
    pub sort: u32,
    pub rang: u32,
    pub pret_dans: f32,
    /// TSK-1157 : rang du sort dans le modele de classe (0 le sort de depart) : son profil.
    #[serde(default)]
    pub profil: u8,
}

/// TSK-1157 : profils (degats, recharge, cibles) par rang dans le modele : sort de base rapide,
/// gros coup, sort de zone, sort de zone lent et large.
const PROFILS: [(f32, f32, usize); 4] = [(20.0, 1.0, 1), (40.0, 2.5, 1), (14.0, 3.5, 4), (22.0, 5.0, 6)];

/// TSK-1157 : temps de recharge global : un seul sort part a la fois, ce qui fait tourner les sorts.
pub const RECHARGE_GLOBALE: f32 = 0.5;

impl SortActif {
    fn profil(&self) -> (f32, f32, usize) {
        PROFILS[(self.profil as usize).min(PROFILS.len() - 1)]
    }
    pub fn degats(&self) -> f32 {
        self.profil().0 * (1.0 + 0.25 * (self.rang as f32 - 1.0))
    }
    pub fn recharge(&self) -> f32 {
        self.profil().1 * 0.9f32.powi(self.rang as i32 - 1)
    }
    pub fn cibles(&self) -> usize {
        self.profil().2 + (self.rang as usize - 1) / 2
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Heros {
    pub position: Point,
    pub vie: f32,
    pub vie_max: f32,
    pub niveau: u32,
    pub xp: u32,
    pub vitesse: f32,
    pub ramassage: f32,
    pub critique: f32,
    pub reduction: f32,
    pub degats: f32,
    pub sorts: Vec<SortActif>,
    pub portee: f32,
    /// TSK-1189 C04 : apports de l'equipement : vie rendue par seconde, multiplicateur des temps de
    /// recharge, dégâts critiques en plus, cibles en plus par sort.
    #[serde(default)]
    pub regeneration: f32,
    #[serde(default = "un")]
    pub cadence: f32,
    #[serde(default)]
    pub critiques_bonus: f32,
    #[serde(default)]
    pub cibles_bonus: usize,
    /// TSK-1157 Q4 : totaux des affixes Zone, Duree et Epines (en %, deja plafonnes par objet et en tout).
    #[serde(default)]
    pub zone: f32,
    #[serde(default)]
    pub duree: f32,
    #[serde(default)]
    pub epines: f32,
}

/// TSK-1157 Q4 : un effet durable pose sur un ennemi : degats restants, repartis en tics egaux toutes
/// les `TIC_DES_EFFETS_S` jusqu'a la fin de sa duree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EffetDurable {
    pub sort: u32,
    pub reste: f32,
    pub duree_s: f32,
    pub tic_dans: f32,
}

/// TSK-1157 Q4 (fiche § 5, validee le 2026-11-30) : sorts a plusieurs cibles que l'affixe Zone elargit
/// (Coup de tonnerre, Consecration, Fleches multiples, Mort et decomposition, Chaine d'eclairs, Pluie de
/// feu, Ouragan, Blizzard, Cone de froid).
pub const SORTS_DE_ZONE: [u32; 9] = [6343, 26573, 2643, 43265, 421, 5740, 16914, 10, 120];
/// Sorts a effet durable (Morsure de serpent, Mot de l'ombre : Douleur, Corruption, Immolation, Frappe de
/// peste, Eclat lunaire, Consecration, Mort et decomposition, Pluie de feu, Blizzard).
pub const SORTS_DURABLES: [u32; 10] = [1978, 589, 172, 348, 45462, 8921, 26573, 43265, 5740, 10];
/// Part des degats d'un sort durable qui passe en effet, duree de l'effet et intervalle des tics.
pub const PART_DURABLE: f32 = 0.6;
pub const DUREE_DES_EFFETS_S: f32 = 6.0;
pub const TIC_DES_EFFETS_S: f32 = 1.5;
/// Plafonds (en %) par objet et en tout : Zone 25 / 60, Duree 30 / 100, Epines 10 / 35.
pub const ZONE_PAR_OBJET: f32 = 25.0;
pub const ZONE_MAX: f32 = 60.0;
pub const DUREE_PAR_OBJET: f32 = 30.0;
pub const DUREE_MAX: f32 = 100.0;
pub const EPINES_PAR_OBJET: f32 = 10.0;
pub const EPINES_MAX: f32 = 35.0;
/// Les Epines renvoient la moitie contre un boss.
pub const EPINES_CONTRE_UN_BOSS: f32 = 0.5;
/// Sort du journal de combat d'un renvoi des Epines (« Epines », 467).
pub const SORT_DES_EPINES: u32 = 467;

fn un() -> f32 {
    1.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Ennemi {
    pub id: u32,
    pub entree: u32,
    pub position: Point,
    pub vie: f32,
    pub vie_max: f32,
    pub degats: f32,
    pub vitesse: f32,
    pub boss: bool,
    pub final_: bool,
    /// TSK-1047 : sa mort ouvre un coffre de gardien.
    #[serde(default)]
    pub gardien: bool,
    pub frappe_dans: f32,
    /// TSK-1190 C04 : temps avant le prochain sort d'un boss.
    #[serde(default)]
    pub sort_dans: f32,
    /// TSK-1157 Q4 : effets durables poses par les sorts du heros.
    #[serde(default)]
    pub effets: Vec<EffetDurable>,
    /// TSK-1427 suite : points qui restent du chemin autour des murs (vide : charge en ligne droite).
    #[serde(skip, default)]
    pub chemin: Vec<Point>,
    /// Version du champ de navigation dont vient `chemin` (0 : aucun).
    #[serde(skip, default)]
    pub version_du_chemin: u32,
}

/// Ce que la zone fournit : ennemis communs et boss (entrees `creature_template`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Zone {
    pub centre: Point,
    pub palier: u32,
    pub ennemis: Vec<u32>,
    pub boss: Vec<u32>,
    /// TSK-1427 : points praticables de l'aire de jeu (sol d'une instance, atteint a pied depuis le
    /// depart, `Sol::aire_de_jeu`). Vide : aucune contrainte (continent). Sinon toute apparition s'y pose.
    #[serde(default)]
    pub praticable: Vec<Point>,
}

/// TSK-1427 : distances (min, max) au heros d'une apparition courante dans une aire praticable.
const ANNEAU_D_APPARITION: (f32, f32) = (12.0, 45.0);

pub struct Partie {
    pub regles: Regles,
    pub zone: Zone,
    pub modele: ModeleDeClasse,
    pub heros: Heros,
    pub ennemis: Vec<Ennemi>,
    pub orbes: Vec<(Point, u32)>,
    pub temps_s: f32,
    pub phase: Phase,
    pub tues: u32,
    /// TSK-1189 C02 : or gagne pendant la partie, en pieces de cuivre (ennemis et coffres).
    pub or_: u32,
    pub fortune: f32,
    pub butin: TablesDeButin,
    pub etat_butin: EtatDuButin,
    pub objets_trouves: Vec<Objet>,
    prochaine_apparition: f32,
    calendrier: Vec<(f32, bool, bool)>,
    /// TSK-1047 : evenements a venir, avec leur prochain instant.
    prevus: Vec<(EvenementPrevu, f32)>,
    prochain_id: u32,
    alea: Alea,
    recharge_globale: f32,
    /// TSK-1188 : banc des sorts (`.survie banc`) : heros invulnerable, cartes choisies seules
    /// (apprendre, sinon ameliorer), pour voir chaque sort de l'archetype en action.
    pub banc: bool,
    /// TSK-1188 : temps avant le prochain tir automatique du chasseur.
    prochain_tir: f32,
    /// TSK-1190 C04 : sorts du client de chaque boss (`creature_template_spell`), par entree.
    pub sorts_de_boss: std::collections::HashMap<u32, Vec<u32>>,
    /// TSK-1157 Q1 : boss intermediaires vaincus (eclats de fin de partie).
    pub boss_vaincus: u32,
    /// TSK-1157 Q1 : effets de l'arbre du heros : sorts a +10 % (Maitrise), sorts au rang 6 (Apogee),
    /// relances de cartes restantes.
    pub maitrises: Vec<u32>,
    pub apogees: Vec<u32>,
    pub relances: u32,
    /// TSK-1427 suite (« Oui contourner ») : grille praticable de l'instance ; avec elle, les ennemis
    /// suivent le plus court chemin autour des murs vers le heros (`chemin.rs`).
    pub navigation: Option<super::chemin::Navigation>,
}

const PORTEE_DE_MELEE: f32 = 2.5;
/// TSK-1190 C04 : cadence et portee des sorts de boss.
const INTERVALLE_DES_SORTS_DE_BOSS: f32 = 6.0;
const PORTEE_DES_SORTS_DE_BOSS: f32 = 25.0;

/// TSK-1427 suite : un ennemi sans ligne droite libre vers le heros suit son chemin. Il en prend un
/// nouveau (si le budget du pas le permet) quand le champ a change ou qu'il n'en a plus, et l'annonce
/// (`Trajet`) ; sinon il avance sur le sien (`Suit`). Sans chemin possible, il reste sur place.
fn avancer_sur_le_chemin(e: &mut Ennemi, n: &super::chemin::Navigation, dt: f32, trajets_permis: &mut usize, sortie: &mut Vec<Evenement>) {
    let Some(champ) = n.champ.as_ref() else { return };
    if (e.chemin.is_empty() || e.version_du_chemin != n.version) && *trajets_permis > 0 {
        *trajets_permis -= 1;
        e.version_du_chemin = n.version;
        e.chemin = n.grille.chemin(champ, e.position).unwrap_or_default();
        if !e.chemin.is_empty() {
            sortie.push(Evenement::Trajet { id: e.id, points: std::iter::once(e.position).chain(e.chemin.iter().copied()).collect(), vitesse: e.vitesse });
        }
    }
    if e.chemin.is_empty() {
        return;
    }
    let mut reste = e.vitesse * dt;
    while reste > 0.0 {
        let Some(&p) = e.chemin.first() else { break };
        let d = distance(e.position, p);
        if d <= reste {
            e.position = p;
            e.chemin.remove(0);
            reste -= d;
        } else {
            e.position = (e.position.0 + (p.0 - e.position.0) / d * reste, e.position.1 + (p.1 - e.position.1) / d * reste);
            reste = 0.0;
        }
    }
    sortie.push(Evenement::Suit { id: e.id, position: e.position });
}

/// TSK-1189 C02 : or d'un ennemi vaincu (cuivre), selon son rang et le palier de la zone.
fn or_de_l_ennemi(e: &Ennemi, palier: u32) -> u32 {
    let base = if e.final_ { 2000 } else if e.boss { 500 } else if e.gardien { 50 } else { 5 };
    base * palier.max(1)
}

/// TSK-1189 C02 : or d'un coffre (cuivre).
fn or_du_coffre(source: &str, palier: u32) -> u32 {
    let base = match source { "coffre_final" => 5000, "coffre_boss" => 1000, _ => 100 };
    base * palier.max(1)
}
/// TSK-1188 : tir automatique du chasseur (sort 75), hors rotation : cadence et degats de base.
const TIR_AUTOMATIQUE: (u32, f32, f32) = (75, 2.0, 12.0);
const RECHARGE_DE_FRAPPE: f32 = 1.2;

impl Partie {
    pub fn nouvelle(regles: Regles, zone: Zone, modele: ModeleDeClasse, butin: TablesDeButin, etat_butin: EtatDuButin, graine: u64) -> Self {
        let heros = Heros {
            position: zone.centre,
            vie: modele.vie_de_base(),
            vie_max: modele.vie_de_base(),
            niveau: 1,
            xp: 0,
            vitesse: 7.0,
            ramassage: regles.rayon_ramassage,
            critique: regles.critique_base,
            reduction: modele.reduction(&regles),
            degats: 1.0,
            sorts: vec![SortActif { sort: modele.sort_de_depart, rang: 1, pret_dans: 0.0, profil: 0 }],
            portee: modele.portee,
            regeneration: 0.0,
            cadence: 1.0,
            critiques_bonus: 0.0,
            cibles_bonus: 0,
            zone: 0.0,
            duree: 0.0,
            epines: 0.0,
        };
        // Quatre boss intermediaires puis le final (fiche § 5), en proportion de la duree.
        let d = regles.duree_s;
        let calendrier = vec![(d * 0.2, true, false), (d * 0.4, true, false), (d * 0.6, true, false), (d * 0.8, true, false), (d, true, true)];
        Self {
            regles,
            zone,
            modele,
            heros,
            ennemis: Vec::new(),
            orbes: Vec::new(),
            temps_s: 0.0,
            phase: Phase::EnCours,
            tues: 0,
            or_: 0,
            fortune: 0.0,
            butin,
            etat_butin,
            objets_trouves: Vec::new(),
            prochaine_apparition: 0.0,
            calendrier,
            prevus: Vec::new(),
            prochain_id: 1,
            alea: Alea::new(graine),
            recharge_globale: 0.0,
            banc: false,
            prochain_tir: 0.0,
            sorts_de_boss: Default::default(),
            boss_vaincus: 0,
            maitrises: Vec::new(),
            apogees: Vec::new(),
            relances: 0,
            navigation: None,
        }
    }

    /// TSK-1157 Q1 : les effets de l'arbre du heros, au lancement (apres l'equipement : Second souffle
    /// compte en pourcentage de la vie maximale equipee).
    pub fn appliquer_l_arbre(&mut self, e: &crate::survie::arbre::EffetsDeLArbre) {
        self.maitrises = e.maitrises.clone();
        self.apogees = e.apogees.clone();
        self.relances = e.relances;
        if let Some(n) = e.cartes_par_niveau {
            self.regles.cartes_par_niveau = n;
        }
        for &s in &e.eveils {
            if s == self.modele.sort_de_depart {
                let max = self.rang_max_de(s);
                if let Some(x) = self.heros.sorts.iter_mut().find(|x| x.sort == s) {
                    x.rang = x.rang.max(2).min(max);
                }
            } else if self.modele.sorts.contains(&s) && !self.heros.sorts.iter().any(|x| x.sort == s) && self.heros.sorts.len() < self.regles.emplacements_de_sort {
                let profil = self.profil_du_sort(s);
                self.heros.sorts.push(SortActif { sort: s, rang: 1, pret_dans: 0.0, profil });
            }
        }
        if e.vie_en_plus > 0.0 {
            let plus = self.heros.vie_max * e.vie_en_plus;
            self.heros.vie_max += plus;
            self.heros.vie += plus;
        }
    }

    /// TSK-1157 Q1 : rang maximal d'un sort (Apogee : un de plus).
    pub fn rang_max_de(&self, sort: u32) -> u32 {
        self.regles.rang_max + u32::from(self.apogees.contains(&sort))
    }

    /// Profil (degats, recharge, cibles) d'un sort de carte, d'apres son rang dans le modele.
    fn profil_du_sort(&self, s: u32) -> u8 {
        self.modele.sorts.iter().position(|x| *x == s).map_or(1, |i| (i + 1).min(PROFILS.len() - 1)) as u8
    }

    /// TSK-1157 Q4 : cibles d'un sort : Zone multiplie celles d'un sort a plusieurs cibles (arrondi au
    /// plus proche), puis les cibles supplementaires de l'equipement s'ajoutent.
    pub fn cibles_du_sort(&self, s: &SortActif) -> usize {
        let c = s.cibles();
        let c = if SORTS_DE_ZONE.contains(&s.sort) { (c as f32 * (1.0 + self.heros.zone / 100.0)).round() as usize } else { c };
        c + self.heros.cibles_bonus
    }

    /// TSK-1157 Q1 : Relance (noeud de l'arbre) : de nouvelles cartes a la place de celles proposees.
    /// `None` sans relance restante ou hors du choix.
    pub fn relancer(&mut self) -> Option<Vec<Carte>> {
        if self.relances == 0 || !matches!(self.phase, Phase::ChoixDeCartes(_)) {
            return None;
        }
        self.relances -= 1;
        let cartes = self.tirer_cartes();
        self.phase = Phase::ChoixDeCartes(cartes.clone());
        Some(cartes)
    }

    /// Calendrier des boss : (instant, final).
    pub fn calendrier_des_boss(&self) -> Vec<(f32, bool)> {
        self.calendrier.iter().map(|(t, _, f)| (*t, *f)).collect()
    }

    fn apparaitre(&mut self, entree: u32, boss: bool, final_: bool, sortie: &mut Vec<Evenement>) {
        // Au bord de l'aire, ou a 30 m du heros quand l'aire est plus petite.
        let angle = self.alea.reel() * std::f32::consts::TAU;
        let rayon = (self.regles.rayon_aire * 0.9).min(30.0 + self.alea.reel() * 10.0);
        let c = self.heros.position;
        let mut p = (c.0 + rayon * angle.cos(), c.1 + rayon * angle.sin());
        // TSK-1427 : dans une instance, un point praticable tire au hasard a bonne distance du heros.
        if !self.zone.praticable.is_empty() {
            let (min, max) = ANNEAU_D_APPARITION;
            let anneau: Vec<Point> = self.zone.praticable.iter().copied().filter(|q| (min..=max).contains(&distance(*q, c))).collect();
            if !anneau.is_empty() {
                p = anneau[self.alea.sous(anneau.len())];
            }
        }
        self.apparaitre_en(entree, p, boss, final_, false, sortie);
    }

    /// TSK-1427 : le point praticable le plus proche de `p` (ou `p` sans aire praticable).
    fn sur_le_praticable(&self, p: Point) -> Point {
        self.zone.praticable.iter().copied().min_by(|a, b| distance(*a, p).total_cmp(&distance(*b, p))).unwrap_or(p)
    }

    /// Ramene `p` dans l'aire de jeu.
    fn dans_l_aire(&self, p: Point) -> Point {
        let dz = distance(p, self.zone.centre);
        if dz <= self.regles.rayon_aire {
            return p;
        }
        let k = self.regles.rayon_aire / dz;
        (self.zone.centre.0 + (p.0 - self.zone.centre.0) * k, self.zone.centre.1 + (p.1 - self.zone.centre.1) * k)
    }

    fn apparaitre_en(&mut self, entree: u32, p: Point, boss: bool, final_: bool, gardien: bool, sortie: &mut Vec<Evenement>) {
        let p = self.sur_le_praticable(self.dans_l_aire(p));
        let (mv, md) = self.regles.puissance_ennemie(self.temps_s, self.zone.palier);
        let (base_vie, base_deg, vitesse) = if final_ {
            (1500.0, 25.0, 5.5)
        } else if boss {
            (600.0, 15.0, 5.5)
        } else if gardien {
            (200.0, 10.0, 5.0)
        } else {
            (18.0, 6.0, 4.5)
        };
        let id = self.prochain_id;
        self.prochain_id += 1;
        let vie = base_vie * mv;
        self.ennemis.push(Ennemi { id, entree, position: p, vie, vie_max: vie, degats: base_deg * md, vitesse, boss, final_, gardien, frappe_dans: 0.0, sort_dans: INTERVALLE_DES_SORTS_DE_BOSS / 2.0, effets: Vec::new(), chemin: Vec::new(), version_du_chemin: 0 });
        sortie.push(Evenement::Apparu { id, entree, position: p, boss: boss || gardien, vie: vie.round() as u32 });
    }

    /// TSK-1047 : programme les evenements d'une liste (instants de partie). Une liste qui contient un
    /// boss remplace le calendrier de boss par defaut.
    pub fn programmer(&mut self, liste: Vec<EvenementPrevu>) {
        if liste.iter().any(|e| e.genre == Genre::Boss) {
            self.calendrier.clear();
        }
        for e in liste {
            let a = e.a;
            self.prevus.push((e, a));
        }
    }

    /// TSK-1047 : `.survie evenement` : `a` est un delai depuis maintenant.
    pub fn ajouter(&mut self, e: EvenementPrevu) {
        let a = self.temps_s + e.a;
        self.prevus.push((e, a));
    }

    /// Entrees de creatures nommees par les evenements programmes (le reste vient de la zone).
    pub fn entrees_prevues(&self) -> Vec<u32> {
        let mut v: Vec<u32> = self.prevus.iter().filter_map(|(e, _)| e.entree).collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    fn entree_commune(&mut self) -> Option<u32> {
        (!self.zone.ennemis.is_empty()).then(|| self.zone.ennemis[self.alea.sous(self.zone.ennemis.len())])
    }

    fn entree_de_boss(&mut self) -> u32 {
        if self.zone.boss.is_empty() {
            self.zone.ennemis.first().copied().unwrap_or(0)
        } else {
            self.zone.boss[self.alea.sous(self.zone.boss.len())]
        }
    }

    /// Positions d'un groupe autour du heros, dans une direction tiree au hasard.
    fn formation(&mut self, genre: Genre, n: u32) -> Vec<Point> {
        let h = self.heros.position;
        let theta = self.alea.reel() * std::f32::consts::TAU;
        let (u, v) = ((theta.cos(), theta.sin()), (-theta.sin(), theta.cos()));
        let n_f = n as f32;
        (0..n)
            .map(|i| {
                let i = i as f32;
                match genre {
                    // Cercle de 25 m autour du heros.
                    Genre::Nuee => {
                        let a = theta + i / n_f * std::f32::consts::TAU;
                        (h.0 + 25.0 * a.cos(), h.1 + 25.0 * a.sin())
                    }
                    // File indienne qui arrive de 35 m, un ennemi tous les 2,5 m.
                    Genre::Ruee => {
                        let d = 35.0 + 2.5 * i;
                        (h.0 + u.0 * d, h.1 + u.1 * d)
                    }
                    // Front perpendiculaire a 30 m, un ennemi tous les 2 m.
                    Genre::Mur => {
                        let l = 2.0 * (i - (n_f - 1.0) / 2.0);
                        (h.0 + u.0 * 30.0 + v.0 * l, h.1 + u.1 * 30.0 + v.1 * l)
                    }
                    // Groupe serre (3 m) centre a 30 m.
                    _ => {
                        let (r, a) = (3.0 * self.alea.reel(), self.alea.reel() * std::f32::consts::TAU);
                        (h.0 + u.0 * 30.0 + r * a.cos(), h.1 + u.1 * 30.0 + r * a.sin())
                    }
                }
            })
            .collect()
    }

    fn declencher(&mut self, e: &EvenementPrevu, sortie: &mut Vec<Evenement>) {
        if let Some(t) = &e.texte {
            sortie.push(Evenement::Annonce { texte: t.clone() });
        }
        match e.genre {
            g if g.est_un_groupe() => {
                for p in self.formation(g, e.nombre()) {
                    if self.ennemis.len() >= self.regles.vivants_max {
                        break;
                    }
                    let Some(entree) = e.entree.or_else(|| self.entree_commune()) else { break };
                    self.apparaitre_en(entree, p, false, false, false, sortie);
                }
            }
            Genre::Boss => {
                let entree = e.entree.unwrap_or_else(|| self.entree_de_boss());
                sortie.push(Evenement::BossAnnonce { entree, a_s: self.temps_s, final_: e.final_ });
                self.apparaitre(entree, true, e.final_, sortie);
            }
            Genre::Gardien => {
                if let Some(entree) = e.entree.or_else(|| self.entree_commune()) {
                    let h = self.heros.position;
                    let a = self.alea.reel() * std::f32::consts::TAU;
                    self.apparaitre_en(entree, (h.0 + 30.0 * a.cos(), h.1 + 30.0 * a.sin()), false, false, true, sortie);
                }
            }
            Genre::Coffre => {
                let h = self.heros.position;
                self.ouvrir_un_coffre("coffre_gardien", (h.0 + 4.0, h.1), sortie)
            }
            Genre::Aimant => {
                let h = self.heros.position;
                for o in &mut self.orbes {
                    o.0 = h;
                }
            }
            _ => {}
        }
    }

    fn tirer_cartes(&mut self) -> Vec<Carte> {
        let mut choix = Vec::new();
        let connus: Vec<u32> = self.heros.sorts.iter().map(|s| s.sort).collect();
        let a_apprendre: Vec<u32> = self.modele.sorts.iter().copied().filter(|s| !connus.contains(s)).collect();
        if self.heros.sorts.len() < self.regles.emplacements_de_sort {
            for s in a_apprendre {
                choix.push(Carte::Apprendre(s));
            }
        }
        for s in &self.heros.sorts {
            if s.rang < self.rang_max_de(s.sort) {
                choix.push(Carte::Ameliorer(s.sort));
            }
        }
        choix.extend([Carte::Vie, Carte::Vitesse, Carte::Ramassage, Carte::Critique]);
        let mut cartes = Vec::new();
        while cartes.len() < self.regles.cartes_par_niveau && !choix.is_empty() {
            cartes.push(choix.swap_remove(self.alea.sous(choix.len())));
        }
        cartes
    }

    /// Choix d'une carte proposee (indice 0..). Sans effet hors du choix.
    pub fn choisir(&mut self, indice: usize) -> bool {
        let Phase::ChoixDeCartes(cartes) = &self.phase else { return false };
        let Some(carte) = cartes.get(indice).cloned() else { return false };
        match carte {
            Carte::Apprendre(s) => {
                let profil = self.profil_du_sort(s);
                self.heros.sorts.push(SortActif { sort: s, rang: 1, pret_dans: 0.0, profil });
            }
            Carte::Ameliorer(s) => {
                let max = self.rang_max_de(s);
                if let Some(x) = self.heros.sorts.iter_mut().find(|x| x.sort == s) {
                    x.rang = (x.rang + 1).min(max);
                }
            }
            Carte::Vie => {
                self.heros.vie_max *= 1.1;
                self.heros.vie = (self.heros.vie + self.heros.vie_max * 0.1).min(self.heros.vie_max);
            }
            Carte::Vitesse => self.heros.vitesse *= 1.08,
            Carte::Ramassage => self.heros.ramassage *= 1.25,
            Carte::Critique => self.heros.critique += 0.03,
        }
        self.phase = Phase::EnCours;
        true
    }

    /// TSK-1189 C04 : un objet equipe s'applique au heros (avant la partie).
    /// TSK-1157 Q4 : toute valeur d'affixe est bornee a celle du facteur de niveau d'objet x 6
    /// (`butin::VALEUR_D_AFFIXE_MAX`, objets tires avant ce plafond) ; Zone, Duree et Epines sont
    /// plafonnes par objet puis en tout.
    pub fn equiper_le_heros(&mut self, o: &Objet) {
        use crate::survie::butin::Affixe::*;
        let h = &mut self.heros;
        for &(a, v) in &o.affixes {
            let v = v.min(crate::survie::butin::VALEUR_D_AFFIXE_MAX);
            let p = v / 100.0;
            match a {
                DegatsPourcent => h.degats *= 1.0 + p,
                Vie => {
                    h.vie_max += v;
                    h.vie += v;
                }
                VitesseDAttaque => h.cadence /= 1.0 + p,
                Recharge => h.cadence *= (1.0 - p).max(0.2),
                Critique => h.critique += p,
                DegatsCritiques => h.critiques_bonus += p,
                Ramassage => h.ramassage *= 1.0 + p,
                VitesseDeCourse => h.vitesse *= 1.0 + p,
                CibleSupplementaire => h.cibles_bonus += v.round().max(0.0) as usize,
                Regeneration => h.regeneration += v,
                Zone => h.zone = (h.zone + v.min(ZONE_PAR_OBJET)).min(ZONE_MAX),
                Duree => h.duree = (h.duree + v.min(DUREE_PAR_OBJET)).min(DUREE_MAX),
                Epines => h.epines = (h.epines + v.min(EPINES_PAR_OBJET)).min(EPINES_MAX),
            }
        }
    }

    pub fn ouvrir_un_coffre(&mut self, source: &str, position: Point, sortie: &mut Vec<Evenement>) {
        let objets = self.butin.ouvrir(source, self.zone.palier, self.fortune, &mut self.alea, &mut self.etat_butin);
        self.objets_trouves.extend(objets.iter().cloned());
        self.or_ += or_du_coffre(source, self.zone.palier);
        sortie.push(Evenement::Coffre { objets, position, grand: source != "coffre_gardien" });
    }

    /// TSK-1446 C04 : l'equipement change en pleine partie (`avant` -> `apres`) : l'ecart entre les deux, calcule
    /// sur un heros neutre, s'applique au heros (multiplicatif pour les facteurs, additif pour le reste), sans
    /// toucher aux cartes et a l'arbre deja pris. La vie suit la vie maximale, sans tomber sous 1.
    pub fn changer_d_equipement(&mut self, avant: &[Objet], apres: &[Objet]) {
        let neutre = Heros { vie: 0.0, vie_max: 0.0, vitesse: 1.0, ramassage: 1.0, critique: 0.0, degats: 1.0, regeneration: 0.0, cadence: 1.0, critiques_bonus: 0.0, cibles_bonus: 0, zone: 0.0, duree: 0.0, epines: 0.0, ..self.heros.clone() };
        let porte = |objets: &[Objet]| {
            let mut p = Partie { heros: neutre.clone(), ..Partie::nouvelle(self.regles.clone(), self.zone.clone(), self.modele.clone(), TablesDeButin::default(), EtatDuButin::default(), 0) };
            for o in objets {
                p.equiper_le_heros(o);
            }
            p.heros
        };
        let (a, b) = (porte(avant), porte(apres));
        let h = &mut self.heros;
        h.vie_max += b.vie_max - a.vie_max;
        h.vie = (h.vie + b.vie_max - a.vie_max).clamp(1.0_f32.min(h.vie_max), h.vie_max);
        h.vitesse *= b.vitesse / a.vitesse;
        h.ramassage *= b.ramassage / a.ramassage;
        h.degats *= b.degats / a.degats;
        h.cadence *= b.cadence / a.cadence;
        h.critique += b.critique - a.critique;
        h.critiques_bonus += b.critiques_bonus - a.critiques_bonus;
        h.cibles_bonus = (h.cibles_bonus + b.cibles_bonus).saturating_sub(a.cibles_bonus);
        h.regeneration += b.regeneration - a.regeneration;
        h.zone = (h.zone + b.zone - a.zone).clamp(0.0, ZONE_MAX);
        h.duree = (h.duree + b.duree - a.duree).clamp(0.0, DUREE_MAX);
        h.epines = (h.epines + b.epines - a.epines).clamp(0.0, EPINES_MAX);
    }

    /// Avance la partie de `dt` secondes. `direction` est l'entree du joueur (normalisee ou nulle).
    pub fn avancer(&mut self, dt: f32, direction: Point) -> Vec<Evenement> {
        let mut sortie = Vec::new();
        if self.phase != Phase::EnCours {
            return sortie;
        }
        self.temps_s += dt;

        // Deplacement du heros, borne a l'aire de jeu.
        let n = (direction.0 * direction.0 + direction.1 * direction.1).sqrt();
        if n > 1e-6 {
            let pas = self.heros.vitesse * dt / n;
            let p = (self.heros.position.0 + direction.0 * pas, self.heros.position.1 + direction.1 * pas);
            if distance(p, self.zone.centre) <= self.regles.rayon_aire {
                self.heros.position = p;
            } else {
                sortie.push(Evenement::SortieRefusee);
            }
        }

        // Boss du calendrier.
        while let Some(i) = self.calendrier.iter().position(|(t, en_attente, _)| *en_attente && *t <= self.temps_s) {
            let final_ = self.calendrier[i].2;
            self.calendrier[i].1 = false;
            let entree = self.entree_de_boss();
            sortie.push(Evenement::BossAnnonce { entree, a_s: self.temps_s, final_ });
            self.apparaitre(entree, true, final_, &mut sortie);
        }

        // TSK-1047 : evenements arrives a echeance, repetes s'ils ont `toutes_les`.
        let mut i = 0;
        while i < self.prevus.len() {
            if self.prevus[i].1 > self.temps_s {
                i += 1;
                continue;
            }
            let e = self.prevus[i].0.clone();
            self.declencher(&e, &mut sortie);
            match e.toutes_les {
                Some(t) => {
                    self.prevus[i].1 += t;
                    i += 1;
                }
                None => {
                    self.prevus.remove(i);
                }
            }
        }

        // Apparitions courantes.
        self.prochaine_apparition -= dt;
        while self.prochaine_apparition <= 0.0 {
            self.prochaine_apparition += self.regles.intervalle_d_apparition(self.temps_s);
            if self.ennemis.len() < self.regles.vivants_max && !self.zone.ennemis.is_empty() {
                let entree = self.zone.ennemis[self.alea.sous(self.zone.ennemis.len())];
                self.apparaitre(entree, false, false, &mut sortie);
            }
        }

        // Les ennemis chargent le heros, frappent au contact. TSK-1427 suite : dans une instance, ceux
        // qui n'ont pas de ligne droite libre vers lui suivent le plus court chemin autour des murs.
        let h = self.heros.position;
        let mut subis = 0.0;
        let epines = self.heros.epines / 100.0;
        if let Some(n) = self.navigation.as_mut() {
            n.suivre(h, dt);
        }
        let mut trajets_permis = super::chemin::TRAJETS_PAR_PAS;
        for e in &mut self.ennemis {
            let d = distance(e.position, h);
            if d > PORTEE_DE_MELEE {
                match self.navigation.as_ref() {
                    Some(n) if !n.grille.ligne_libre(e.position, h) => avancer_sur_le_chemin(e, n, dt, &mut trajets_permis, &mut sortie),
                    _ => {
                        e.chemin.clear();
                        let pas = (e.vitesse * dt).min(d - PORTEE_DE_MELEE);
                        e.position = (e.position.0 + (h.0 - e.position.0) / d * pas, e.position.1 + (h.1 - e.position.1) / d * pas);
                        sortie.push(Evenement::Deplace { id: e.id, position: e.position });
                    }
                }
            }
            e.frappe_dans -= dt;
            if d <= PORTEE_DE_MELEE + 0.1 && e.frappe_dans <= 0.0 {
                e.frappe_dans = RECHARGE_DE_FRAPPE;
                subis += e.degats;
                // TSK-1157 Q4 : Epines renvoie une part du coup de melee (avant l'armure), sans
                // critique ; la moitie contre un boss.
                if epines > 0.0 {
                    let renvoi = e.degats * epines * if e.boss || e.final_ { EPINES_CONTRE_UN_BOSS } else { 1.0 };
                    e.vie -= renvoi;
                    sortie.push(Evenement::Tic { cible: e.id, montant: renvoi.round() as u32, sort: SORT_DES_EPINES });
                }
            }
            // TSK-1190 C04 : un boss lance ses sorts du client, a tour de role, quand le heros est proche.
            if e.boss || e.final_ {
                e.sort_dans -= dt;
                if let Some(sorts) = self.sorts_de_boss.get(&e.entree).filter(|s| !s.is_empty()) {
                    if d <= PORTEE_DES_SORTS_DE_BOSS && e.sort_dans <= 0.0 {
                        e.sort_dans = INTERVALLE_DES_SORTS_DE_BOSS;
                        let sort = sorts[(self.tues as usize + e.id as usize + (self.temps_s as usize)) % sorts.len()];
                        subis += e.degats * 1.5;
                        sortie.push(Evenement::SortEnnemi { id: e.id, sort });
                    }
                }
            }
        }
        if subis > 0.0 {
            let montant = subis * (1.0 - self.heros.reduction);
            if !self.banc {
                self.heros.vie -= montant;
            }
            sortie.push(Evenement::HerosTouche { montant: montant.round() as u32, vie: self.heros.vie.max(0.0).round() as u32 });
        }
        let regen = 1.0 + 0.1 * self.heros.niveau as f32 + self.heros.regeneration;
        self.heros.vie = (self.heros.vie + regen * dt).min(self.heros.vie_max);
        if self.heros.vie <= 0.0 {
            self.phase = Phase::Defaite;
            sortie.push(Evenement::Fin { victoire: false, temps_s: self.temps_s, niveau: self.heros.niveau, tues: self.tues });
            return sortie;
        }

        // Sorts automatiques sur les plus proches. TSK-1157 : rotation : a chaque fin de recharge
        // globale, part le sort pret qui attend depuis le plus longtemps.
        let mult_niveau = 1.0 + self.regles.degats_par_niveau * (self.heros.niveau - 1) as f32;
        for s in &mut self.heros.sorts {
            s.pret_dans -= dt;
        }
        self.recharge_globale -= dt;
        let a_portee = (0..self.ennemis.len()).any(|j| distance(self.ennemis[j].position, h) <= self.heros.portee);
        let suivant = (0..self.heros.sorts.len()).filter(|&i| self.heros.sorts[i].pret_dans <= 0.0).min_by(|&a, &b| self.heros.sorts[a].pret_dans.total_cmp(&self.heros.sorts[b].pret_dans));
        if let (true, true, Some(i)) = (self.recharge_globale <= 0.0, a_portee, suivant) {
            self.recharge_globale = RECHARGE_GLOBALE;
            let mut proches: Vec<usize> = (0..self.ennemis.len()).filter(|j| distance(self.ennemis[*j].position, h) <= self.heros.portee).collect();
            proches.sort_by(|a, b| distance(self.ennemis[*a].position, h).total_cmp(&distance(self.ennemis[*b].position, h)));
            let s = self.heros.sorts[i].clone();
            self.heros.sorts[i].pret_dans = s.recharge() * self.heros.cadence;
            // TSK-1157 Q1 : Maitrise, +10 % de degats du sort.
            let maitrise = if self.maitrises.contains(&s.sort) { 1.0 + crate::survie::arbre::BONUS_DE_MAITRISE } else { 1.0 };
            let durable = SORTS_DURABLES.contains(&s.sort);
            let allonge = 1.0 + self.heros.duree / 100.0;
            for j in proches.into_iter().take(self.cibles_du_sort(&s)) {
                let critique = self.alea.reel() < self.heros.critique;
                let mut d = s.degats() * self.heros.degats * mult_niveau * maitrise;
                if critique {
                    d *= self.regles.multiplicateur_critique + self.heros.critiques_bonus;
                }
                // TSK-1157 Q4 : un sort durable porte 60 % de ses degats en effet de 6 s ; Duree allonge
                // l'effet et ses degats de v %. Un effet du meme sort deja pose est relance : ses degats
                // restants s'ajoutent au nouveau.
                if durable {
                    let effet = d * PART_DURABLE * allonge;
                    d *= 1.0 - PART_DURABLE;
                    let duree_s = DUREE_DES_EFFETS_S * allonge;
                    let cible = &mut self.ennemis[j];
                    match cible.effets.iter_mut().find(|x| x.sort == s.sort) {
                        Some(x) => {
                            x.reste += effet;
                            x.duree_s = duree_s;
                        }
                        None => cible.effets.push(EffetDurable { sort: s.sort, reste: effet, duree_s, tic_dans: TIC_DES_EFFETS_S }),
                    }
                }
                self.ennemis[j].vie -= d;
                sortie.push(Evenement::Degats { cible: self.ennemis[j].id, montant: d.round() as u32, critique, sort: s.sort });
            }
        }

        // TSK-1157 Q4 : tics des effets durables, en parts egales sur les tics restants.
        for e in &mut self.ennemis {
            for x in &mut e.effets {
                x.tic_dans -= dt;
                while x.tic_dans <= 0.0 && x.reste > 0.0 && x.duree_s > 0.0 {
                    let tics = (x.duree_s / TIC_DES_EFFETS_S).round().max(1.0);
                    let montant = x.reste / tics;
                    x.reste -= montant;
                    x.duree_s -= TIC_DES_EFFETS_S;
                    x.tic_dans += TIC_DES_EFFETS_S;
                    e.vie -= montant;
                    sortie.push(Evenement::Tic { cible: e.id, montant: montant.round() as u32, sort: x.sort });
                }
            }
            e.effets.retain(|x| x.reste > 1e-3 && x.duree_s > 0.0);
        }

        // TSK-1188 : le chasseur tire en continu sur l'ennemi le plus proche a portee (Tir automatique).
        self.prochain_tir -= dt;
        if self.modele.classe == 3 && self.prochain_tir <= 0.0 {
            let (sort, cadence, base) = TIR_AUTOMATIQUE;
            let cible = (0..self.ennemis.len())
                .filter(|j| distance(self.ennemis[*j].position, h) <= self.heros.portee)
                .min_by(|a, b| distance(self.ennemis[*a].position, h).total_cmp(&distance(self.ennemis[*b].position, h)));
            if let Some(j) = cible {
                self.prochain_tir = cadence;
                let critique = self.alea.reel() < self.heros.critique;
                let mut d = base * self.heros.degats * mult_niveau;
                if critique {
                    d *= self.regles.multiplicateur_critique;
                }
                self.ennemis[j].vie -= d;
                sortie.push(Evenement::Degats { cible: self.ennemis[j].id, montant: d.round() as u32, critique, sort });
            }
        }

        // Morts : orbes d'experience, coffre pour un boss, victoire au boss final.
        let mut victoire = false;
        let mut coffres: Vec<(&str, Point)> = Vec::new();
        let morts: Vec<Ennemi> = self.ennemis.iter().filter(|e| e.vie <= 0.0).cloned().collect();
        self.ennemis.retain(|e| e.vie > 0.0);
        for e in morts {
            let xp = if e.final_ { 50 } else if e.boss { 20 } else if e.gardien { 10 } else { 1 };
            self.tues += 1;
            self.or_ += or_de_l_ennemi(&e, self.zone.palier);
            if e.boss && !e.final_ {
                self.boss_vaincus += 1;
            }
            self.orbes.push((e.position, xp));
            sortie.push(Evenement::Mort { id: e.id, xp });
            if e.final_ {
                victoire = true;
                coffres.push(("coffre_final", e.position));
            } else if e.boss {
                coffres.push(("coffre_boss", e.position));
            } else if e.gardien {
                coffres.push(("coffre_gardien", e.position));
            }
        }
        for (c, position) in coffres {
            self.ouvrir_un_coffre(c, position, &mut sortie);
        }

        // Ramassage : les orbes dans le rayon viennent au heros.
        let ramassage = self.heros.ramassage;
        let mut gagne = 0;
        self.orbes.retain(|(p, xp)| {
            if distance(*p, h) <= ramassage {
                gagne += xp;
                false
            } else {
                true
            }
        });
        self.heros.xp += gagne;
        if self.heros.niveau < self.regles.niveau_max && self.heros.xp >= self.regles.xp_pour_suivant(self.heros.niveau) {
            self.heros.xp -= self.regles.xp_pour_suivant(self.heros.niveau);
            self.heros.niveau += 1;
            self.heros.vie_max += self.regles.vie_par_niveau;
            self.heros.vie += self.regles.vie_par_niveau;
            let cartes = self.tirer_cartes();
            let auto = self.banc.then(|| {
                let p = |f: fn(&Carte) -> bool| cartes.iter().position(f);
                p(|c| matches!(c, Carte::Apprendre(_))).or_else(|| p(|c| matches!(c, Carte::Ameliorer(_)))).unwrap_or(0)
            });
            // Au banc, aucune carte n'est proposee a l'interface : le choix est deja fait.
            sortie.push(Evenement::NiveauGagne { niveau: self.heros.niveau, cartes: if auto.is_some() { Vec::new() } else { cartes.clone() } });
            self.phase = Phase::ChoixDeCartes(cartes);
            if let Some(i) = auto {
                self.choisir(i);
            }
        }

        if victoire {
            self.phase = Phase::Victoire;
            sortie.push(Evenement::Fin { victoire: true, temps_s: self.temps_s, niveau: self.heros.niveau, tues: self.tues });
        }
        sortie
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::survie::regles::{Armure, Role};

    fn mage() -> ModeleDeClasse {
        ModeleDeClasse { classe: 8, role: Role::Distance, armure: Armure::Tissu, sort_de_depart: 133, sorts: vec![116, 2136, 120, 10], portee: 30.0 }
    }
    fn zone() -> Zone {
        Zone { centre: (0.0, 0.0), palier: 1, ennemis: vec![299, 113], boss: vec![448], praticable: Vec::new() }
    }
    fn partie(graine: u64) -> Partie {
        Partie::nouvelle(Regles::default(), zone(), mage(), TablesDeButin::default(), EtatDuButin::default(), graine)
    }

    // TSK-1157 : un sort a la fois (recharge globale), le plus ancien pret d'abord, et chaque sort
    // appris prend le profil de son rang dans le modele (le troisieme touche quatre cibles).

    /// TSK-1190 C04 : un boss avec des sorts les lance sur le heros proche (evenement et degats) ; un boss
    /// sans sort n'en lance pas.
    #[test]
    fn un_boss_lance_ses_sorts() {
        let mut p = partie(1);
        p.prochaine_apparition = f32::INFINITY;
        p.sorts_de_boss.insert(448, vec![6730, 6016]);
        let mut ev = Vec::new();
        p.apparaitre_en(448, (p.heros.position.0 + 5.0, p.heros.position.1), true, false, false, &mut ev);
        let sorts: Vec<u32> = (0..80).flat_map(|_| p.avancer(0.1, (0.0, 0.0))).filter_map(|e| if let Evenement::SortEnnemi { sort, .. } = e { Some(sort) } else { None }).collect();
        assert!(!sorts.is_empty() && sorts.iter().all(|s| [6730, 6016].contains(s)), "{sorts:?}");
        let mut q = partie(1);
        q.prochaine_apparition = f32::INFINITY;
        q.apparaitre_en(299, (q.heros.position.0 + 5.0, q.heros.position.1), true, false, false, &mut ev);
        assert!(!(0..80).flat_map(|_| q.avancer(0.1, (0.0, 0.0))).any(|e| matches!(e, Evenement::SortEnnemi { .. })));
    }

    /// TSK-1189 C04 : un objet equipe change le heros : vie, degats, cadence, cibles, et (TSK-1157 Q4)
    /// zone.
    #[test]
    fn un_objet_equipe_change_le_heros() {
        use crate::survie::butin::{Affixe, Emplacement, Objet, Rarete};
        let mut p = partie(1);
        let (vie, degats, cadence) = (p.heros.vie_max, p.heros.degats, p.heros.cadence);
        let o = Objet {
            emplacement: Emplacement::Arme,
            rarete: Rarete::Epique,
            niveau: 10,
            affixes: vec![(Affixe::Vie, 20.0), (Affixe::DegatsPourcent, 10.0), (Affixe::Recharge, 10.0), (Affixe::CibleSupplementaire, 1.0), (Affixe::Zone, 5.0)],
            ensemble: None,
            legendaire: None,
        };
        p.equiper_le_heros(&o);
        assert_eq!(p.heros.zone, 5.0);
        assert_eq!(p.heros.vie_max, vie + 20.0);
        assert!((p.heros.degats - degats * 1.1).abs() < 1e-5);
        assert!((p.heros.cadence - cadence * 0.9).abs() < 1e-5);
        assert_eq!(p.heros.cibles_bonus, 1);
    }
    /// Un ennemi immobile, invulnerable en pratique (vie enorme), a `d` m du heros.
    fn cible_a(p: &mut Partie, d: f32, boss: bool) -> u32 {
        let mut ev = Vec::new();
        let h = p.heros.position;
        p.apparaitre_en(299, (h.0 + d, h.1), boss, false, false, &mut ev);
        let e = p.ennemis.last_mut().unwrap();
        e.vie = 1e5;
        e.vie_max = 1e5;
        e.vitesse = 0.0;
        e.id
    }

    fn objet(affixes: Vec<(crate::survie::butin::Affixe, f32)>) -> Objet {
        use crate::survie::butin::{Emplacement, Rarete};
        Objet { emplacement: Emplacement::Arme, rarete: Rarete::Epique, niveau: 200, affixes, ensemble: None, legendaire: None }
    }

    /// TSK-1446 C04 : changer d'arme en partie : les apports de l'ancienne partent, ceux de la nouvelle
    /// arrivent, les cartes deja prises restent ; revenir a l'ancienne rend le heros d'avant.
    #[test]
    fn changer_d_equipement_en_partie() {
        use crate::survie::butin::Affixe::*;
        let mut p = partie(3);
        let epee = objet(vec![(DegatsPourcent, 10.0), (Vie, 12.0), (Zone, 10.0)]);
        let hache = objet(vec![(Critique, 10.0), (Vie, 2.0)]);
        p.equiper_le_heros(&epee);
        p.heros.vitesse *= 1.08; // une carte Celerite
        let avant = p.heros.clone();
        p.changer_d_equipement(std::slice::from_ref(&epee), std::slice::from_ref(&hache));
        assert!((p.heros.degats - 1.0).abs() < 1e-4, "degats de l'epee partis : {}", p.heros.degats);
        assert!((p.heros.vie_max - (avant.vie_max - 10.0)).abs() < 1e-3);
        assert!((p.heros.critique - (avant.critique + 0.10)).abs() < 1e-4);
        assert_eq!(p.heros.zone, 0.0);
        assert!((p.heros.vitesse - avant.vitesse).abs() < 1e-5, "la carte reste");
        p.changer_d_equipement(std::slice::from_ref(&hache), std::slice::from_ref(&epee));
        for (x, y) in [(p.heros.degats, avant.degats), (p.heros.vie_max, avant.vie_max), (p.heros.critique, avant.critique), (p.heros.zone, avant.zone)] {
            assert!((x - y).abs() < 1e-3, "{x} != {y}");
        }
    }

    fn sans_apparition(mut p: Partie) -> Partie {
        p.prochaine_apparition = f32::INFINITY;
        p.calendrier.clear();
        p.heros.critique = 0.0;
        p
    }

    /// TSK-1157 Q1 : Maitrise, +10 % de degats du sort, et de lui seul.
    #[test]
    fn la_maitrise_ajoute_dix_pour_cent_au_sort() {
        let premier_coup = |maitrises: Vec<u32>| {
            let mut p = sans_apparition(partie(3));
            p.maitrises = maitrises;
            cible_a(&mut p, 10.0, false);
            p.avancer(0.1, (0.0, 0.0)).into_iter().find_map(|e| if let Evenement::Degats { montant, sort: 133, .. } = e { Some(montant) } else { None }).unwrap()
        };
        let (sans, avec, autre) = (premier_coup(vec![]), premier_coup(vec![133]), premier_coup(vec![116]));
        assert_eq!((sans, avec, autre), (20, 22, 20));
    }

    /// TSK-1157 Q1 : Eveil (sort connu au depart, rang 1 ; sort de depart rang 2), Apogee (rang 6),
    /// Choix (4 cartes), Second souffle (vie en plus), Relance (une par partie).
    #[test]
    fn les_noeuds_de_l_arbre_changent_la_partie() {
        use crate::survie::arbre::{effets, Noeud};
        let mut achetes = std::collections::BTreeSet::new();
        for n in [Noeud::Maitrise(0), Noeud::Eveil(0), Noeud::Apogee(0), Noeud::Maitrise(2), Noeud::Eveil(2), Noeud::Choix, Noeud::Relance, Noeud::SecondSouffle] {
            achetes.insert(n.code());
        }
        let mut p = sans_apparition(partie(5));
        let vie = p.heros.vie_max;
        p.appliquer_l_arbre(&effets(&achetes, &mage()));
        assert_eq!(p.heros.sorts.iter().map(|s| (s.sort, s.rang, s.profil)).collect::<Vec<_>>(), vec![(133, 2, 0), (2136, 1, 2)], "Eveil : depart rang 2, Trait de feu connu");
        assert!((p.heros.vie_max - vie * 1.05).abs() < 1e-3, "une branche complete (la 0) : +5 %");
        assert_eq!((p.rang_max_de(133), p.rang_max_de(2136)), (6, 5), "Apogee sur le seul sort de depart");
        assert_eq!(p.relances, 1);
        // Choix : quatre cartes ; Apogee : le sort de depart s'ameliore jusqu'au rang 6.
        p.heros.xp = 1000;
        cible_a(&mut p, 200.0, false);
        p.avancer(0.01, (0.0, 0.0));
        let Phase::ChoixDeCartes(cartes) = p.phase.clone() else { panic!("{:?}", p.phase) };
        assert_eq!(cartes.len(), 4);
        // Relance : de nouvelles cartes, une fois.
        assert_eq!(p.relancer().map(|c| c.len()), Some(4));
        assert_eq!(p.relances, 0);
        assert!(p.relancer().is_none(), "une seule relance par partie");
        p.heros.sorts[0].rang = 5;
        p.phase = Phase::ChoixDeCartes(vec![Carte::Ameliorer(133)]);
        assert!(p.choisir(0));
        assert_eq!(p.heros.sorts[0].rang, 6);
        assert!(!p.tirer_cartes().contains(&Carte::Ameliorer(133)), "rang 6 : plus d'amelioration");
        assert!(p.relancer().is_none(), "hors du choix");
    }

    /// TSK-1157 Q1 : sans arbre, rang 5 au plus et trois cartes, aucune relance.
    #[test]
    fn sans_arbre_rien_ne_change() {
        let mut p = partie(5);
        p.appliquer_l_arbre(&Default::default());
        assert_eq!((p.rang_max_de(133), p.regles.cartes_par_niveau, p.relances, p.heros.sorts.len()), (5, 3, 0, 1));
        p.phase = Phase::ChoixDeCartes(vec![Carte::Vie]);
        assert!(p.relancer().is_none());
    }

    /// TSK-1157 Q4 : Zone : cibles x (1 + v/100) pour un sort a plusieurs cibles seulement ; plafond par
    /// objet (25, sous le plafond x 6 des valeurs : 24) et total (60).
    #[test]
    fn l_affixe_zone_multiplie_les_cibles_avec_ses_plafonds() {
        use crate::survie::butin::Affixe;
        let mut p = partie(1);
        p.equiper_le_heros(&objet(vec![(Affixe::Zone, 20.0)]));
        assert_eq!(p.heros.zone, 20.0);
        let blizzard = SortActif { sort: 10, rang: 1, pret_dans: 0.0, profil: 3 };
        let boule = SortActif { sort: 133, rang: 1, pret_dans: 0.0, profil: 0 };
        assert_eq!(p.cibles_du_sort(&blizzard), 7, "6 x 1,2 = 7,2 arrondi a 7");
        assert_eq!(p.cibles_du_sort(&boule), 1, "Boule de feu n'est pas un sort de zone");
        p.equiper_le_heros(&objet(vec![(Affixe::Zone, 80.0)]));
        assert_eq!(p.heros.zone, 44.0, "80 borne a 24 (facteur x 6), sous 25 par objet");
        p.equiper_le_heros(&objet(vec![(Affixe::Zone, 24.0)]));
        assert_eq!(p.heros.zone, ZONE_MAX, "total plafonne a 60");
        assert_eq!(p.cibles_du_sort(&blizzard), 10, "6 x 1,6 = 9,6 arrondi a 10");
        p.heros.cibles_bonus = 1;
        assert_eq!(p.cibles_du_sort(&blizzard), 11);
    }

    /// TSK-1157 Q4 : Duree : 60 % des degats d'un sort durable en effet de 6 s (4 tics de 1,5 s) ;
    /// +v % de duree et de degats ; plafonds 30 par objet (24 sous le facteur x 6), 100 en tout.
    #[test]
    fn l_affixe_duree_allonge_l_effet_des_sorts_durables() {
        use crate::survie::butin::Affixe;
        // Demoniste : Trait de l'ombre (686, direct) et Corruption (172, durable).
        let demoniste = || {
            let m = crate::survie::session::modele_de_classe(9);
            let mut p = sans_apparition(Partie::nouvelle(Regles::default(), zone(), m, TablesDeButin::default(), EtatDuButin::default(), 4));
            p.heros.sorts = vec![SortActif { sort: 172, rang: 1, pret_dans: 0.0, profil: 1 }];
            p
        };
        let jouer = |p: &mut Partie, s: f32| {
            let mut v = Vec::new();
            for _ in 0..(s / 0.1).round() as usize {
                v.extend(p.avancer(0.1, (0.0, 0.0)));
            }
            v
        };
        let mut p = demoniste();
        let id = cible_a(&mut p, 10.0, false);
        let ev = jouer(&mut p, 0.1);
        // Profil 1 : 40 de degats ; 40 % tout de suite (16), 24 en effet.
        assert!(ev.iter().any(|e| matches!(e, Evenement::Degats { montant: 16, sort: 172, .. })), "{ev:?}");
        p.heros.sorts[0].pret_dans = f32::INFINITY;
        let tics: Vec<u32> = jouer(&mut p, 7.0).into_iter().filter_map(|e| if let Evenement::Tic { cible, montant, sort: 172 } = e { assert_eq!(cible, id); Some(montant) } else { None }).collect();
        assert_eq!(tics, vec![6, 6, 6, 6], "4 tics de 6 sur 6 s");
        assert!(p.ennemis[0].effets.is_empty());

        // Duree +100 % (plafond) : 48 en 8 tics sur 12 s.
        let mut p = demoniste();
        for _ in 0..5 {
            p.equiper_le_heros(&objet(vec![(Affixe::Duree, 50.0)]));
        }
        assert_eq!(p.heros.duree, DUREE_MAX, "24 par objet (facteur x 6), 100 en tout");
        cible_a(&mut p, 10.0, false);
        jouer(&mut p, 0.1);
        p.heros.sorts[0].pret_dans = f32::INFINITY;
        let tics: Vec<u32> = jouer(&mut p, 13.0).into_iter().filter_map(|e| if let Evenement::Tic { montant, .. } = e { Some(montant) } else { None }).collect();
        assert_eq!(tics, vec![6; 8]);

        // Un objet a +30 % est borne a 24 (facteur x 6, sous 30 par objet) ; un sort direct ne pose rien.
        let mut p = demoniste();
        p.equiper_le_heros(&objet(vec![(Affixe::Duree, 30.0)]));
        assert_eq!(p.heros.duree, 24.0);
        p.heros.sorts = vec![SortActif { sort: 686, rang: 1, pret_dans: 0.0, profil: 0 }];
        cible_a(&mut p, 10.0, false);
        let ev = jouer(&mut p, 3.0);
        assert!(ev.iter().all(|e| !matches!(e, Evenement::Tic { .. })) && p.ennemis[0].effets.is_empty());
    }

    /// TSK-1157 Q4 : Epines : renvoi de v % des coups de melee recus (avant l'armure), moitie contre un
    /// boss ; plafonds 10 par objet et 35 en tout.
    #[test]
    fn l_affixe_epines_renvoie_les_coups_de_melee() {
        use crate::survie::butin::Affixe;
        let mut p = sans_apparition(partie(2));
        p.heros.sorts.clear();
        p.banc = true;
        p.equiper_le_heros(&objet(vec![(Affixe::Epines, 15.0)]));
        assert_eq!(p.heros.epines, EPINES_PAR_OBJET);
        for _ in 0..4 {
            p.equiper_le_heros(&objet(vec![(Affixe::Epines, 10.0)]));
        }
        assert_eq!(p.heros.epines, EPINES_MAX);
        let commun = cible_a(&mut p, 1.0, false);
        let boss = cible_a(&mut p, 1.0, true);
        let ev = p.avancer(0.1, (0.0, 0.0));
        let renvoi = |id: u32| ev.iter().find_map(|e| if let Evenement::Tic { cible, montant, sort: SORT_DES_EPINES } = e { (*cible == id).then_some(*montant) } else { None });
        // Commun : 6 de degats x 35 % = 2,1 ; boss : 15 x 35 % / 2 = 2,625.
        assert_eq!((renvoi(commun), renvoi(boss)), (Some(2), Some(3)));
        assert!((p.ennemis[0].vie_max - p.ennemis[0].vie - 6.0 * 0.35).abs() < 1e-1);
        assert!((p.ennemis[1].vie_max - p.ennemis[1].vie - 15.0 * 0.35 * 0.5).abs() < 1e-1);
        // Sans Epines, rien n'est renvoye.
        let mut q = sans_apparition(partie(2));
        q.heros.sorts.clear();
        cible_a(&mut q, 1.0, false);
        assert!(!q.avancer(0.1, (0.0, 0.0)).iter().any(|e| matches!(e, Evenement::Tic { .. })));
    }

    /// TSK-1157 Q1 : les boss intermediaires vaincus sont comptes (le final a part).
    #[test]
    fn les_boss_vaincus_sont_comptes() {
        let mut p = sans_apparition(partie(2));
        let mut ev = Vec::new();
        let h = p.heros.position;
        p.apparaitre_en(448, (h.0 + 5.0, h.1), true, false, false, &mut ev);
        p.apparaitre_en(448, (h.0 + 6.0, h.1), true, true, false, &mut ev);
        p.apparaitre_en(299, (h.0 + 7.0, h.1), false, false, true, &mut ev);
        for e in &mut p.ennemis {
            e.vie = 0.0;
        }
        p.avancer(0.01, (0.0, 0.0));
        assert_eq!((p.boss_vaincus, p.phase.clone()), (1, Phase::Victoire));
    }

    #[test]
    fn les_sorts_tournent_un_par_recharge_globale() {
        let mut p = partie_d_evenements(&[r#"{ "a": 0, "type": "meute", "nombre": 8 }"#]);
        p.heros.vie = 1e9;
        p.heros.vie_max = 1e9;
        p.heros.sorts.push(SortActif { sort: 116, rang: 1, pret_dans: 0.0, profil: 1 });
        p.heros.sorts.push(SortActif { sort: 2136, rang: 1, pret_dans: 0.0, profil: 2 });
        for e in &mut p.ennemis {
            e.vie = 1e9;
        }
        let mut lances = Vec::new();
        for _ in 0..40 {
            let ev = p.avancer(0.1, (0.0, 0.0));
            for e in &mut p.ennemis {
                e.vie = 1e9;
            }
            let mut sorts: Vec<u32> = ev.iter().filter_map(|e| if let Evenement::Degats { sort, .. } = e { Some(*sort) } else { None }).collect();
            sorts.dedup();
            assert!(sorts.len() <= 1, "deux sorts dans le meme pas : {sorts:?}");
            lances.extend(sorts);
        }
        // En 4 s : chaque sort est parti, le sort de base plusieurs fois.
        for s in [133, 116, 2136] {
            assert!(lances.contains(&s), "{s} jamais lance : {lances:?}");
        }
        assert!(lances.iter().filter(|s| **s == 133).count() >= 3, "{lances:?}");
        assert_eq!(SortActif { sort: 2136, rang: 1, pret_dans: 0.0, profil: 2 }.cibles(), 4);
        // Apprendre par carte : profil du rang dans le modele (2136 est le 2e sort appris, profil 2).
        let mut q = partie(1);
        q.phase = Phase::ChoixDeCartes(vec![Carte::Apprendre(2136)]);
        assert!(q.choisir(0));
        assert_eq!(q.heros.sorts.last().map(|s| s.profil), Some(2));
    }

    // --- TSK-1047 : chaque type d'evenement, sans fenetre ---

    fn prevu(json: &str) -> EvenementPrevu {
        EvenementPrevu::lire(json).unwrap()
    }

    /// Une partie sans apparitions courantes ni boss du calendrier : seuls les evenements agissent.
    fn partie_d_evenements(liste: &[&str]) -> Partie {
        let mut p = partie(3);
        p.prochaine_apparition = f32::INFINITY;
        p.calendrier.clear();
        p.programmer(liste.iter().map(|j| prevu(j)).collect());
        p
    }

    fn apparus(ev: &[Evenement]) -> Vec<(u32, Point, bool)> {
        ev.iter().filter_map(|e| if let Evenement::Apparu { entree, position, boss, .. } = e { Some((*entree, *position, *boss)) } else { None }).collect()
    }

    #[test]
    fn un_evenement_attend_son_instant_et_ne_joue_qu_une_fois() {
        let mut p = partie_d_evenements(&[r#"{ "a": 10, "type": "meute", "nombre": 5 }"#]);
        assert!(apparus(&p.avancer(9.0, (0.0, 0.0))).is_empty());
        assert_eq!(apparus(&p.avancer(1.0, (0.0, 0.0))).len(), 5);
        assert!(apparus(&p.avancer(1.0, (0.0, 0.0))).is_empty());
    }

    #[test]
    fn toutes_les_repete_l_evenement() {
        let mut p = partie_d_evenements(&[r#"{ "a": 1, "type": "meute", "nombre": 2, "toutes_les": 10 }"#]);
        let mut n = 0;
        for _ in 0..31 {
            n += apparus(&p.avancer(1.0, (0.0, 0.0))).len();
        }
        assert_eq!(n, 2 * 4, "a 1, 11, 21 et 31 s");
    }

    #[test]
    fn les_formations_ont_leur_forme() {
        let h = (0.0, 0.0);
        // Nuee : tous a 25 m du heros.
        let mut p = partie_d_evenements(&[r#"{ "a": 0, "type": "nuee", "nombre": 12 }"#]);
        let a = apparus(&p.avancer(0.1, h));
        assert_eq!(a.len(), 12);
        assert!(a.iter().all(|(_, q, _)| (distance(*q, h) - 25.0).abs() < 0.01));
        // Mur : 16 ennemis alignes, a 2 m les uns des autres, front de 30 m.
        let mut p = partie_d_evenements(&[r#"{ "a": 0, "type": "mur", "nombre": 16 }"#]);
        let a = apparus(&p.avancer(0.1, h));
        assert_eq!(a.len(), 16);
        assert!((distance(a[0].1, a[15].1) - 30.0).abs() < 0.01, "largeur du front");
        assert!((distance(a[0].1, a[1].1) - 2.0).abs() < 0.01);
        // Ruee : en file, de 35 m vers l'exterieur.
        let mut p = partie_d_evenements(&[r#"{ "a": 0, "type": "ruee", "nombre": 6 }"#]);
        let d: Vec<f32> = apparus(&p.avancer(0.1, h)).iter().map(|(_, q, _)| distance(*q, h)).collect();
        assert!((d[0] - 35.0).abs() < 0.01 && (d[5] - 47.5).abs() < 0.01, "{d:?}");
        // Meute : serree (6 m au plus entre deux membres).
        let mut p = partie_d_evenements(&[r#"{ "a": 0, "type": "meute", "nombre": 8 }"#]);
        let a = apparus(&p.avancer(0.1, h));
        assert!(a.iter().all(|x| a.iter().all(|y| distance(x.1, y.1) <= 6.0)));
    }

    #[test]
    fn l_entree_imposee_et_le_plafond_d_ennemis_sont_respectes() {
        let mut p = partie_d_evenements(&[r#"{ "a": 0, "type": "nuee", "nombre": 200, "entree": 299 }"#]);
        let a = apparus(&p.avancer(0.1, (0.0, 0.0)));
        assert_eq!(a.len(), p.regles.vivants_max, "plafond");
        assert!(a.iter().all(|(e, _, _)| *e == 299));
    }

    /// TSK-1427 : avec une aire praticable (instance), toute apparition (courante, boss, nuee d'un
    /// evenement) se pose sur un de ses points.
    #[test]
    fn les_apparitions_se_posent_sur_l_aire_praticable() {
        // Un couloir en L : y = 0 de x = 0 a 60, puis x = 60 de y = 0 a 60 (pas de 3 m).
        let mut couloir: Vec<Point> = (0..=20).map(|i| (i as f32 * 3.0, 0.0)).collect();
        couloir.extend((1..=20).map(|j| (60.0, j as f32 * 3.0)));
        let mut p = partie_d_evenements(&[r#"{ "a": 1, "type": "nuee", "nombre": 12 }"#]);
        p.zone.praticable = couloir.clone();
        p.prochaine_apparition = 0.0;
        let mut vus = Vec::new();
        for _ in 0..200 {
            vus.extend(apparus(&p.avancer(0.1, (0.0, 0.0))));
            if matches!(p.phase, Phase::ChoixDeCartes(_)) {
                p.choisir(0);
            }
        }
        assert!(vus.len() > 10, "{} apparitions", vus.len());
        assert!(vus.iter().all(|(_, q, _)| couloir.contains(q)), "hors du couloir : {:?}", vus.iter().filter(|(_, q, _)| !couloir.contains(q)).collect::<Vec<_>>());
        // Sans aire praticable, la nuee est un cercle de 25 m (hors du couloir).
        let mut libre = partie_d_evenements(&[r#"{ "a": 0, "type": "nuee", "nombre": 12 }"#]);
        assert!(apparus(&libre.avancer(0.1, (0.0, 0.0))).iter().any(|(_, q, _)| !couloir.contains(q)));
    }

    /// TSK-1427 suite : grille de 3 m de 11 x 10 cellules, mur en x = 5 de j = 0 a `haut_du_mur` - 1.
    fn grille_avec_un_mur(haut_du_mur: i32) -> crate::survie::chemin::Grille {
        let mut g = crate::survie::chemin::Grille::nouvelle((0.0, 0.0), 3.0);
        let mur = |i: i32, j: i32| i == 5 && j < haut_du_mur;
        for i in 0..11 {
            for j in 0..10 {
                if !mur(i, j) {
                    g.ajouter((i, j), 0.0);
                    if i > 0 && !mur(i - 1, j) {
                        g.lier((i - 1, j), (i, j));
                    }
                    if j > 0 && !mur(i, j - 1) {
                        g.lier((i, j - 1), (i, j));
                    }
                }
            }
        }
        g
    }

    /// TSK-1427 suite (« Oui contourner ») : un ennemi derriere un mur le contourne par l'ouverture :
    /// un `Trajet` a plusieurs points, aucune position dans le mur, et il finit au contact du heros.
    #[test]
    fn les_ennemis_contournent_un_mur() {
        let mut p = partie(1);
        p.prochaine_apparition = f32::INFINITY;
        p.heros.position = (27.0, 0.0);
        p.zone.centre = (15.0, 15.0);
        p.navigation = Some(crate::survie::chemin::Navigation::nouvelle(grille_avec_un_mur(9)));
        let mut ev = Vec::new();
        p.apparaitre_en(299, (3.0, 0.0), false, false, false, &mut ev);
        p.heros.vie = 1e9;
        p.heros.vie_max = 1e9;
        p.ennemis[0].vie = 1e9;
        let mut trajets = 0;
        let mut positions = Vec::new();
        for _ in 0..200 {
            for e in p.avancer(0.1, (0.0, 0.0)) {
                match e {
                    Evenement::Trajet { points, .. } => {
                        trajets += 1;
                        assert!(points.len() >= 3, "un detour : {points:?}");
                    }
                    Evenement::Suit { position, .. } | Evenement::Deplace { position, .. } => positions.push(position),
                    _ => {}
                }
            }
            if matches!(p.phase, Phase::ChoixDeCartes(_)) {
                p.choisir(0);
            }
        }
        assert!(trajets >= 1);
        // Aucune position dans le mur (cellules x = 5, y < 9 : de 13,5 a 16,5 m en x, sous 25,5 m en y).
        for q in &positions {
            assert!(!((13.5..16.5).contains(&q.0) && q.1 < 25.5), "dans le mur : {q:?}");
        }
        assert!(positions.iter().any(|q| q.1 > 25.0), "par l'ouverture en haut");
        assert!(distance(p.ennemis[0].position, p.heros.position) <= PORTEE_DE_MELEE + 0.01, "au contact : {:?}", p.ennemis[0].position);
    }

    /// TSK-1427 suite : sans passage (mur plein), l'ennemi reste sur place : ni trajet, ni deplacement.
    #[test]
    fn sans_chemin_l_ennemi_reste_sur_place() {
        let mut p = partie(1);
        p.prochaine_apparition = f32::INFINITY;
        p.heros.position = (27.0, 0.0);
        p.navigation = Some(crate::survie::chemin::Navigation::nouvelle(grille_avec_un_mur(10)));
        let mut ev = Vec::new();
        p.apparaitre_en(299, (3.0, 0.0), false, false, false, &mut ev);
        p.ennemis[0].vie = 1e9;
        let mut bouge = false;
        for _ in 0..50 {
            bouge |= p.avancer(0.1, (0.0, 0.0)).iter().any(|e| matches!(e, Evenement::Trajet { .. } | Evenement::Deplace { .. } | Evenement::Suit { .. }));
        }
        assert!(!bouge);
        assert_eq!(p.ennemis[0].position, (3.0, 0.0));
    }

    /// TSK-1427 suite : en ligne droite libre (meme salle), la charge reste celle d'avant (`Deplace`).
    #[test]
    fn en_ligne_droite_libre_la_charge_est_directe() {
        let mut p = partie(1);
        p.prochaine_apparition = f32::INFINITY;
        p.heros.position = (27.0, 27.0);
        p.navigation = Some(crate::survie::chemin::Navigation::nouvelle(grille_avec_un_mur(9)));
        let mut ev = Vec::new();
        p.apparaitre_en(299, (21.0, 3.0), false, false, false, &mut ev);
        let e = p.avancer(0.1, (0.0, 0.0));
        assert!(e.iter().any(|e| matches!(e, Evenement::Deplace { .. })) && !e.iter().any(|e| matches!(e, Evenement::Trajet { .. })));
    }

    /// TSK-1427 suite : budget par pas : 40 ennemis derriere le mur, au plus `TRAJETS_PAR_PAS` trajets par
    /// pas ; les autres prennent le leur aux pas suivants.
    #[test]
    fn le_recalcul_des_chemins_est_borne_par_pas() {
        let mut p = partie(1);
        p.prochaine_apparition = f32::INFINITY;
        p.heros.position = (27.0, 0.0);
        p.navigation = Some(crate::survie::chemin::Navigation::nouvelle(grille_avec_un_mur(9)));
        let mut ev = Vec::new();
        for k in 0..40 {
            p.apparaitre_en(299, (3.0 * (k % 4) as f32, 3.0 * (k / 4) as f32 * 0.5), false, false, false, &mut ev);
        }
        let mut total = 0;
        for _ in 0..4 {
            let n = p.avancer(0.05, (0.0, 0.0)).iter().filter(|e| matches!(e, Evenement::Trajet { .. })).count();
            assert!(n <= crate::survie::chemin::TRAJETS_PAR_PAS, "{n}");
            total += n;
        }
        assert!(total >= 30, "{total}");
    }

    #[test]
    fn les_apparitions_restent_dans_l_aire() {
        let mut p = partie_d_evenements(&[r#"{ "a": 0, "type": "ruee", "nombre": 30 }"#]);
        p.heros.position = (80.0, 0.0);
        let a = apparus(&p.avancer(0.1, (0.0, 0.0)));
        assert!(a.iter().all(|(_, q, _)| distance(*q, p.zone.centre) <= p.regles.rayon_aire + 0.01));
    }

    #[test]
    fn boss_final_et_calendrier_remplace() {
        let mut p = partie(3);
        p.prochaine_apparition = f32::INFINITY;
        p.programmer(vec![prevu(r#"{ "a": 5, "type": "boss", "final": true, "entree": 448 }"#)]);
        assert!(p.calendrier_des_boss().is_empty(), "une liste avec boss remplace le calendrier");
        let ev = p.avancer(5.0, (0.0, 0.0));
        assert!(ev.iter().any(|e| matches!(e, Evenement::BossAnnonce { entree: 448, final_: true, .. })));
        assert!(p.ennemis.iter().any(|e| e.final_ && e.entree == 448));
        // Sans boss dans la liste, le calendrier par defaut reste.
        let mut q = partie(3);
        q.programmer(vec![prevu(r#"{ "a": 5, "type": "meute" }"#)]);
        assert_eq!(q.calendrier_des_boss().len(), 5);
    }

    #[test]
    fn la_mort_d_un_gardien_ouvre_un_coffre() {
        let mut p = partie_d_evenements(&[r#"{ "a": 0, "type": "gardien" }"#]);
        let a = apparus(&p.avancer(0.1, (0.0, 0.0)));
        assert_eq!(a.len(), 1);
        assert!(a[0].2, "le client le voit comme un elite");
        assert!(p.ennemis[0].gardien && !p.ennemis[0].boss);
        p.ennemis[0].vie = 0.0;
        let ev = p.avancer(0.1, (0.0, 0.0));
        assert!(ev.iter().any(|e| matches!(e, Evenement::Mort { xp: 10, .. })));
        assert!(p.or_ > 0, "TSK-1189 C02 : un ennemi vaincu rapporte de l'or");
        assert!(ev.iter().any(|e| matches!(e, Evenement::Coffre { .. })));
    }

    #[test]
    fn coffre_aimant_et_banniere() {
        let mut p = partie_d_evenements(&[
            r#"{ "a": 0, "type": "coffre" }"#,
            r#"{ "a": 1, "type": "aimant", "texte": "Le butin vient a vous." }"#,
            r#"{ "a": 2, "type": "banniere", "texte": "Tenez bon !" }"#,
        ]);
        assert!(p.avancer(0.1, (0.0, 0.0)).iter().any(|e| matches!(e, Evenement::Coffre { .. })));
        p.orbes = vec![((60.0, 0.0), 3), ((0.0, -70.0), 4)];
        let xp_avant = p.heros.xp;
        let ev = p.avancer(1.0, (0.0, 0.0));
        assert!(ev.contains(&Evenement::Annonce { texte: "Le butin vient a vous.".into() }));
        assert!(p.orbes.is_empty(), "les orbes lointaines sont ramassees");
        assert!(p.heros.xp > xp_avant || p.heros.niveau > 1, "l'experience est gagnee");
        if matches!(p.phase, Phase::ChoixDeCartes(_)) {
            assert!(p.choisir(0));
        }
        let ev = p.avancer(1.0, (0.0, 0.0));
        assert_eq!(ev, vec![Evenement::Annonce { texte: "Tenez bon !".into() }]);
    }

    #[test]
    fn un_evenement_du_mj_part_de_maintenant() {
        let mut p = partie_d_evenements(&[]);
        p.avancer(100.0, (0.0, 0.0));
        p.ajouter(prevu(r#"{ "a": 3, "type": "meute", "nombre": 4 }"#));
        assert!(apparus(&p.avancer(2.0, (0.0, 0.0))).is_empty());
        assert_eq!(apparus(&p.avancer(1.0, (0.0, 0.0))).len(), 4);
    }

    #[test]
    fn le_fichier_livre_se_joue_jusqu_a_la_fin() {
        let mut p = partie(11);
        p.programmer(crate::survie::evenements::Evenements::lire(crate::survie::evenements::PAR_DEFAUT).unwrap().pour_la_zone(1));
        let ev = jouer(&mut p, 1000.0);
        assert!(ev.iter().any(|e| matches!(e, Evenement::Annonce { .. })));
        assert!(matches!(p.phase, Phase::Victoire | Phase::Defaite), "{:?}", p.phase);
    }

    /// Fait jouer la partie : choix de la premiere carte a chaque niveau ; le joueur marche vers
    /// l'orbe d'experience la plus proche (sinon reste sur place).
    fn jouer(p: &mut Partie, secondes: f32) -> Vec<Evenement> {
        let mut tous = Vec::new();
        let mut t = 0.0;
        while t < secondes && matches!(p.phase, Phase::EnCours | Phase::ChoixDeCartes(_)) {
            if matches!(p.phase, Phase::ChoixDeCartes(_)) {
                assert!(p.choisir(0));
            }
            let h = p.heros.position;
            let cible = p.orbes.iter().map(|o| o.0).min_by(|a, b| distance(*a, h).total_cmp(&distance(*b, h)));
            let direction = cible.map_or((0.0, 0.0), |c| (c.0 - h.0, c.1 - h.1));
            tous.extend(p.avancer(0.1, direction));
            t += 0.1;
        }
        tous
    }

    #[test]
    fn la_partie_fait_apparaitre_frappe_tue_et_fait_monter_de_niveau() {
        let mut p = partie(1);
        let ev = jouer(&mut p, 60.0);
        let apparus = ev.iter().filter(|e| matches!(e, Evenement::Apparu { .. })).count();
        let morts = ev.iter().filter(|e| matches!(e, Evenement::Mort { .. })).count();
        assert!(apparus >= 40, "apparitions en une minute : {apparus}");
        assert_ne!(p.phase, Phase::Defaite, "un mage qui ramasse tient la premiere minute");
        assert!(morts > 0 && p.tues as usize == morts);
        assert!(ev.iter().any(|e| matches!(e, Evenement::NiveauGagne { .. })), "au moins un niveau en une minute");
        assert!(p.heros.niveau >= 2);
        assert!(ev.iter().any(|e| matches!(e, Evenement::Degats { sort: 133, .. })), "le sort de depart est lance seul");
    }

    #[test]
    fn la_meme_graine_rejoue_la_meme_partie() {
        let (mut a, mut b) = (partie(9), partie(9));
        assert_eq!(jouer(&mut a, 30.0), jouer(&mut b, 30.0));
    }

    #[test]
    fn le_heros_ne_quitte_pas_l_aire() {
        let mut p = partie(2);
        p.zone.ennemis.clear();
        let mut refus = 0;
        for _ in 0..300 {
            refus += p.avancer(0.1, (1.0, 0.0)).iter().filter(|e| matches!(e, Evenement::SortieRefusee)).count();
        }
        assert!(distance(p.heros.position, (0.0, 0.0)) <= p.regles.rayon_aire + 1e-3);
        assert!(refus > 0, "le bord est atteint et la sortie refusee");
    }

    #[test]
    fn le_plafond_d_ennemis_vivants_est_tenu() {
        let mut p = partie(3);
        p.regles.vivants_max = 25;
        p.heros.sorts.clear(); // personne ne meurt
        p.heros.vie = 1e9;
        p.heros.vie_max = 1e9;
        for _ in 0..1200 {
            p.avancer(0.1, (0.0, 0.0));
            assert!(p.ennemis.len() <= 25 + 5, "boss en plus du plafond seulement");
        }
    }

    /// TSK-1188 : le chasseur tire automatiquement (sort 75) toutes les deux secondes ; le mage non.
    #[test]
    fn le_chasseur_tire_automatiquement() {
        let chasseur = crate::survie::session::modele_de_classe(3);
        let mut p = Partie::nouvelle(Regles::default(), zone(), chasseur, TablesDeButin::default(), EtatDuButin::default(), 3);
        p.banc = true;
        let tirs = jouer(&mut p, 20.0).iter().filter(|e| matches!(e, Evenement::Degats { sort: 75, .. })).count();
        assert!((5..=11).contains(&tirs), "{tirs} tirs en 20 s");
        let mut m = partie(3);
        m.banc = true;
        assert!(!jouer(&mut m, 20.0).iter().any(|e| matches!(e, Evenement::Degats { sort: 75, .. })));
    }

    /// TSK-1188 : au banc, le heros ne meurt pas et apprend seul tous les sorts de l'archetype.
    #[test]
    fn au_banc_le_heros_survit_et_apprend_tous_ses_sorts() {
        let mut p = partie(7);
        p.banc = true;
        let ev = jouer(&mut p, 600.0);
        assert_ne!(p.phase, Phase::Defaite);
        assert!(!ev.iter().any(|e| matches!(e, Evenement::Fin { victoire: false, .. })));
        assert!(ev.iter().any(|e| matches!(e, Evenement::HerosTouche { .. })), "le heros a bien ete frappe");
        let connus: Vec<u32> = p.heros.sorts.iter().map(|s| s.sort).collect();
        for s in p.modele.sorts.iter().take(p.regles.emplacements_de_sort - 1) {
            assert!(connus.contains(s), "sort {s} jamais appris : {connus:?}");
        }
        assert!(ev.iter().all(|e| !matches!(e, Evenement::NiveauGagne { cartes, .. } if !cartes.is_empty())), "aucune carte proposee au banc");
    }

    #[test]
    fn le_calendrier_annonce_quatre_boss_puis_le_final_et_le_final_tue_donne_la_victoire() {
        let mut p = partie(4);
        p.regles.duree_s = 50.0;
        p = Partie::nouvelle(p.regles.clone(), zone(), mage(), TablesDeButin::default(), EtatDuButin::default(), 4);
        assert_eq!(p.calendrier_des_boss().len(), 5);
        assert!(p.calendrier_des_boss().last().unwrap().1, "le dernier est le final");
        // Heros invulnerable et tres fort : la partie doit finir par la victoire.
        p.heros.vie = 1e9;
        p.heros.vie_max = 1e9;
        p.heros.degats = 200.0;
        let ev = jouer(&mut p, 120.0);
        let annonces = ev.iter().filter(|e| matches!(e, Evenement::BossAnnonce { .. })).count();
        assert_eq!(annonces, 5);
        assert_eq!(p.phase, Phase::Victoire);
        let coffres = ev.iter().filter(|e| matches!(e, Evenement::Coffre { .. })).count();
        assert_eq!(coffres, 5, "un coffre par boss, final compris");
        assert!(!p.objets_trouves.is_empty());
        assert!(matches!(ev.last(), Some(Evenement::Fin { victoire: true, .. })));
    }

    #[test]
    fn un_heros_sans_sort_finit_par_mourir() {
        let mut p = partie(5);
        p.heros.sorts.clear();
        let ev = jouer(&mut p, 600.0);
        assert_eq!(p.phase, Phase::Defaite);
        assert!(matches!(ev.last(), Some(Evenement::Fin { victoire: false, .. })));
    }

    #[test]
    fn les_cartes_apprennent_et_ameliorent_sans_depasser_les_limites() {
        let mut p = partie(6);
        p.phase = Phase::ChoixDeCartes(vec![Carte::Apprendre(116), Carte::Ameliorer(133), Carte::Vie]);
        assert!(p.choisir(0));
        assert_eq!(p.heros.sorts.len(), 2);
        for _ in 0..10 {
            p.phase = Phase::ChoixDeCartes(vec![Carte::Ameliorer(133)]);
            p.choisir(0);
        }
        assert_eq!(p.heros.sorts[0].rang, 5, "rang plafonne");
        assert!(!p.choisir(0), "hors du choix : sans effet");
        p.phase = Phase::ChoixDeCartes(vec![Carte::Vie]);
        assert!(!p.choisir(3), "indice hors des cartes");
        // Toutes les cartes tirees sont valides : pas d'amelioration au rang max, pas de sort deja connu.
        for _ in 0..200 {
            for c in p.tirer_cartes() {
                match c {
                    Carte::Ameliorer(s) => assert!(p.heros.sorts.iter().any(|x| x.sort == s && x.rang < 5)),
                    Carte::Apprendre(s) => assert!(!p.heros.sorts.iter().any(|x| x.sort == s)),
                    _ => {}
                }
            }
        }
    }
}
