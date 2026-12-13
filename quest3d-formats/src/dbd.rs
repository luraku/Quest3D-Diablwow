//! TSK-1153 -- schemas WoWDBDefs (`.dbd`) : nommer les colonnes d'une table DB2 pour un build.
//!
//! Un `.dbd` declare les colonnes (types, chaines) puis des blocs de version (`LAYOUT`, `BUILD`) qui
//! listent les champs dans l'ordre du fichier : `$id$`, `$relation$`, `$noninline,...$` (hors du
//! bloc de lignes : identifiant en liste ou carte de relations), tableaux `[n]`. On garde le bloc dont
//! une ligne `BUILD` cite le build exact, et on fait correspondre ses champs en ligne a
//! `Db2::premiere_colonne`, le champ de relation hors ligne a `Db2::colonne_relation`.
//! Format : github.com/wowdev/WoWDBDefs (`README.md`). Les definitions embarquees (`dbd/`) en
//! viennent (CC BY-SA 4.0).

use std::collections::HashMap;
use std::io;

use crate::db2::Db2;

/// Un champ d'un bloc de version.
#[derive(Debug, Clone, PartialEq)]
pub struct Champ {
    pub nom: String,
    pub elements: usize,
    pub hors_ligne: bool,
    pub relation: bool,
    pub id: bool,
    /// TSK-1222 : largeur declaree (`<8>`, `<u16>`...) et signe, si moins de 32 bits. Palettes et
    /// valeurs communes sont stockees sur 32 bits : la valeur se ramene au type, comme DBCD.
    pub largeur: Option<(u32, bool)>,
}

/// Le bloc de version d'une table pour un build.
#[derive(Debug, Clone, PartialEq)]
pub struct Schema {
    pub champs: Vec<Champ>,
    /// Noms des colonnes de type `string` ou `locstring`.
    pub chaines: Vec<String>,
}

impl Schema {
    /// Le bloc de `texte` dont une ligne `BUILD` cite `build` (« 1.60.1.70450 »).
    pub fn pour_le_build(texte: &str, build: &str) -> Option<Self> {
        let mut chaines = Vec::new();
        let mut lignes = texte.lines().map(str::trim);
        for l in lignes.by_ref() {
            if l == "COLUMNS" {
                continue;
            }
            if l.is_empty() {
                break;
            }
            let mut mots = l.split_whitespace();
            if let (Some(t), Some(n)) = (mots.next(), mots.next()) {
                if t == "string" || t == "locstring" {
                    chaines.push(n.trim_end_matches('?').to_string());
                }
            }
        }
        // Blocs separes par une ligne vide.
        let reste: Vec<&str> = lignes.collect();
        for bloc in reste.split(|l| l.is_empty()) {
            let cite = bloc.iter().filter(|l| l.starts_with("BUILD ")).any(|l| l[6..].split(',').any(|b| b.trim() == build));
            if !cite {
                continue;
            }
            let champs = bloc
                .iter()
                .filter(|l| !l.starts_with("BUILD ") && !l.starts_with("LAYOUT ") && !l.starts_with("COMMENT"))
                .map(|l| lire_le_champ(l))
                .collect();
            return Some(Self { champs, chaines });
        }
        None
    }
}

fn lire_le_champ(ligne: &str) -> Champ {
    let ligne = ligne.split("//").next().unwrap_or("").trim();
    let (annot, reste) = match ligne.strip_prefix('$').and_then(|r| r.split_once('$')) {
        Some((a, r)) => (a, r),
        None => ("", ligne),
    };
    let annot: Vec<&str> = annot.split(',').collect();
    let (nom_taille, elements) = match reste.split_once('[') {
        Some((n, t)) => (n, t.trim_end_matches(']').parse().unwrap_or(1)),
        None => (reste, 1),
    };
    let nom = nom_taille.split('<').next().unwrap_or("").to_string();
    let largeur = nom_taille.split_once('<').and_then(|(_, t)| {
        let t = t.trim_end_matches('>');
        let (signe, n) = match t.strip_prefix('u') { Some(n) => (false, n), None => (true, t) };
        n.parse::<u32>().ok().filter(|&n| n > 0 && n < 32).map(|n| (n, signe))
    });
    Champ { nom, elements, hors_ligne: annot.contains(&"noninline"), relation: annot.contains(&"relation"), id: annot.contains(&"id"), largeur }
}

/// Une table DB2 lue avec son schema : valeurs par nom de champ.
pub struct Table {
    pub db: Db2,
    colonnes: HashMap<String, usize>,
    largeurs: HashMap<String, (u32, bool)>,
    par_id: HashMap<u32, usize>,
}

impl Table {
    pub fn lire(octets: &[u8], schema: &Schema) -> io::Result<Self> {
        let en_ligne: Vec<&Champ> = schema.champs.iter().filter(|c| !c.hors_ligne).collect();
        let chaines: Vec<usize> = en_ligne.iter().enumerate().filter(|(_, c)| schema.chaines.contains(&c.nom)).map(|(i, _)| i).collect();
        let db = Db2::parse_avec_chaines(octets, &chaines)?;
        if db.premiere_colonne.len() != en_ligne.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("schema : {} champs en ligne, fichier : {}", en_ligne.len(), db.premiere_colonne.len()),
            ));
        }
        let mut colonnes: HashMap<String, usize> = en_ligne.iter().zip(&db.premiere_colonne).map(|(c, &col)| (c.nom.clone(), col)).collect();
        if let (Some(r), Some(col)) = (schema.champs.iter().find(|c| c.hors_ligne && c.relation), db.colonne_relation) {
            colonnes.insert(r.nom.clone(), col);
        }
        let par_id = db.ids.iter().enumerate().map(|(i, id)| (*id, i)).collect();
        let largeurs = schema.champs.iter().filter_map(|c| Some((c.nom.clone(), c.largeur?))).collect();
        Ok(Self { db, colonnes, largeurs, par_id })
    }

    pub fn len(&self) -> usize {
        self.db.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.db.rows.is_empty()
    }

    pub fn id(&self, ligne: usize) -> u32 {
        self.db.ids[ligne]
    }

    pub fn ligne_de(&self, id: u32) -> Option<usize> {
        self.par_id.get(&id).copied()
    }

    /// Element `i` du champ `nom` (0 pour un champ simple) ; 0 si le champ est inconnu.
    pub fn val(&self, ligne: usize, nom: &str, i: usize) -> u32 {
        let v = self.colonnes.get(nom).and_then(|c| self.db.rows[ligne].get(c + i)).copied().unwrap_or(0);
        match self.largeurs.get(nom) {
            Some(&(n, signe)) => {
                let v = v & ((1u32 << n) - 1);
                if signe && v >> (n - 1) & 1 == 1 { v | (u32::MAX << n) } else { v }
            }
            None => v,
        }
    }

    pub fn u(&self, ligne: usize, nom: &str) -> u32 {
        self.val(ligne, nom, 0)
    }

    /// Champ chaine (decalage dans `string_block`).
    pub fn chaine(&self, ligne: usize, nom: &str) -> &str {
        let o = self.u(ligne, nom) as usize;
        let b = self.db.string_block.get(o..).unwrap_or(&[]);
        std::str::from_utf8(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]).unwrap_or("")
    }

    pub fn a_le_champ(&self, nom: &str) -> bool {
        self.colonnes.contains_key(nom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DBD: &str = "COLUMNS\nint ID\nlocstring Name_lang\nint<ChrModel::ID> ChrModelID\nint SwatchColor\n\nLAYOUT 1\nBUILD 1.15.0.1\n$id$ID<32>\n\nLAYOUT 2\nBUILD 1.60.1.70425, 1.60.1.70450\nName_lang\n$noninline,id$ID<32>\nSwatchColor<32>[2] // couleurs\n$noninline,relation$ChrModelID<32>\n";

    #[test]
    fn le_bloc_du_build_est_choisi_et_lu() {
        let s = Schema::pour_le_build(DBD, "1.60.1.70450").unwrap();
        assert_eq!(s.chaines, vec!["Name_lang".to_string()]);
        let noms: Vec<(&str, usize, bool, bool)> = s.champs.iter().map(|c| (c.nom.as_str(), c.elements, c.hors_ligne, c.relation)).collect();
        assert_eq!(noms, vec![("Name_lang", 1, false, false), ("ID", 1, true, false), ("SwatchColor", 2, false, false), ("ChrModelID", 1, true, true)]);
        assert!(s.champs[1].id);
        assert_eq!((s.champs[1].largeur, s.champs[2].largeur), (None, None), "<32> : pas de masque");
        let l = |t: &str| lire_le_champ(t).largeur;
        assert_eq!((l("Race<8>"), l("Sound<u16>"), l("Glow"), l("$id$ID<u32>")), (Some((8, true)), Some((16, false)), None, None));
        assert!(Schema::pour_le_build(DBD, "1.60.1.70451").is_none());
        assert_eq!(Schema::pour_le_build(DBD, "1.15.0.1").unwrap().champs.len(), 1);
    }
}
