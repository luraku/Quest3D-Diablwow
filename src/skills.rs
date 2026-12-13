//! TSK-241 — Système de Compétences d'Armes & Métiers (WotLK 3.3.5a).
//!
//! Stockage, suivi et progression des maîtrises d'armes, armures, métiers et langues.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::collections::HashMap;
use bevy::prelude::*;
pub use quest3d_net::world::skills::*;

#[derive(Resource)]
pub struct PlayerSkills {
    pub skills: HashMap<u32, SkillInfo>,
    /// TSK-303 -- dwords bruts par slot (`PLAYER_SKILL_INFO_1_1`, 128 x 3),
    /// conservés pour pouvoir redécoder un slot quand seul un sous-ensemble
    /// est retransmis -- WotLK ne renvoie que les champs modifiés (même
    /// convention que `net_entities::QuestLog::raw`).
    raw_slots: [[u32; 3]; 128],
}

impl Default for PlayerSkills {
    fn default() -> Self {
        let mut skills = HashMap::new();
        // Compétences de départ par défaut (Guerrier / Humain niveau 1)
        skills.insert(43, SkillInfo { skill_id: 43, current_value: 5, max_value: 5, bonus: 0 }); // Épées 1M
        skills.insert(55, SkillInfo { skill_id: 55, current_value: 5, max_value: 5, bonus: 0 }); // Épées 2M
        skills.insert(44, SkillInfo { skill_id: 44, current_value: 5, max_value: 5, bonus: 0 }); // Haches 1M
        skills.insert(54, SkillInfo { skill_id: 54, current_value: 5, max_value: 5, bonus: 0 }); // Masses 1M
        skills.insert(162, SkillInfo { skill_id: 162, current_value: 5, max_value: 5, bonus: 0 }); // Mains nues
        skills.insert(95, SkillInfo { skill_id: 95, current_value: 5, max_value: 5, bonus: 0 }); // Défense
        skills.insert(415, SkillInfo { skill_id: 415, current_value: 1, max_value: 1, bonus: 0 }); // Tissu
        skills.insert(414, SkillInfo { skill_id: 414, current_value: 1, max_value: 1, bonus: 0 }); // Cuir
        skills.insert(413, SkillInfo { skill_id: 413, current_value: 1, max_value: 1, bonus: 0 }); // Mailles
        skills.insert(433, SkillInfo { skill_id: 433, current_value: 1, max_value: 1, bonus: 0 }); // Boucliers
        skills.insert(98, SkillInfo { skill_id: 98, current_value: 300, max_value: 300, bonus: 0 }); // Commun

        Self { skills, raw_slots: [[0; 3]; 128] }
    }
}

/// TSK-303 -- Décode `[id_step, current_max, bonus]` (stride WotLK,
/// `PLAYER_SKILL_INFO_1_1`, cf. `update_object.rs::UF_PLAYER_SKILL_INFO_START`) :
/// `id_step` empaquette `skill_id` (mot bas) + un pas de progression non
/// utilisé côté client (mot haut) ; `current_max` empaquette
/// `current_value` (mot bas) + `max_value` (mot haut) ; `bonus` empaquette
/// deux bonus temporaire/permanent, sommés ici (même remarque "déjà
/// agrégé côté serveur" que `PlayerStats::stats`). `None` si le slot est
/// vide (`skill_id == 0`).
fn decode_skill_slot(raw: &[u32; 3]) -> Option<SkillInfo> {
    let skill_id = raw[0] & 0xFFFF;
    if skill_id == 0 {
        return None;
    }
    let current_max = raw[1];
    let bonus_raw = raw[2];
    Some(SkillInfo {
        skill_id,
        current_value: (current_max & 0xFFFF) as u16,
        max_value: ((current_max >> 16) & 0xFFFF) as u16,
        bonus: ((bonus_raw & 0xFFFF) + ((bonus_raw >> 16) & 0xFFFF)) as u16,
    })
}

impl PlayerSkills {
    /// Met à jour une compétence et retourne le gain si la valeur a augmenté
    pub fn update_skill(&mut self, skill: SkillInfo) -> Option<(String, u16)> {
        let prev = self.skills.get(&skill.skill_id).copied();
        let (name, _, _) = skill_meta(skill.skill_id);
        let gained = if let Some(old) = prev {
            if skill.current_value > old.current_value {
                Some((name.to_string(), skill.current_value))
            } else {
                None
            }
        } else {
            None
        };

        self.skills.insert(skill.skill_id, skill);
        gained
    }

    /// TSK-303 -- Fusionne les slots `PLAYER_SKILL_INFO_1_1` modifiés d'un
    /// `UpdateFields` (créé/valeurs) dans les compétences connues.
    /// Remplace l'ancien chemin `WorldEvent::SkillUpdate`, qui écoutait un
    /// opcode (`SMSG_SET_SKILL_LOG` 0x345) inexistant en 3.3.5a -- les
    /// compétences ne sont transmises que via ces update fields.
    pub fn merge(&mut self, fields: &quest3d_net::world::update_object::UpdateFields) -> Vec<(String, u16)> {
        let mut gains = Vec::new();
        for (slot, raw) in fields.skill_info.iter().enumerate() {
            if raw.iter().all(Option::is_none) {
                continue;
            }
            for (i, v) in raw.iter().enumerate() {
                if let Some(v) = v {
                    self.raw_slots[slot][i] = *v;
                }
            }
            if let Some(skill) = decode_skill_slot(&self.raw_slots[slot]) {
                if let Some(gain) = self.update_skill(skill) {
                    gains.push(gain);
                }
            }
        }
        gains
    }
}

/// TSK-1051 -- nom et rangement d'une competence comme le client d'origine : `SkillLine.dbc`
/// (catégorie au champ 1, nom localise a partir du champ 3) et `SkillLineCategory.dbc` (nom au
/// champ 1, ordre d'affichage au dernier champ). Mesure sur le client monte : 56 et 19 champs.
/// La table ecrite a la main (`skill_meta`, 48 lignes en francais) ne sert plus qu'en secours.
#[derive(Resource, Default)]
pub struct TableDesCompetences {
    /// id de competence -> (nom, categorie)
    lignes: HashMap<u32, (String, u32)>,
    /// id de categorie -> (nom, ordre)
    categories: HashMap<u32, (String, u32)>,
}

/// Ce que la table dit d'une competence.
#[derive(Debug, PartialEq)]
pub enum LigneDeCompetence {
    /// Absente de la table (ou table absente) : au secours de `skill_meta`.
    Inconnue,
    /// Categorie « Not Displayed » (12) : le client ne la montre pas.
    Cachee,
    Visible { nom: String, en_tete: String, ordre: u32 },
}

/// Categorie que le client ne montre pas dans l'onglet Competences.
const CATEGORIE_NON_AFFICHEE: u32 = 12;

/// Premier texte non vide des colonnes de langue (16 langues a partir de `debut`) : un client
/// localise range sa langue dans sa propre colonne.
fn texte_localise(r: &quest3d_formats::dbc::DbcRow<'_>, debut: usize, champs: usize) -> String {
    (debut..(debut + 16).min(champs)).map(|i| r.get_string(i)).find(|s| !s.is_empty()).unwrap_or("").to_string()
}

impl TableDesCompetences {
    pub fn load(mpq: &quest3d_mpq::MpqSet) -> Self {
        let lire = |nom: &str| mpq.read(&format!(r"DBFilesClient\{nom}.dbc")).and_then(|o| quest3d_formats::dbc::DbcTable::parse(&o).ok());
        match (lire("SkillLine"), lire("SkillLineCategory")) {
            (Some(s), Some(c)) => {
                let t = Self::depuis_tables(&s, &c);
                info!("[competences] {} competences, {} categories (SkillLine.dbc)", t.lignes.len(), t.categories.len());
                t
            }
            _ => {
                warn!("[competences] SkillLine.dbc ou SkillLineCategory.dbc illisible : noms de secours");
                Self::default()
            }
        }
    }

    pub fn depuis_tables(skill: &quest3d_formats::dbc::DbcTable, categorie: &quest3d_formats::dbc::DbcTable) -> Self {
        let mut t = Self::default();
        let (cs, cc) = (skill.field_count, categorie.field_count);
        for i in 0..skill.record_count {
            if let Some(r) = skill.get_row_by_index(i) {
                t.lignes.insert(r.get_u32(0), (texte_localise(&r, 3, cs), r.get_u32(1)));
            }
        }
        for i in 0..categorie.record_count {
            if let Some(r) = categorie.get_row_by_index(i) {
                t.categories.insert(r.get_u32(0), (texte_localise(&r, 1, cc), r.get_u32(cc - 1)));
            }
        }
        t
    }

    pub fn ligne(&self, id: u32) -> LigneDeCompetence {
        let Some((nom, cat)) = self.lignes.get(&id) else { return LigneDeCompetence::Inconnue };
        if *cat == CATEGORIE_NON_AFFICHEE {
            return LigneDeCompetence::Cachee;
        }
        let (en_tete, ordre) = self.categories.get(cat).cloned().unwrap_or_default();
        LigneDeCompetence::Visible { nom: nom.clone(), en_tete, ordre }
    }
}

#[cfg(test)]
mod tests_tsk1051 {
    use super::*;

    fn client_wotlk() -> Option<quest3d_mpq::MpqSet> {
        let dir = [quest3d_plateforme::env::var("QUEST3D_MPQ_CLIENT").ok().map(std::path::PathBuf::from), Some(std::path::PathBuf::from(quest3d_mpq::chemin_du_client_de_test()))]
            .into_iter()
            .flatten()
            .find(|d| d.est_dossier())?;
        quest3d_mpq::MpqSet::open(&dir, &[dir.join("enUS")]).ok()
    }

    /// C01 : les competences du guerrier de test prennent nom et en-tete du client.
    #[test]
    fn tsk1051_les_competences_se_nomment_comme_le_client() {
        let Some(mpq) = client_wotlk() else { return };
        let t = TableDesCompetences::load(&mpq);
        let visible = |id| match t.ligne(id) {
            LigneDeCompetence::Visible { nom, en_tete, ordre } => (nom, en_tete, ordre),
            autre => panic!("{id} : {autre:?}"),
        };
        assert_eq!(visible(43), ("Swords".into(), "Weapon Skills".into(), 5));
        assert_eq!(visible(98), ("Language: Common".into(), "Languages".into(), 7));
        assert_eq!(visible(26).1, "Class Skills");
        assert!(visible(26).2 < visible(43).2, "Class Skills avant Weapon Skills");
        assert_eq!(t.ligne(183), LigneDeCompetence::Cachee, "GENERIC (DND)");
        assert_eq!(t.ligne(999_999), LigneDeCompetence::Inconnue);
    }
}
