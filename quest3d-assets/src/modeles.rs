//! TSK-1009 etape 4 -- les modeles de l'avatar et des joueurs : DEC-011 levee.
//!
//! Mesure (2026-10-31) : avec un client MPQ, `quest3d` charge deja l'avatar local (`main.rs`,
//! `m2_avatar_loaded`) et les joueurs distants (`net_entities::entity_visual`) en M2 natif par
//! `M2ModelCache::load_animated_character` (`Character\<Race>\<Sexe>\<Race><Sexe>.m2`, peau,
//! visage, cheveux et equipement par `CharSections` et `ItemDisplayInfo`). Les GLB de
//! `objects/characters` ne servent plus que de repli quand ce chargement echoue, et ceux de
//! `objects/weapons` ne sont lus nulle part. Le generateur demandant un client MPQ, l'etape ne
//! convertit donc plus rien : elle verifie que les vingt modeles jouables sont lisibles dans les
//! archives (signature `MD20`, version WotLK, vue `00.skin` presente) et ecrit le constat dans
//! `assets/objects/modeles-natifs.json`. Les GLB deja presents (copies du Mac) restent utilisables.

use std::path::Path;

use quest3d_mpq::MpqSet;
use serde::{Deserialize, Serialize};

/// Dossiers de race du client (les memes que `m2_loader::race_folder_name`), id de `ChrRaces.dbc`.
pub const RACES: [(u8, &str); 10] =
    [(1, "Human"), (2, "Orc"), (3, "Dwarf"), (4, "NightElf"), (5, "Scourge"), (6, "Tauren"), (7, "Gnome"), (8, "Troll"), (10, "BloodElf"), (11, "Draenei")];

/// Fichier du constat, relatif a `assets`.
pub const FICHIER: &str = "objects/modeles-natifs.json";

/// Versions M2 acceptees : 264 (3.3.5a) ; 260 a 263 (2.x / premieres 3.x) se lisent aussi.
const VERSIONS: std::ops::RangeInclusive<u32> = 260..=264;

/// Constat d'un modele.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Modele {
    pub race: u8,
    pub sexe: u8,
    pub chemin: String,
    pub taille: usize,
    /// Version M2 lue (0 : illisible).
    pub version: u32,
    pub vue: bool,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub erreur: Option<String>,
}

/// Le chemin du M2 d'un personnage jouable.
pub fn chemin_du_personnage(dossier: &str, femme: bool) -> String {
    let sexe = if femme { "Female" } else { "Male" };
    format!("Character\\{dossier}\\{sexe}\\{dossier}{sexe}.m2")
}

/// Verifie un modele dans les archives.
pub fn verifier(set: &MpqSet, race: u8, dossier: &str, femme: bool) -> Modele {
    let chemin = chemin_du_personnage(dossier, femme);
    let mut m = Modele { race, sexe: u8::from(femme), chemin: chemin.clone(), taille: 0, version: 0, vue: false, ok: false, erreur: None };
    let Some(octets) = set.read(&chemin) else {
        m.erreur = Some("absent des archives".into());
        return m;
    };
    m.taille = octets.len();
    if octets.len() < 8 || &octets[..4] != b"MD20" {
        m.erreur = Some("signature MD20 absente".into());
        return m;
    }
    m.version = u32::from_le_bytes([octets[4], octets[5], octets[6], octets[7]]);
    if !VERSIONS.contains(&m.version) {
        m.erreur = Some(format!("version M2 {} inattendue", m.version));
        return m;
    }
    m.vue = set.read(&format!("{}00.skin", chemin.trim_end_matches(".m2"))).is_some();
    if !m.vue {
        m.erreur = Some("vue 00.skin absente".into());
        return m;
    }
    m.ok = true;
    m
}

/// Ce que l'etape a fait.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Rapport {
    pub modeles: Vec<Modele>,
    pub erreurs: Vec<String>,
}

impl Rapport {
    pub fn lisibles(&self) -> usize {
        self.modeles.iter().filter(|m| m.ok).count()
    }
    /// Tous les modeles jouables sont lisibles.
    pub fn reussi(&self) -> bool {
        self.erreurs.is_empty() && self.lisibles() == RACES.len() * 2
    }
}

/// Verifie les vingt modeles et ecrit `<sortie>/objects/modeles-natifs.json`.
pub fn produire(set: &MpqSet, sortie: &Path) -> Rapport {
    let mut r = Rapport::default();
    for (race, dossier) in RACES {
        for femme in [false, true] {
            let m = verifier(set, race, dossier, femme);
            if let Some(e) = &m.erreur {
                r.erreurs.push(format!("{} : {e}", m.chemin));
            }
            r.modeles.push(m);
        }
    }
    let fichier = sortie.join(FICHIER);
    let ecrit = quest3d_plateforme::fs::create_dir_all(fichier.parent().expect("parent"))
        .and_then(|()| quest3d_plateforme::fs::write(&fichier, serde_json::to_string_pretty(&r.modeles).expect("json") + "\n"));
    if let Err(e) = ecrit {
        r.erreurs.push(format!("{} : {e}", fichier.display()));
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_mpq::ecriture::ecrire_une_archive;
    use std::path::PathBuf;

    fn dossier(nom: &str) -> PathBuf {
        let d = quest3d_plateforme::env::temp_dir().join(format!("quest3d-assets-modeles-{nom}-{}", std::process::id()));
        let _ = quest3d_plateforme::fs::remove_dir_all(&d);
        quest3d_plateforme::fs::create_dir_all(&d).unwrap();
        d
    }

    fn m2(version: u32) -> Vec<u8> {
        let mut o = b"MD20".to_vec();
        o.extend(version.to_le_bytes());
        o.extend([0u8; 16]);
        o
    }

    #[test]
    fn les_vingt_modeles_jouables_se_verifient_et_le_constat_s_ecrit() {
        let client = dossier("client");
        let mut fichiers: Vec<(String, Vec<u8>)> = Vec::new();
        for (_, d) in RACES {
            for femme in [false, true] {
                let c = chemin_du_personnage(d, femme);
                fichiers.push((format!("{}00.skin", c.trim_end_matches(".m2")), b"SKIN".to_vec()));
                fichiers.push((c, m2(264)));
            }
        }
        let refs: Vec<(&str, &[u8])> = fichiers.iter().map(|(n, o)| (n.as_str(), o.as_slice())).collect();
        quest3d_plateforme::fs::write(client.join("common.MPQ"), ecrire_une_archive(&refs)).unwrap();
        let sortie = dossier("sortie");
        let r = produire(&MpqSet::open(&client, &[] as &[&Path]).unwrap(), &sortie);
        assert!(r.reussi(), "{:?}", r.erreurs);
        let relu: Vec<Modele> = serde_json::from_str(&quest3d_plateforme::fs::read_to_string(sortie.join(FICHIER)).unwrap()).unwrap();
        assert_eq!(relu.len(), 20);
        assert_eq!(relu[0].chemin, "Character\\Human\\Male\\HumanMale.m2");

        // Un correctif qui casse le gnome feminin, un modele d'une autre version, une vue absente.
        let casse = ecrire_une_archive(&[
            ("Character\\Gnome\\Female\\GnomeFemale.m2", b"MD21xxxxxxxx".as_slice()),
            ("Character\\Orc\\Male\\OrcMale.m2", &m2(272)),
        ]);
        quest3d_plateforme::fs::write(client.join("patch.MPQ"), casse).unwrap();
        let r = produire(&MpqSet::open(&client, &[] as &[&Path]).unwrap(), &sortie);
        assert!(!r.reussi());
        assert_eq!(r.lisibles(), 18);
        assert!(r.erreurs.iter().any(|e| e.contains("GnomeFemale") && e.contains("MD20")));
        assert!(r.erreurs.iter().any(|e| e.contains("OrcMale") && e.contains("272")));
        for d in [client, sortie] {
            let _ = quest3d_plateforme::fs::remove_dir_all(d);
        }
    }
}
