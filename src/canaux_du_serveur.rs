//! TSK-950 -- `ChatChannels.dbc` : les canaux du serveur (General, Commerce, Defense locale,
//! Recherche de groupe, Defense du monde, Recrutement de guilde). 3.3.5a : 37 colonnes (id,
//! drapeaux, faction, nom en 16 langues + masque, raccourci en 16 langues + masque).
//! Disposition posee de memoire, verifiee par le nombre de colonnes.

use std::sync::OnceLock;

use bevy::prelude::*;
use quest3d_formats::dbc::DbcTable;
use quest3d_mpq::MpqSet;

/// `CHANNEL_DBC_FLAG_*` : canal lie a la zone (son nom porte la zone), canal de ville.
const DRAPEAU_ZONE: u32 = 0x10;
const DRAPEAU_VILLE: u32 = 0x20;

static CANAUX: OnceLock<Vec<(u32, String, u32)>> = OnceLock::new();

pub fn installer(mpq: &MpqSet) {
    let Some(octets) = mpq.read(r"DBFilesClient\ChatChannels.dbc") else {
        warn!("[canaux] ChatChannels.dbc introuvable : aucun canal du serveur propose");
        return;
    };
    let Ok(t) = DbcTable::parse(&octets) else { return };
    if t.field_count != 37 {
        warn!("[canaux] ChatChannels.dbc : {} colonnes, disposition inconnue", t.field_count);
        return;
    }
    let mut liste = Vec::new();
    for r in (0..t.record_count).filter_map(|i| t.get_row_by_index(i)) {
        // Francais (colonne 5) puis anglais (3).
        let nom = [5usize, 3].into_iter().map(|c| r.get_string(c)).find(|s| !s.is_empty()).unwrap_or("");
        if !nom.is_empty() {
            liste.push((r.get_u32(0), nom.to_string(), r.get_u32(1)));
        }
    }
    info!("[canaux] {} canaux du serveur", liste.len());
    let _ = CANAUX.set(liste);
}

/// Les canaux du serveur (id, nom), pour `EnumerateServerChannels`.
pub fn liste() -> Vec<(u32, String)> {
    CANAUX.get().map(|l| l.iter().map(|(id, nom, _)| (*id, nom.clone())).collect()).unwrap_or_default()
}

/// Id et nom complet a envoyer pour `nom` : un canal du serveur prend sa zone (« General - Foret
/// d'Elwynn ») ou « Ville » ; un autre nom est un canal libre (id 0).
pub fn resoudre(nom: &str, zone: &str) -> (u32, String) {
    let base = nom.split(" - ").next().unwrap_or(nom).trim();
    let Some((id, nom_dbc, drapeaux)) = CANAUX.get().and_then(|l| l.iter().find(|(_, n, _)| n.eq_ignore_ascii_case(base))) else {
        return (0, nom.to_string());
    };
    let complet = if drapeaux & DRAPEAU_ZONE != 0 && !zone.is_empty() {
        format!("{nom_dbc} - {zone}")
    } else if drapeaux & DRAPEAU_VILLE != 0 {
        format!("{nom_dbc} - Ville")
    } else {
        nom_dbc.clone()
    };
    (*id, complet)
}
