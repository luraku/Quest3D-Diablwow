//! TSK-1047 : les evenements d'une partie de survie (`evenements.json`, fiche § 6), sans recompiler.
//!
//! Une liste par zone (`AreaTable.dbc`, cle decimale) et une liste `defaut` pour les autres zones :
//!
//! ```json
//! { "defaut": [ { "a": 60, "type": "nuee", "nombre": 20, "toutes_les": 120 }, { "a": 900, "type": "boss", "final": true } ],
//!   "12": [ { "a": 240, "type": "meute", "entree": 299, "nombre": 10, "texte": "Les loups descendent de la colline !" } ] }
//! ```
//!
//! `a` : seconde de partie (pour `.survie evenement`, delai depuis maintenant). Une liste qui contient
//! un `boss` remplace le calendrier de boss par defaut de la partie.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// Le fichier par defaut, quand `QUEST3D_SURVIE_EVENEMENTS` ne designe pas d'autre fichier.
pub const PAR_DEFAUT: &str = include_str!("evenements.json");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Genre {
    /// Cercle autour du heros.
    Nuee,
    /// File d'ennemis qui arrive d'une direction.
    Ruee,
    /// Front large qui avance.
    Mur,
    /// Groupe serre.
    Meute,
    /// Tout le butin au sol vient au heros.
    Aimant,
    Boss,
    /// Ennemi d'elite dont la mort ouvre un coffre de gardien.
    Gardien,
    Coffre,
    /// Texte seul.
    Banniere,
}

impl Genre {
    /// Les genres qui font apparaitre un groupe (et lisent `nombre`).
    pub fn est_un_groupe(self) -> bool {
        matches!(self, Genre::Nuee | Genre::Ruee | Genre::Mur | Genre::Meute)
    }

    pub fn nombre_par_defaut(self) -> u32 {
        match self {
            Genre::Nuee => 20,
            Genre::Ruee => 12,
            Genre::Mur => 16,
            Genre::Meute => 8,
            _ => 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvenementPrevu {
    pub a: f32,
    #[serde(rename = "type")]
    pub genre: Genre,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nombre: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toutes_les: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entree: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texte: Option<String>,
    #[serde(default, rename = "final", skip_serializing_if = "std::ops::Not::not")]
    pub final_: bool,
}

/// Plafond d'un groupe : au-dela, le plafond d'ennemis vivants de la partie coupe de toute facon.
pub const NOMBRE_MAX: u32 = 200;
/// Repetition la plus rapide admise.
pub const TOUTES_LES_MIN_S: f32 = 5.0;

impl EvenementPrevu {
    pub fn nombre(&self) -> u32 {
        self.nombre.unwrap_or(self.genre.nombre_par_defaut())
    }

    fn valider(&self) -> Result<(), String> {
        if !self.a.is_finite() || self.a < 0.0 {
            return Err(format!("« a » doit etre un nombre de secondes positif (lu {})", self.a));
        }
        if let Some(t) = self.toutes_les {
            if !t.is_finite() || t < TOUTES_LES_MIN_S {
                return Err(format!("« toutes_les » doit valoir au moins {TOUTES_LES_MIN_S} s (lu {t})"));
            }
        }
        if let Some(n) = self.nombre {
            if !self.genre.est_un_groupe() {
                return Err(format!("« nombre » ne s'applique qu'a nuee, ruee, mur et meute (type {:?})", self.genre));
            }
            if n == 0 || n > NOMBRE_MAX {
                return Err(format!("« nombre » doit aller de 1 a {NOMBRE_MAX} (lu {n})"));
            }
        }
        if self.final_ && self.genre != Genre::Boss {
            return Err("« final » ne s'applique qu'a un boss".into());
        }
        if self.genre == Genre::Banniere && self.texte.as_deref().is_none_or(|t| t.trim().is_empty()) {
            return Err("une banniere a besoin d'un « texte »".into());
        }
        if self.entree == Some(0) {
            return Err("« entree » 0 n'est pas une creature".into());
        }
        Ok(())
    }

    /// Un evenement seul (`.survie evenement <json>`).
    pub fn lire(json: &str) -> Result<Self, String> {
        let e: Self = serde_json::from_str(json).map_err(|e| format!("evenement : {e}"))?;
        e.valider().map_err(|m| format!("evenement : {m}"))?;
        Ok(e)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Evenements(HashMap<String, Vec<EvenementPrevu>>);

impl Evenements {
    /// Lit et valide le fichier ; l'erreur nomme la liste et l'indice fautifs.
    pub fn lire(json: &str) -> Result<Self, String> {
        let listes: HashMap<String, Vec<EvenementPrevu>> = serde_json::from_str(json).map_err(|e| format!("evenements.json : {e}"))?;
        let mut cles: Vec<&String> = listes.keys().collect();
        cles.sort();
        for cle in cles {
            if cle != "defaut" && cle.parse::<u32>().is_err() {
                return Err(format!("evenements.json : la cle « {cle} » n'est ni « defaut » ni un numero de zone"));
            }
            for (i, e) in listes[cle].iter().enumerate() {
                e.valider().map_err(|m| format!("evenements.json : {cle}[{i}] : {m}"))?;
            }
        }
        Ok(Self(listes))
    }

    /// Le fichier de `QUEST3D_SURVIE_EVENEMENTS`, sinon celui livre avec le serveur.
    pub fn charger() -> Result<Self, String> {
        match std::env::var_os("QUEST3D_SURVIE_EVENEMENTS") {
            Some(chemin) => {
                let json = std::fs::read_to_string(&chemin).map_err(|e| format!("evenements.json ({}) : {e}", chemin.to_string_lossy()))?;
                Self::lire(&json)
            }
            None => Self::lire(PAR_DEFAUT),
        }
    }

    /// La liste de la zone `aire`, sinon `defaut`, sinon rien.
    pub fn pour_la_zone(&self, aire: u32) -> Vec<EvenementPrevu> {
        self.0.get(&aire.to_string()).or_else(|| self.0.get("defaut")).cloned().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_exemple_de_la_fiche_se_lit_et_la_zone_retombe_sur_defaut() {
        let ev = Evenements::lire(
            r#"{ "defaut": [ { "a": 60, "type": "nuee", "nombre": 20, "toutes_les": 120 }, { "a": 180, "type": "boss" }, { "a": 900, "type": "boss", "final": true } ],
                 "12": [ { "a": 240, "type": "meute", "entree": 299, "nombre": 10, "texte": "Les loups descendent de la colline !" } ] }"#,
        )
        .unwrap();
        let elwynn = ev.pour_la_zone(12);
        assert_eq!(elwynn.len(), 1);
        assert_eq!((elwynn[0].genre, elwynn[0].entree, elwynn[0].nombre()), (Genre::Meute, Some(299), 10));
        let autre = ev.pour_la_zone(14);
        assert_eq!(autre.len(), 3);
        assert!(autre[2].final_);
        assert!(Evenements::default().pour_la_zone(12).is_empty());
    }

    #[test]
    fn le_fichier_livre_est_valide() {
        let ev = Evenements::lire(PAR_DEFAUT).expect("evenements.json livre");
        assert!(ev.pour_la_zone(1).iter().any(|e| e.genre == Genre::Boss && e.final_), "un boss final par defaut");
    }

    #[test]
    fn les_erreurs_nomment_la_liste_l_indice_et_le_champ() {
        let cas = [
            (r#"{ "defaut": [ { "a": 10, "type": "nuee" }, { "a": -1, "type": "nuee" } ] }"#, "defaut[1] : « a »"),
            (r#"{ "defaut": [ { "a": 10, "type": "boss", "nombre": 3 } ] }"#, "« nombre » ne s'applique"),
            (r#"{ "defaut": [ { "a": 10, "type": "nuee", "nombre": 0 } ] }"#, "de 1 a 200"),
            (r#"{ "defaut": [ { "a": 10, "type": "nuee", "toutes_les": 1 } ] }"#, "« toutes_les »"),
            (r#"{ "defaut": [ { "a": 10, "type": "meute", "final": true } ] }"#, "« final »"),
            (r#"{ "defaut": [ { "a": 10, "type": "banniere" } ] }"#, "banniere"),
            (r#"{ "elwynn": [] }"#, "« elwynn »"),
            (r#"{ "defaut": [ { "a": 10, "type": "dragon" } ] }"#, "unknown variant `dragon`"),
            (r#"{ "defaut": [ { "a": 10, "type": "nuee", "nombr": 3 } ] }"#, "unknown field `nombr`"),
            (r#"{ "defaut": [ { "a": 10, "type": "nuee" }"#, "evenements.json"),
        ];
        for (json, attendu) in cas {
            let e = Evenements::lire(json).expect_err(json);
            assert!(e.contains(attendu), "{json} -> {e}");
        }
    }

    #[test]
    fn un_evenement_seul_pour_le_mj() {
        let e = EvenementPrevu::lire(r#"{ "a": 5, "type": "banniere", "texte": "Tenez bon !" }"#).unwrap();
        assert_eq!(e.genre, Genre::Banniere);
        assert!(EvenementPrevu::lire(r#"{ "a": 5, "type": "banniere" }"#).unwrap_err().starts_with("evenement : "));
    }
}
