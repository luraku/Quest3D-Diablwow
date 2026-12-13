//! TSK-1009 etape 3 -- les polices du client : `Fonts\*.ttf` des MPQ, copiees en minuscules dans
//! `assets/fonts/`, la ou `quest3d-gui` les cherche (`police_embarquee` : `frizqt__.ttf`,
//! `arialn.ttf`, `friends.ttf`, `morpheus.ttf`, `skurri.ttf`). Une police attendue que le client
//! n'a pas (selon la langue, `FRIENDS.TTF` peut manquer) est remplacee par Friz Quadrata, comme le
//! fait le client quand il ne trouve pas une police ; sans Friz Quadrata, l'etape echoue.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::path::Path;

use quest3d_mpq::MpqSet;

/// Les polices que le client Quest3D charge par leur nom.
pub const POLICES_ATTENDUES: [&str; 5] = ["frizqt__.ttf", "arialn.ttf", "friends.ttf", "morpheus.ttf", "skurri.ttf"];
/// La police par defaut, qui remplace une police absente.
pub const POLICE_PAR_DEFAUT: &str = "frizqt__.ttf";

/// Ce que l'etape a fait.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Rapport {
    /// Polices extraites des archives (nom en minuscules).
    pub extraites: Vec<String>,
    /// Polices attendues absentes du client, remplacees par Friz Quadrata.
    pub remplacees: Vec<String>,
    pub erreurs: Vec<String>,
}

impl Rapport {
    pub fn reussi(&self) -> bool {
        self.erreurs.is_empty() && self.extraites.iter().any(|p| p == POLICE_PAR_DEFAUT)
    }
}

/// Les `Fonts\*.ttf` des listes des archives, plus les polices attendues (archives sans liste).
pub fn polices_du_client(set: &MpqSet) -> Vec<String> {
    let mut noms: Vec<String> = set
        .liste_des_fichiers()
        .into_iter()
        .filter(|n| {
            let b = n.to_ascii_lowercase();
            b.starts_with("fonts\\") && b.ends_with(".ttf") && !b[6..].contains('\\')
        })
        .collect();
    for attendue in POLICES_ATTENDUES {
        if !noms.iter().any(|n| n[6..].eq_ignore_ascii_case(attendue)) {
            noms.push(format!("Fonts\\{}", attendue.to_ascii_uppercase()));
        }
    }
    noms.sort_by_key(|n| n.to_ascii_lowercase());
    noms
}

/// Extrait les polices dans `<sortie>/fonts`.
pub fn produire(set: &MpqSet, sortie: &Path) -> Rapport {
    let dossier = sortie.join("fonts");
    let mut r = Rapport::default();
    if let Err(e) = quest3d_plateforme::fs::create_dir_all(&dossier) {
        r.erreurs.push(format!("{} : {e}", dossier.display()));
        return r;
    }
    for nom in polices_du_client(set) {
        let Some(octets) = set.read(&nom) else { continue };
        let fichier = nom[6..].to_ascii_lowercase();
        match quest3d_plateforme::fs::write(dossier.join(&fichier), &octets) {
            Ok(()) => r.extraites.push(fichier),
            Err(e) => r.erreurs.push(format!("{fichier} : {e}")),
        }
    }
    if !r.extraites.iter().any(|p| p == POLICE_PAR_DEFAUT) {
        r.erreurs.push("Fonts\\FRIZQT__.TTF introuvable dans les archives du client".to_string());
        return r;
    }
    for attendue in POLICES_ATTENDUES {
        if !r.extraites.iter().any(|p| p == attendue) {
            match quest3d_plateforme::fs::copy(dossier.join(POLICE_PAR_DEFAUT), dossier.join(attendue)) {
                Ok(_) => r.remplacees.push(attendue.to_string()),
                Err(e) => r.erreurs.push(format!("{attendue} : {e}")),
            }
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_mpq::ecriture::ecrire_une_archive;
    use std::path::PathBuf;

    fn dossier(nom: &str) -> PathBuf {
        let d = quest3d_plateforme::env::temp_dir().join(format!("quest3d-assets-polices-{nom}-{}", std::process::id()));
        let _ = quest3d_plateforme::fs::remove_dir_all(&d);
        quest3d_plateforme::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn les_polices_s_extraient_en_minuscules_et_une_absente_retombe_sur_friz() {
        let client = dossier("client");
        quest3d_plateforme::fs::write(
            client.join("common.MPQ"),
            ecrire_une_archive(&[
                ("Fonts\\FRIZQT__.TTF", b"friz"),
                ("Fonts\\ARIALN.TTF", b"arial"),
                ("Fonts\\skurri.ttf", b"skurri"),
                ("Fonts\\MORPHEUS.ttf", b"morpheus-base"),
                ("Fonts\\Sous\\Autre.ttf", b"ignoree"),
                ("Interface\\FrameXML\\Fonts.xml", b"<Ui/>"),
            ]),
        )
        .unwrap();
        // Le correctif l'emporte ; FRIENDS.TTF n'existe nulle part.
        quest3d_plateforme::fs::write(client.join("patch.MPQ"), ecrire_une_archive(&[("Fonts\\MORPHEUS.TTF", b"morpheus-patch")])).unwrap();
        let set = MpqSet::open(&client, &[] as &[&Path]).unwrap();
        let sortie = dossier("sortie");
        let r = produire(&set, &sortie);
        assert!(r.reussi(), "{r:?}");
        assert_eq!(r.remplacees, ["friends.ttf"]);
        let lire = |n: &str| quest3d_plateforme::fs::read(sortie.join("fonts").join(n)).unwrap();
        assert_eq!(lire("morpheus.ttf"), b"morpheus-patch");
        assert_eq!(lire("friends.ttf"), b"friz");
        assert_eq!(lire("skurri.ttf"), b"skurri");
        assert!(!sortie.join("fonts/autre.ttf").existe());

        // Sans Friz Quadrata : echec.
        let vide = dossier("vide");
        quest3d_plateforme::fs::write(vide.join("common.MPQ"), ecrire_une_archive(&[("Fonts\\ARIALN.TTF", b"arial")])).unwrap();
        let r = produire(&MpqSet::open(&vide, &[] as &[&Path]).unwrap(), &dossier("sortie-vide"));
        assert!(!r.reussi());
        for d in [client, sortie, vide] {
            let _ = quest3d_plateforme::fs::remove_dir_all(d);
        }
    }
}
