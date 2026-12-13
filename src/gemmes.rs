//! TSK-955 -- tables des gemmes et du barbier : `GemProperties.dbc` (id, enchantement, max en
//! inventaire, max sur l'objet, couleurs), `SpellItemEnchantment.dbc` (38 colonnes en 3.3.5a :
//! nom en 16 langues des colonnes 14 a 29, masque 30, gemme en 33), `BarberShopStyle.dbc`
//! (40 colonnes : type 1, nom 2.., cout relatif 36, race 37, sexe 38, donnee 39) et
//! `gtBarberShopCostBase.dbc` (une colonne, une ligne par niveau). Dispositions posees de
//! memoire, verifiees par le nombre de colonnes.

use std::collections::HashMap;
use std::sync::OnceLock;

use bevy::prelude::*;
use quest3d_lua::state::StyleDeBarbier;
use quest3d_formats::dbc::DbcTable;
use quest3d_mpq::MpqSet;

#[derive(Default, Clone)]
pub struct Tables {
    /// `GemProperties` : id -> (enchantement, couleurs).
    pub proprietes: HashMap<u32, (u32, u32)>,
    /// `SpellItemEnchantment` des gemmes : enchantement -> (gemme, nom).
    pub enchantements: HashMap<u32, (u32, String)>,
    pub styles: Vec<StyleDeBarbier>,
    /// Cout de base du barbier par niveau (indice = niveau - 1), en cuivre.
    pub couts: Vec<u32>,
}

static TABLES: OnceLock<Tables> = OnceLock::new();

pub fn installer(mpq: &MpqSet) {
    let lire = |chemin: &str, colonnes: usize| -> Option<DbcTable> {
        let Some(octets) = mpq.read(chemin) else {
            warn!("[gemmes] {chemin} introuvable");
            return None;
        };
        let t = DbcTable::parse(&octets).ok()?;
        if t.field_count != colonnes {
            warn!("[gemmes] {chemin} : {} colonnes, disposition inconnue", t.field_count);
            return None;
        }
        Some(t)
    };
    let mut tables = Tables::default();
    if let Some(t) = lire(r"DBFilesClient\GemProperties.dbc", 5) {
        for r in (0..t.record_count).filter_map(|i| t.get_row_by_index(i)) {
            tables.proprietes.insert(r.get_u32(0), (r.get_u32(1), r.get_u32(4)));
        }
    }
    if let Some(t) = lire(r"DBFilesClient\SpellItemEnchantment.dbc", 38) {
        for r in (0..t.record_count).filter_map(|i| t.get_row_by_index(i)) {
            let gemme = r.get_u32(33);
            if gemme == 0 {
                continue;
            }
            let nom = [16usize, 14].into_iter().map(|c| r.get_string(c)).find(|s| !s.is_empty()).unwrap_or("");
            tables.enchantements.insert(r.get_u32(0), (gemme, nom.to_string()));
        }
    }
    if let Some(t) = lire(r"DBFilesClient\BarberShopStyle.dbc", 40) {
        for r in (0..t.record_count).filter_map(|i| t.get_row_by_index(i)) {
            let nom = [4usize, 2].into_iter().map(|c| r.get_string(c)).find(|s| !s.is_empty()).unwrap_or("");
            tables.styles.push(StyleDeBarbier {
                genre: r.get_u32(1),
                nom: nom.to_string(),
                race: r.get_u32(37),
                sexe: r.get_u32(38),
                donnee: r.get_u32(39),
                cout: r.get_f32(36),
            });
        }
    }
    if let Some(t) = lire(r"DBFilesClient\gtBarberShopCostBase.dbc", 1) {
        tables.couts = (0..t.record_count).filter_map(|i| t.get_row_by_index(i)).map(|r| r.get_f32(0) as u32).collect();
    }
    info!("[gemmes] {} proprietes, {} enchantements de gemme, {} styles de barbier", tables.proprietes.len(), tables.enchantements.len(), tables.styles.len());
    let _ = TABLES.set(tables);
}

pub fn tables() -> Tables {
    TABLES.get().cloned().unwrap_or_default()
}

pub fn pretes() -> bool {
    TABLES.get().is_some()
}
