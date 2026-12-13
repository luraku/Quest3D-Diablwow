//! TSK-953 -- `CharTitles.dbc` : les titres (id, condition, nom masculin en 16 langues + masque,
//! nom feminin en 16 langues + masque, bit du masque `PLAYER__FIELD_KNOWN_TITLES`), 37 colonnes
//! en 3.3.5a. Disposition posee de memoire, verifiee par le nombre de colonnes.

use std::sync::OnceLock;

use bevy::prelude::*;
use quest3d_formats::dbc::DbcTable;
use quest3d_mpq::MpqSet;

/// (bit, nom masculin, nom feminin), par exemple « %s le Patient ».
static TITRES: OnceLock<Vec<(u32, String, String)>> = OnceLock::new();

pub fn installer(mpq: &MpqSet) {
    let Some(octets) = mpq.read(r"DBFilesClient\CharTitles.dbc") else {
        warn!("[titres] CharTitles.dbc introuvable");
        return;
    };
    let Ok(t) = DbcTable::parse(&octets) else { return };
    if t.field_count != 37 {
        warn!("[titres] CharTitles.dbc : {} colonnes, disposition inconnue", t.field_count);
        return;
    }
    let mut liste = Vec::new();
    for r in (0..t.record_count).filter_map(|i| t.get_row_by_index(i)) {
        // Francais (colonne 4 / 21) puis anglais (2 / 19).
        let masculin = [4usize, 2].into_iter().map(|c| r.get_string(c)).find(|s| !s.is_empty()).unwrap_or("");
        let feminin = [21usize, 19].into_iter().map(|c| r.get_string(c)).find(|s| !s.is_empty()).unwrap_or(masculin);
        if !masculin.is_empty() {
            liste.push((r.get_u32(36), masculin.to_string(), feminin.to_string()));
        }
    }
    info!("[titres] {} titres", liste.len());
    let _ = TITRES.set(liste);
}

pub fn liste() -> Vec<(u32, String, String)> {
    TITRES.get().cloned().unwrap_or_default()
}
