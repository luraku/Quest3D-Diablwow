//! TSK-1010 -- onglet GenAssets du launcher : produit les assets derives du client (TSK-1009) depuis
//! le client WotLK choisi dans le profil (`QUEST3D_MPQ_CLIENT`), pour le profil d'interface du profil
//! (`--profile`), dans `assets/` de la racine. Le travail tourne sur un fil a part ; son journal
//! s'affiche au fil de l'eau et le diagnostic se relit a la fin.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use quest3d_assets::{diagnostiquer, executer, Bilan, Demande, Diagnostic, Etape};

/// L'etat de l'onglet.
pub struct GenAssets {
    /// Etapes cochees, dans l'ordre de `Etape::TOUTES`.
    pub cochees: [bool; Etape::TOUTES.len()],
    pub forcer: bool,
    /// Dossier des retouches (`<dossier>/<profil>/*.patch`), vide pour aucune.
    pub retouches: String,
    pub journal: Arc<Mutex<Vec<String>>>,
    travail: Option<JoinHandle<Result<Bilan, String>>>,
    /// Dernier resultat : texte et succes.
    pub resultat: Option<(String, bool)>,
}

impl Default for GenAssets {
    fn default() -> Self {
        Self {
            cochees: [true; Etape::TOUTES.len()],
            forcer: false,
            retouches: std::env::var("QUEST3D_RETOUCHES").unwrap_or_default(),
            journal: Arc::default(),
            travail: None,
            resultat: None,
        }
    }
}

/// Dossier `assets` de la racine de Quest3D.
pub fn dossier_des_assets(racine: &Path) -> PathBuf {
    racine.join("assets")
}

/// Le diagnostic de ce qui est deja la (sans lire les MPQ : l'empreinte du client n'est verifiee que
/// si le client est donne et se detecte vite, ce qui est le cas : noms et tailles des archives).
pub fn diagnostic(racine: &Path, profil: &str, client: Option<&Path>) -> Diagnostic {
    let empreinte = client.and_then(|c| quest3d_assets::detecter_le_client(c).ok()).map(|c| c.empreinte);
    diagnostiquer(&dossier_des_assets(racine), profil, empreinte.as_deref())
}

impl GenAssets {
    pub fn en_cours(&self) -> bool {
        self.travail.as_ref().is_some_and(|t| !t.is_finished())
    }

    pub fn etapes(&self) -> Vec<Etape> {
        Etape::TOUTES.into_iter().zip(self.cochees).filter(|(_, c)| *c).map(|(e, _)| e).collect()
    }

    /// Lance la generation (ou le constat) sur un fil a part.
    pub fn lancer(&mut self, client: PathBuf, profil: String, racine: &Path, constater: bool) {
        if self.en_cours() {
            return;
        }
        let retouches = Some(PathBuf::from(self.retouches.trim())).filter(|p| !p.as_os_str().is_empty());
        let demande = Demande { client, profil, sortie: dossier_des_assets(racine), etapes: self.etapes(), forcer: self.forcer, constater, retouches, bases_du_monde: Vec::new() };
        let journal = self.journal.clone();
        if let Ok(mut j) = journal.lock() {
            j.clear();
        }
        self.resultat = None;
        self.travail = Some(std::thread::spawn(move || {
            executer(&demande, &mut |ligne| {
                if let Ok(mut j) = journal.lock() {
                    j.push(ligne);
                }
            })
        }));
    }

    /// Recupere le resultat d'un travail fini ; vrai s'il vient de finir.
    pub fn relever(&mut self) -> bool {
        if !self.travail.as_ref().is_some_and(|t| t.is_finished()) {
            return false;
        }
        let fini = self.travail.take().expect("travail").join();
        self.resultat = Some(match fini {
            Ok(Ok(b)) => (if b.reussi() { "Assets generes.".to_string() } else { format!("Generation incomplete ({} etape(s) indispensable(s) en echec).", b.echecs) }, b.reussi()),
            Ok(Err(e)) => (e, false),
            Err(_) => ("Le generateur s'est arrete sur une erreur interne.".to_string(), false),
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_etapes_cochees_suivent_l_ordre_du_generateur() {
        let mut g = GenAssets::default();
        assert_eq!(g.etapes(), Etape::TOUTES.to_vec());
        g.cochees = [true, false, true, false, false, false];
        assert_eq!(g.etapes(), vec![Etape::Ui, Etape::Modeles]);
    }

    #[test]
    fn un_client_introuvable_finit_en_erreur_sans_bloquer() {
        let racine = std::env::temp_dir().join(format!("quest3d-launcher-gen-{}", std::process::id()));
        let mut g = GenAssets::default();
        g.lancer(racine.join("pas-de-client"), "wotlk-stock".into(), &racine, false);
        while !g.relever() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let (texte, ok) = g.resultat.clone().unwrap();
        assert!(!ok && texte.starts_with("client"), "{texte}");
        let _ = std::fs::remove_dir_all(racine);
    }
}
