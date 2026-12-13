use std::collections::HashMap;
use quest3d_formats::dbc::DbcTable;
use quest3d_formats::m2::{M2Model, M2Skin};
use quest3d_mpq::MpqSet;
use serde::{Deserialize, Serialize};

/// Index de `CharHairGeosets.dbc` et `CharacterFacialHairStyles.dbc`
#[derive(Default, Clone, Serialize, Deserialize)]
pub struct CharGeosetIndex {
    /// (race, sex, hair_style_id) -> geoset actif du groupe 0
    hair_scalp: HashMap<(u8, u8, u8), u16>,
    /// (race, sex, facial_hair_id) -> (geoset100, geoset200, geoset300)
    facial: HashMap<(u8, u8, u8), (u16, u16, u16)>,
}

impl CharGeosetIndex {
    pub fn load(mpq_set: &MpqSet) -> Self {
        let mut index = Self::default();

        if let Some(bytes) = mpq_set.read(r"DBFilesClient\CharHairGeosets.dbc") {
            if let Ok(table) = DbcTable::parse(&bytes) {
                for i in 0..table.record_count {
                    if let Some(row) = table.get_row_by_index(i) {
                        let race = row.get_u32(1) as u8;
                        let sex = row.get_u32(2) as u8;
                        let variation = row.get_u32(3) as u8;
                        let geoset = row.get_u32(4) as u16;
                        let show_scalp = table.field_count > 5 && row.get_u32(5) != 0;
                        index.hair_scalp.insert((race, sex, variation), if show_scalp { 1 } else { geoset });
                    }
                }
            }
        }

        if let Some(bytes) = mpq_set.read(r"DBFilesClient\CharacterFacialHairStyles.dbc") {
            if let Ok(table) = DbcTable::parse(&bytes) {
                let (f100, f300, f200) = if table.field_count >= 9 { (6, 7, 8) } else { (3, 4, 5) };
                for i in 0..table.record_count {
                    if let Some(row) = table.get_row_by_index(i) {
                        let race = row.get_u32(0) as u8;
                        let sex = row.get_u32(1) as u8;
                        let variation = row.get_u32(2) as u8;
                        let g100 = row.get_u32(f100) as u16;
                        let g300 = row.get_u32(f300) as u16;
                        let g200 = row.get_u32(f200) as u16;
                        index.facial.insert((race, sex, variation), (g100, g200, g300));
                    }
                }
            }
        }

        index
    }

    /// TSK-366 : geoset de cuir chevelu de la coiffure (`CharHairGeosets.dbc`, WoWDBDefs : `GeosetID`). Une
    /// ligne absente ou un geoset 0 garde le crâne nu, geoset 1 du groupe 0 (wowdev wiki, M2 « Geosets »). Voir
    /// `src/char_composite.rs::selected_hair_scalp` (fix jumeau, commit a525058) pour le bug corrigé ici.
    pub fn selected_hair_scalp(&self, race: u8, sex: u8, hair_style_id: u8) -> u16 {
        const CRANE_NU: u16 = 1;
        self.hair_scalp.get(&(race, sex, hair_style_id)).copied().filter(|&g| g != 0).unwrap_or(CRANE_NU)
    }

    pub fn selected_facial(&self, race: u8, sex: u8, facial_hair_id: u8) -> (u16, u16, u16) {
        match self.facial.get(&(race, sex, facial_hair_id)) {
            Some(&(g100, g200, g300)) => (100 + g100, 200 + g200, 300 + g300),
            None => (100, 200, 300),
        }
    }
}

/// TSK-1449 : le 1xx a dessiner pour ce modele. Un 1xx dont un lot prend la peau (texture de type 1) est une
/// machoire (morts-vivants), pas une pilosite : quand le 1xx `choisi` n'existe pas dans le modele, la premiere
/// machoire, sinon le bas du visage est troue (morte-vivante : `CharacterFacialHairStyles` ne donne que 100, et le
/// modele n'a que 102 et 104). Sans machoire (pilosite seule), `choisi` : rien n'est dessine, comme avant.
pub fn geoset_100_du_modele(choisi: u16, m2: &M2Model, skin: &M2Skin) -> u16 {
    if skin.submeshes.iter().any(|s| s.id == choisi) {
        return choisi;
    }
    skin.batches
        .iter()
        .filter(|b| m2.texture_lookup_table.get(b.texture_combo_index as usize).and_then(|&i| m2.textures.get(i as usize)).is_some_and(|t| t.texture_type == 1))
        .filter_map(|b| skin.submeshes.get(b.skin_section_index as usize))
        .map(|s| s.id)
        .filter(|id| id / 100 == 1)
        .min()
        .unwrap_or(choisi)
}
