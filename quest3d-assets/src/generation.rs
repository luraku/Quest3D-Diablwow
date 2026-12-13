//! TSK-1009 -- `assets/generated.json` : ce qui a ete produit (ou constate), pour quel client et quel
//! profil, par quelle version du generateur. Le client le lit au demarrage et dit en clair ce qui
//! manque au lieu de montrer une interface vide.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::client::ClientDetecte;
use crate::etapes::Etape;

pub const FICHIER_DE_GENERATION: &str = "generated.json";

/// Comment une etape a ete obtenue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Origine {
    /// Produite par ce generateur depuis les MPQ.
    Produite,
    /// Trouvee deja la (copiee depuis une autre machine, ou produite par les anciens scripts) et
    /// enregistree par `--constater`.
    Constatee,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EtatDEtape {
    pub origine: Origine,
    pub fichiers: u64,
    /// Secondes depuis l'epoque Unix.
    pub date: u64,
    pub version_du_generateur: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientDeGeneration {
    pub langue: String,
    pub build: Option<u32>,
    pub empreinte: String,
    pub archives: usize,
    pub correctifs_supplementaires: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Generation {
    pub profil: String,
    pub client: ClientDeGeneration,
    pub etapes: BTreeMap<Etape, EtatDEtape>,
}

impl Generation {
    pub fn nouvelle(profil: &str, client: &ClientDetecte) -> Self {
        Self {
            profil: profil.to_string(),
            client: ClientDeGeneration {
                langue: client.langue.clone(),
                build: client.build,
                empreinte: client.empreinte.clone(),
                archives: client.archives.len(),
                correctifs_supplementaires: client.correctifs_supplementaires.clone(),
            },
            etapes: BTreeMap::new(),
        }
    }

    pub fn lire(sortie: &Path) -> Option<Generation> {
        let texte = quest3d_plateforme::fs::read_to_string(sortie.join(FICHIER_DE_GENERATION)).ok()?;
        serde_json::from_str(&texte).ok()
    }

    pub fn ecrire(&self, sortie: &Path) -> std::io::Result<()> {
        quest3d_plateforme::fs::create_dir_all(sortie)?;
        let texte = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        quest3d_plateforme::fs::write(sortie.join(FICHIER_DE_GENERATION), texte + "\n")
    }

    pub fn noter(&mut self, etape: Etape, origine: Origine, fichiers: u64, date: u64) {
        self.etapes.insert(etape, EtatDEtape { origine, fichiers, date, version_du_generateur: crate::VERSION_DU_GENERATEUR.to_string() });
    }
}

/// Ce que le client dit au demarrage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Diagnostic {
    /// Tout l'indispensable est la pour ce profil (et ce client, s'il est connu).
    Complet,
    /// Pas de `generated.json` : les assets n'ont jamais ete generes ni constates ici.
    Absent,
    /// Genere pour un autre profil.
    AutreProfil(String),
    /// Genere depuis un autre client (empreinte differente).
    AutreClient,
    /// Etapes indispensables manquantes ou vides.
    Incomplet(Vec<Etape>),
}

impl Diagnostic {
    pub fn est_complet(&self) -> bool {
        matches!(self, Diagnostic::Complet)
    }

    /// Message pour le journal et l'ecran, avec la commande a lancer.
    pub fn message(&self, profil: &str) -> String {
        let commande = format!("cargo run --release -p quest3d-assets -- --client <dossier Data> --profil {profil}");
        match self {
            Diagnostic::Complet => format!("assets du profil {profil} presents"),
            Diagnostic::Absent => format!("assets derives du client absents (pas de assets/{FICHIER_DE_GENERATION}) : lancer `{commande}`, ou `... --constater` s'ils ont ete copies d'une autre machine"),
            Diagnostic::AutreProfil(p) => format!("assets generes pour le profil {p}, pas {profil} : lancer `{commande}` ou demarrer avec --profile {p}"),
            Diagnostic::AutreClient => format!("assets generes depuis un autre client que celui pointe : relancer `{commande}`"),
            Diagnostic::Incomplet(manque) => {
                let noms: Vec<&str> = manque.iter().map(|e| e.nom()).collect();
                format!("assets incomplets ({}) : lancer `{commande} --etapes {}`", noms.join(", "), noms.join(","))
            }
        }
    }
}

/// Diagnostic des assets de `sortie` pour `profil`, et pour le client d'empreinte `empreinte` s'il est connu.
pub fn diagnostiquer(sortie: &Path, profil: &str, empreinte: Option<&str>) -> Diagnostic {
    let Some(g) = Generation::lire(sortie) else { return Diagnostic::Absent };
    if g.profil != profil {
        return Diagnostic::AutreProfil(g.profil);
    }
    if empreinte.is_some_and(|e| e != g.client.empreinte) {
        return Diagnostic::AutreClient;
    }
    let manque: Vec<Etape> = Etape::TOUTES
        .into_iter()
        .filter(|e| e.indispensable())
        .filter(|e| g.etapes.get(e).is_none_or(|s| s.fichiers == 0) || e.constater(sortie, profil) == 0)
        .collect();
    if manque.is_empty() {
        Diagnostic::Complet
    } else {
        Diagnostic::Incomplet(manque)
    }
}

/// Secondes depuis l'epoque Unix.
pub fn maintenant() -> u64 {
    quest3d_plateforme::time::SystemTime::now().duration_since(quest3d_plateforme::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client() -> ClientDetecte {
        ClientDetecte {
            data: "Data".into(),
            langue: "enUS".into(),
            build: Some(12340),
            archives: vec![crate::client::Archive { nom: "common.MPQ".into(), taille: 1 }],
            correctifs_supplementaires: vec![],
            empreinte: "abc".into(),
        }
    }

    #[test]
    fn le_diagnostic_suit_le_fichier_et_le_disque() {
        let d = quest3d_plateforme::env::temp_dir().join(format!("quest3d-assets-gen-{}", std::process::id()));
        let _ = quest3d_plateforme::fs::remove_dir_all(&d);
        quest3d_plateforme::fs::create_dir_all(&d).unwrap();
        assert_eq!(diagnostiquer(&d, "wotlk-hd", None), Diagnostic::Absent);
        let mut g = Generation::nouvelle("wotlk-hd", &client());
        g.noter(Etape::Ui, Origine::Constatee, 2, 1);
        g.ecrire(&d).unwrap();
        assert_eq!(Generation::lire(&d).unwrap(), g, "relu a l'identique");
        assert_eq!(diagnostiquer(&d, "wotlk-stock", None), Diagnostic::AutreProfil("wotlk-hd".into()));
        assert_eq!(diagnostiquer(&d, "wotlk-hd", Some("zzz")), Diagnostic::AutreClient);
        // Note dans le fichier mais absent du disque : manquant quand meme.
        assert_eq!(diagnostiquer(&d, "wotlk-hd", Some("abc")), Diagnostic::Incomplet(vec![Etape::Ui, Etape::Polices, Etape::Modeles]));
        for (chemin, e) in [("ui/compiled_lua/wotlk-hd/Interface/x.lua", Etape::Ui), ("fonts/FRIZQT__.TTF", Etape::Polices), ("objects/characters/human_male.glb", Etape::Modeles)] {
            quest3d_plateforme::fs::create_dir_all(d.join(chemin).parent().unwrap()).unwrap();
            quest3d_plateforme::fs::write(d.join(chemin), "x").unwrap();
            g.noter(e, Origine::Constatee, 1, 1);
        }
        g.ecrire(&d).unwrap();
        assert!(diagnostiquer(&d, "wotlk-hd", Some("abc")).est_complet());
        assert!(Diagnostic::Absent.message("wotlk-hd").contains("--constater"));
        let _ = quest3d_plateforme::fs::remove_dir_all(&d);
    }
}
