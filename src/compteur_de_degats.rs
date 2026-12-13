//! TSK-972 -- compteur de degats et de soins natif, nourri par le meme flux que le journal de combat
//! (`JournalDeCombatStructure::a_emettre`, lu avant que `sync_lua_combat_log_system` ne le vide).
//! Segments : du premier coup a cinq secondes sans coup, nommes d'apres la premiere cible hostile ;
//! par acteur : degats, soins, surguerison, degats recus, coups, critiques, dix plus gros sorts.
//! Instantane vers l'etat Lua deux fois par seconde (`compteur_de_degats`), panneau `/dps`.

use std::collections::HashMap;

use bevy::prelude::*;
use quest3d_lua::api::combat_log::{Champ, EvenementDeCombat};
use quest3d_lua::state::{LigneDeCompteur, SegmentDeCombatLua};

use crate::journal_de_combat::JournalDeCombatStructure;

const FIN_DE_SEGMENT_S: f64 = 5.0;
const SEGMENTS_GARDES: usize = 20;

#[derive(Default, Clone)]
pub struct Agregat {
    pub degats: u64,
    pub soins: u64,
    pub surguerison: u64,
    pub degats_recus: u64,
    pub coups: u32,
    pub critiques: u32,
    pub par_sort: HashMap<String, u64>,
}

#[derive(Clone)]
pub struct Segment {
    pub nom: String,
    pub debut: f64,
    pub dernier_coup: f64,
    pub acteurs: HashMap<String, Agregat>,
}

#[derive(Resource, Default)]
pub struct CompteurDeDegats {
    pub courant: Option<Segment>,
    pub termines: Vec<Segment>,
    /// Total depuis le lancement (ou le dernier `reset`).
    pub total: Segment2,
    depuis_instantane: f32,
}

/// Le cumul global : memes acteurs, sans bornes de temps.
#[derive(Default, Clone)]
pub struct Segment2 {
    pub duree: f64,
    pub acteurs: HashMap<String, Agregat>,
}

fn nombre(c: Option<&Champ>) -> u64 {
    match c {
        Some(Champ::Nombre(n)) => n.max(0.0) as u64,
        _ => 0,
    }
}

fn vrai(c: Option<&Champ>) -> bool {
    matches!(c, Some(Champ::Booleen(true)) | Some(Champ::Nombre(_)) | Some(Champ::Texte(_)))
}

/// (degats, soins, surguerison, critique, nom du sort) lus d'un evenement, ou None s'il ne compte pas.
pub fn lire(e: &EvenementDeCombat) -> Option<(u64, u64, u64, bool, String)> {
    let c = &e.champs;
    let sort = |i: usize| match c.get(i) {
        Some(Champ::Texte(t)) => t.clone(),
        _ => "?".to_string(),
    };
    match e.sous_evenement.as_str() {
        "SWING_DAMAGE" => Some((nombre(c.first()), 0, 0, vrai(c.get(6)), "Melee".to_string())),
        "SPELL_DAMAGE" | "SPELL_PERIODIC_DAMAGE" | "RANGE_DAMAGE" | "DAMAGE_SHIELD" | "DAMAGE_SPLIT" => Some((nombre(c.get(3)), 0, 0, vrai(c.get(9)), sort(1))),
        "SPELL_HEAL" | "SPELL_PERIODIC_HEAL" => {
            let brut = nombre(c.get(3));
            let sur = nombre(c.get(4));
            Some((0, brut.saturating_sub(sur), sur, vrai(c.get(6)), sort(1)))
        }
        "ENVIRONMENTAL_DAMAGE" => Some((nombre(c.get(1)), 0, 0, false, "Environnement".to_string())),
        _ => None,
    }
}

fn ajouter(acteurs: &mut HashMap<String, Agregat>, e: &EvenementDeCombat, lu: &(u64, u64, u64, bool, String)) {
    let (degats, soins, surguerison, critique, sort) = lu;
    if let Some(source) = e.source.nom.as_deref().filter(|n| !n.is_empty()) {
        let a = acteurs.entry(source.to_string()).or_default();
        a.degats += degats;
        a.soins += soins;
        a.surguerison += surguerison;
        a.coups += 1;
        a.critiques += u32::from(*critique);
        *a.par_sort.entry(sort.clone()).or_default() += degats + soins;
    }
    if *degats > 0 {
        if let Some(cible) = e.cible.nom.as_deref().filter(|n| !n.is_empty()) {
            acteurs.entry(cible.to_string()).or_default().degats_recus += degats;
        }
    }
}

impl CompteurDeDegats {
    pub fn traiter(&mut self, e: &EvenementDeCombat) {
        let Some(lu) = lire(e) else { return };
        let t = e.horodatage;
        if self.courant.as_ref().is_some_and(|s| t - s.dernier_coup > FIN_DE_SEGMENT_S) {
            self.clore();
        }
        let courant = self.courant.get_or_insert_with(|| Segment {
            nom: e.cible.nom.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| "Combat".to_string()),
            debut: t,
            dernier_coup: t,
            acteurs: HashMap::new(),
        });
        courant.dernier_coup = t;
        ajouter(&mut courant.acteurs, e, &lu);
        ajouter(&mut self.total.acteurs, e, &lu);
    }

    /// Ferme le segment courant s'il est trop vieux (appele chaque trame avec l'horloge CLEU).
    pub fn vieillir(&mut self, maintenant: f64) {
        if self.courant.as_ref().is_some_and(|s| maintenant - s.dernier_coup > FIN_DE_SEGMENT_S) {
            self.clore();
        }
    }

    fn clore(&mut self) {
        if let Some(s) = self.courant.take() {
            self.total.duree += s.dernier_coup - s.debut;
            self.termines.insert(0, s);
            self.termines.truncate(SEGMENTS_GARDES);
        }
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// L'instantane pour le Lua : courant (ou dernier) d'abord, puis les precedents, puis le total.
    pub fn instantane(&self, maintenant: f64) -> Vec<SegmentDeCombatLua> {
        let lignes = |acteurs: &HashMap<String, Agregat>| -> Vec<LigneDeCompteur> {
            acteurs
                .iter()
                .map(|(nom, a)| {
                    let mut par_sort: Vec<(String, u64)> = a.par_sort.iter().map(|(s, t)| (s.clone(), *t)).collect();
                    par_sort.sort_by_key(|x| std::cmp::Reverse(x.1));
                    par_sort.truncate(10);
                    LigneDeCompteur { nom: nom.clone(), degats: a.degats, soins: a.soins, surguerison: a.surguerison, degats_recus: a.degats_recus, coups: a.coups, critiques: a.critiques, par_sort }
                })
                .collect()
        };
        let mut v = Vec::new();
        if let Some(s) = self.courant.as_ref() {
            v.push(SegmentDeCombatLua { nom: s.nom.clone(), duree_s: (maintenant - s.debut).max(1.0) as f32, en_cours: true, lignes: lignes(&s.acteurs) });
        }
        for s in &self.termines {
            v.push(SegmentDeCombatLua { nom: s.nom.clone(), duree_s: (s.dernier_coup - s.debut).max(1.0) as f32, en_cours: false, lignes: lignes(&s.acteurs) });
        }
        let duree_totale = self.total.duree + self.courant.as_ref().map(|s| maintenant - s.debut).unwrap_or(0.0);
        v.push(SegmentDeCombatLua { nom: "Total".into(), duree_s: duree_totale.max(1.0) as f32, en_cours: false, lignes: lignes(&self.total.acteurs) });
        v
    }
}

pub fn compteur_system(
    journal: Res<JournalDeCombatStructure>,
    time: Res<Time<Real>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut compteur: ResMut<CompteurDeDegats>,
) {
    let mut dernier = None;
    for e in journal.a_emettre.iter() {
        compteur.traiter(e);
        dernier = Some(e.horodatage);
    }
    let maintenant = dernier.unwrap_or_else(|| quest3d_plateforme::time::SystemTime::now().duration_since(quest3d_plateforme::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0));
    compteur.vieillir(maintenant);
    compteur.depuis_instantane += time.delta_secs();
    let Some(rt) = lua_runtime.as_ref() else { return };
    let Ok(engine) = rt.0.read() else { return };
    let mut st = engine.state.write();
    let mut reset = false;
    st.intentions_quest3d.retain(|(c, a)| {
        if c == "compteur" && a == "reset" {
            reset = true;
            false
        } else {
            true
        }
    });
    if reset {
        compteur.reset();
        info!("[compteur] remis a zero");
    }
    if compteur.depuis_instantane >= 0.5 || reset {
        compteur.depuis_instantane = 0.0;
        st.compteur_de_degats = compteur.instantane(maintenant);
    }
}

pub struct CompteurDeDegatsPlugin;

impl Plugin for CompteurDeDegatsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<CompteurDeDegats>()
            .add_systems(Update, compteur_system.before(crate::journal_de_combat::sync_lua_combat_log_system).run_if(in_state(crate::AppState::InGame)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_lua::api::combat_log::Partie;

    fn ev(t: f64, sous: &str, source: &str, cible: &str, champs: Vec<Champ>) -> EvenementDeCombat {
        EvenementDeCombat {
            horodatage: t,
            sous_evenement: sous.into(),
            source: Partie { guid: 1, nom: Some(source.into()), drapeaux: 0 },
            cible: Partie { guid: 2, nom: Some(cible.into()), drapeaux: 0 },
            champs,
        }
    }

    #[test]
    fn segments_et_agregats() {
        let mut c = CompteurDeDegats::default();
        let n = |v: f64| Champ::Nombre(v);
        c.traiter(&ev(10.0, "SWING_DAMAGE", "Moi", "Loup", vec![n(100.0), n(0.0), n(1.0), n(0.0), n(0.0), n(0.0), Champ::Booleen(true)]));
        c.traiter(&ev(11.0, "SPELL_DAMAGE", "Moi", "Loup", vec![n(133.0), Champ::Texte("Frappe".into()), n(1.0), n(250.0), n(0.0)]));
        c.traiter(&ev(12.0, "SPELL_HEAL", "Moi", "Moi", vec![n(2050.0), Champ::Texte("Soin".into()), n(2.0), n(300.0), n(100.0), n(0.0), Champ::Nil]));
        c.traiter(&ev(12.5, "SWING_DAMAGE", "Loup", "Moi", vec![n(40.0)]));
        let i = c.instantane(13.0);
        assert_eq!(i.len(), 2);
        let moi = i[0].lignes.iter().find(|l| l.nom == "Moi").unwrap();
        assert_eq!((moi.degats, moi.soins, moi.surguerison, moi.degats_recus, moi.coups, moi.critiques), (350, 200, 100, 40, 3, 1));
        assert_eq!(moi.par_sort[0], ("Frappe".to_string(), 250));
        assert_eq!((i[0].nom.as_str(), i[0].en_cours), ("Loup", true));
        // Cinq secondes sans coup : nouveau segment.
        c.traiter(&ev(30.0, "SWING_DAMAGE", "Moi", "Sanglier", vec![n(10.0)]));
        let i = c.instantane(30.0);
        assert_eq!((i.len(), i[0].nom.as_str(), i[1].nom.as_str(), i[2].nom.as_str()), (3, "Sanglier", "Loup", "Total"));
        assert_eq!(i[2].lignes.iter().find(|l| l.nom == "Moi").unwrap().degats, 360);
    }
}
