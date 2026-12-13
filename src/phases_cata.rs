//! TSK-1353 -- Phases Cata (`SMSG_PHASE_SHIFT_CHANGE`).
//!
//! Le serveur ne montre au joueur que les objets de ses phases : cote client, il reste le **remplacement de
//! terrain**. Une carte « visible » du paquet (`VisibleMapIDs`, par exemple une variante phasee de Gilneas) remplace,
//! pour chaque tuile qu'elle possede, la tuile de la carte de base. `read_adt_bytes` (adt_loader) passe par
//! [`dossier_de_la_tuile`] ; au changement de phase, les tuiles chargees dont la source change sont rechargees
//! (`StreamedTiles::a_recharger`).

use std::sync::RwLock;

/// Dossiers (`Map.Directory`) des cartes de remplacement actives, dans l'ordre du serveur, chacun avec le dossier de la
/// carte pour laquelle le serveur l'a envoye (le remplacement ne vaut que pour elle).
static REMPLACEMENTS: RwLock<Vec<(String, String)>> = RwLock::new(Vec::new());

/// Changement en attente pour le streaming des tuiles : (anciens, nouveaux) dossiers.
#[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
static CHANGEMENT: std::sync::Mutex<Option<(Vec<(String, String)>, Vec<(String, String)>)>> = std::sync::Mutex::new(None);

/// Remplace les dossiers actifs ; `true` s'ils ont change (le streaming recharge alors les tuiles touchees).
pub fn definir_les_remplacements(dossiers: Vec<(String, String)>) -> bool {
    let mut actuels = REMPLACEMENTS.write().unwrap_or_else(|e| e.into_inner());
    if *actuels == dossiers {
        return false;
    }
    let anciens = std::mem::replace(&mut *actuels, dossiers.clone());
    let mut c = CHANGEMENT.lock().unwrap_or_else(|e| e.into_inner());
    let anciens = c.take().map_or(anciens, |(a, _)| a);
    *c = Some((anciens, dossiers));
    true
}

/// Le changement de remplacements a appliquer aux tuiles chargees (pris une fois).
#[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
pub fn prendre_le_changement() -> Option<(Vec<(String, String)>, Vec<(String, String)>)> {
    CHANGEMENT.lock().unwrap_or_else(|e| e.into_inner()).take()
}

pub fn remplacements() -> Vec<(String, String)> {
    REMPLACEMENTS.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Dossier d'ou lire la tuile `(tx, ty)` de `continent` : le premier remplacement actif qui la possede (`existe`
/// teste le chemin ADT), sinon le continent lui-meme.
pub fn dossier_de_la_tuile(continent: &str, tx: u32, ty: u32, existe: impl Fn(&str) -> bool) -> String {
    choisir(&remplacements(), continent, tx, ty, existe)
}

pub fn choisir(remplacements: &[(String, String)], continent: &str, tx: u32, ty: u32, existe: impl Fn(&str) -> bool) -> String {
    remplacements
        .iter()
        .find(|(d, base)| base.eq_ignore_ascii_case(continent) && !d.eq_ignore_ascii_case(continent) && existe(&format!(r"World\Maps\{d}\{d}_{tx}_{ty}.adt")))
        .map(|(d, _)| d.clone())
        .unwrap_or_else(|| continent.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tsk1353_une_carte_visible_remplace_seulement_ses_tuiles() {
        let r = vec![("Gilneas".to_string(), "Gilneas2".to_string())];
        let existe = |c: &str| c == r"World\Maps\Gilneas\Gilneas_29_34.adt";
        assert_eq!(choisir(&r, "Gilneas2", 29, 34, existe), "Gilneas");
        assert_eq!(choisir(&r, "Gilneas2", 30, 40, existe), "Gilneas2");
        // Seulement pour la carte d'ou vient le paquet : pas sur Kalimdor (connexion mal resolue).
        assert_eq!(choisir(&r, "Kalimdor", 29, 34, existe), "Kalimdor");
        assert_eq!(choisir(&[], "Gilneas2", 29, 34, existe), "Gilneas2");
    }
}
