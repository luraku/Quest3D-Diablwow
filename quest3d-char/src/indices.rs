use std::collections::HashMap;
use quest3d_formats::dbc::DbcTable;
use quest3d_mpq::MpqSet;
use serde::{Deserialize, Serialize};

use crate::types::Personnalisation;

/// Entrée d'apparence résolue depuis `CharSections.dbc`
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ResolvedCharSections {
    pub body_skin: String,
    pub skin_extra: String,
    pub face_lower: String,
    pub face_upper: String,
    pub facial_hair_lower: String,
    pub facial_hair_upper: String,
    pub hair: String,
    pub underwear: Vec<String>,
}

/// Index de `CharSections.dbc` en mémoire
#[derive(Default, Clone, Serialize, Deserialize)]
#[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
pub struct CharSectionsIndex {
    /// (race, gender, base_section, variation, color) -> (tex1, tex2, tex3)
    pub records: HashMap<(u8, u8, u8, u8, u8), (String, String, String)>,
}

impl CharSectionsIndex {
    pub fn load(mpq_set: &MpqSet) -> Self {
        let mut index = Self::default();
        let Some(bytes) = mpq_set.read(r"DBFilesClient\CharSections.dbc") else {
            return index;
        };

        let Ok(table) = DbcTable::parse(&bytes) else {
            return index;
        };

        let sample_count = table.record_count.min(20);
        let mut large_count = 0usize;
        let mut small_count = 0usize;
        for i in 0..sample_count {
            if let Some(row) = table.get_row_by_index(i) {
                if row.get_u32(4) > 50 {
                    large_count += 1;
                } else {
                    small_count += 1;
                }
            }
        }
        let wotlk_texture_first = large_count > small_count;
        let (variation_field, color_field, tex1_field, tex2_field, tex3_field) = if wotlk_texture_first {
            (8, 9, 4, 5, 6)
        } else {
            (4, 5, 6, 7, 8)
        };

        for i in 0..table.record_count {
            if let Some(row) = table.get_row_by_index(i) {
                let race = row.get_u32(1) as u8;
                let gender = row.get_u32(2) as u8;
                let section = row.get_u32(3) as u8;
                let variation = row.get_u32(variation_field) as u8;
                let color = row.get_u32(color_field) as u8;
                let tex1 = row.get_string(tex1_field).to_string();
                let tex2 = row.get_string(tex2_field).to_string();
                let tex3 = row.get_string(tex3_field).to_string();

                index.records.insert((race, gender, section, variation, color), (tex1, tex2, tex3));
            }
        }
        index
    }

    /// Résout les textures d'apparence pour une combinaison de race, genre et personnalisation
    pub fn resolve(&self, p: Personnalisation) -> ResolvedCharSections {
        let Personnalisation {
            race,
            sexe: gender,
            peau: skin,
            visage: face,
            coiffure: hair_style,
            couleur_cheveux: hair_color,
            pilosite: facial_hair,
        } = p;
        let mut out = ResolvedCharSections::default();

        // 1. Peau de base (Section 0)
        if let Some((t1, t2, _)) = self.records.get(&(race, gender, 0, 0, skin))
            .or_else(|| self.records.get(&(race, gender, 0, 0, 0)))
        {
            out.body_skin = t1.clone();
            out.skin_extra = t2.clone();
        }

        // 2. Visage (Section 1)
        if let Some((t1, t2, _)) = self.records.get(&(race, gender, 1, face, skin))
            .or_else(|| self.records.get(&(race, gender, 1, face, 0)))
            .or_else(|| self.records.get(&(race, gender, 1, 0, skin)))
            .or_else(|| self.records.get(&(race, gender, 1, 0, 0)))
        {
            out.face_lower = t1.clone();
            out.face_upper = t2.clone();
        }

        // 2b. Pilosité / tatouages faciaux (Section 2)
        if let Some((t1, t2, _)) = self.records.get(&(race, gender, 2, facial_hair, hair_color))
            .or_else(|| self.records.get(&(race, gender, 2, facial_hair, 0)))
        {
            out.facial_hair_lower = t1.clone();
            out.facial_hair_upper = t2.clone();
        }

        // 3. Cheveux (Section 3)
        if let Some((t1, _, _)) = self.records.get(&(race, gender, 3, hair_style, hair_color))
            .or_else(|| self.records.get(&(race, gender, 3, 0, hair_color)))
            .or_else(|| self.records.get(&(race, gender, 3, hair_style, 0)))
            .or_else(|| self.records.get(&(race, gender, 3, 0, 0)))
        {
            out.hair = t1.clone();
        }

        // 4. Sous-vêtements (Section 4)
        if let Some((t1, t2, t3)) = self.records.get(&(race, gender, 4, 0, skin))
            .or_else(|| self.records.get(&(race, gender, 4, 0, 0)))
        {
            if !t1.is_empty() { out.underwear.push(t1.clone()); }
            if !t2.is_empty() { out.underwear.push(t2.clone()); }
            if !t3.is_empty() { out.underwear.push(t3.clone()); }
        }

        out
    }
}

/// Index de `ItemDisplayInfo.dbc` en mémoire
#[derive(Default, Clone, Serialize, Deserialize)]
pub struct ItemDisplayInfoIndex {
    /// display_id -> (arm_upper, arm_lower, hands, torso_upper, torso_lower, leg_upper, leg_lower, foot)
    pub textures: HashMap<u32, [String; 8]>,
    /// display_id -> helmet_geoset_vis_id
    pub helmet_geoset_vis: HashMap<u32, u32>,
    /// display_id -> texture_left (cape texture)
    pub cape_textures: HashMap<u32, String>,
    /// display_id -> [geoset_group_1, geoset_group_2, geoset_group_3]
    pub geoset_groups: HashMap<u32, [u32; 3]>,
    /// TSK-709 C03 : display_id -> (nom du modele M2 d'arme ou de bouclier, nom de texture).
    /// Paire gauche d'abord, paire droite quand la gauche est vide (regle de WoWee,
    /// `readItemDisplayArt`) : champs 1/3 puis 2/4 de `ItemDisplayInfo.dbc`.
    #[serde(default)]
    pub weapon_art: HashMap<u32, (String, String)>,
    /// TSK-780 : champs 1 a 4 de `ItemDisplayInfo.dbc` tels quels : modele gauche,
    /// modele droit, texture gauche, texture droite. Casque (gauche seul) et
    /// epaulieres (gauche = epaule gauche, droit = epaule droite) s'en servent.
    #[serde(default)]
    pub modeles_objet: HashMap<u32, [String; 4]>,
}

impl ItemDisplayInfoIndex {
    pub fn load(mpq_set: &MpqSet) -> Self {
        let mut index = Self::default();
        let Some(bytes) = mpq_set.read(r"DBFilesClient\ItemDisplayInfo.dbc") else {
            return index;
        };

        let Ok(table) = DbcTable::parse(&bytes) else {
            return index;
        };

        let is_wotlk = table.field_count >= 25;
        let cape_tex_field = 3;
        let (gg1_field, gg2_field, gg3_field) = if is_wotlk { (7, 8, 9) } else { (6, 7, 8) };
        let tex_base_field = if is_wotlk { 15 } else { 14 };
        let helmet_vis_field = if is_wotlk { 11 } else { 10 };

        for i in 0..table.record_count {
            if let Some(row) = table.get_row_by_index(i) {
                let id = row.get_u32(0);
                let texture_left = row.get_string(cape_tex_field);
                if !texture_left.is_empty() {
                    index.cape_textures.insert(id, texture_left.to_string());
                }

                let g0 = row.get_u32(gg1_field);
                let g1 = row.get_u32(gg2_field);
                let g2 = row.get_u32(gg3_field);
                if g0 > 0 || g1 > 0 || g2 > 0 {
                    index.geoset_groups.insert(id, [g0, g1, g2]);
                }

                let mut texs = [
                    String::new(), String::new(), String::new(), String::new(),
                    String::new(), String::new(), String::new(), String::new(),
                ];
                for (slot_idx, offset) in (0..8).enumerate() {
                    let s = row.get_string(tex_base_field + offset);
                    if !s.is_empty() {
                        texs[slot_idx] = s.to_string();
                    }
                }
                index.textures.insert(id, texs);

                let quatre = [1, 2, 3, 4].map(|c| row.get_string(c).to_string());
                if quatre.iter().any(|t| !t.is_empty()) {
                    index.modeles_objet.insert(id, quatre);
                }
                let (gauche, droite) = (row.get_string(1), row.get_string(2));
                let (modele, texture) = if !gauche.is_empty() {
                    (gauche, row.get_string(3))
                } else {
                    (droite, row.get_string(4))
                };
                if !modele.is_empty() {
                    index.weapon_art.insert(id, (modele.to_string(), texture.to_string()));
                }

                let helmet_vis = row.get_u32(helmet_vis_field);
                if helmet_vis > 0 {
                    index.helmet_geoset_vis.insert(id, helmet_vis);
                }
            }
        }
        index
    }

    pub fn get_modeles_objet(&self, display_id: u32) -> Option<&[String; 4]> {
        self.modeles_objet.get(&display_id)
    }

    pub fn get_weapon_art(&self, display_id: u32) -> Option<&(String, String)> {
        self.weapon_art.get(&display_id)
    }

    pub fn get_textures(&self, display_id: u32) -> Option<&[String; 8]> {
        self.textures.get(&display_id)
    }

    pub fn get_cape_texture(&self, display_id: u32) -> Option<&str> {
        self.cape_textures.get(&display_id).map(|s| s.as_str())
    }

    /// Robe 3D (`1301 + geosetGroup[2]`) d'un torse. TSK-775 : `geosetGroup[0]` est le groupe des manches
    /// (`801 + valeur`, cf. `quest3d_donnees_modernes::personnage_hd::geosets_d_equipement`, WoWee) ; le compter
    /// comme une robe habillait d'une jupe 668 PNJ du client 3.3.5a (dont 214 elfes de sang), cuisses et genoux masques.
    pub fn is_robe(&self, display_id: u32) -> bool {
        self.geoset_groups.get(&display_id).map(|g| g[2] > 0).unwrap_or(false)
    }

    /// TSK-1429 : gants, manches et robe d'un personnage habillé (`equipes` indexé par emplacement
    /// d'inventaire), d'après [`crate::filter::geosets_d_equipement`] ; `present` : sous-maillages du modèle.
    pub fn geosets_d_equipement(&self, equipes: &[Option<u32>], present: impl Fn(u16) -> bool) -> crate::filter::GeosetsDEquipement {
        crate::filter::geosets_d_equipement(
            |emplacement| equipes.get(emplacement).copied().flatten().and_then(|d| self.geoset_groups.get(&d).copied()),
            present,
        )
    }
}

#[cfg(test)]
mod tests_robe {
    use super::*;

    /// TSK-775 : un torse a manches seules (`[1, 0, 0]`) n'est pas une robe ; `geosetGroup[2]` en fait une.
    #[test]
    fn tsk775_des_manches_ne_font_pas_une_robe() {
        let mut index = ItemDisplayInfoIndex::default();
        index.geoset_groups.insert(1, [1, 0, 0]);
        index.geoset_groups.insert(2, [0, 0, 1]);
        index.geoset_groups.insert(3, [1, 0, 1]);
        assert!(!index.is_robe(1));
        assert!(index.is_robe(2) && index.is_robe(3));
        assert!(!index.is_robe(4));
    }
}

#[cfg(test)]
mod tests_armes {
    use super::*;

    /// TSK-709 C03, client reel : les display_id des anciennes tables `.glb` (epees, haches, masses,
    /// dagues, batons, boucliers) ont un modele d'arme ou de bouclier present dans les MPQ.
    #[test]
    fn les_display_id_d_armes_ont_un_modele_dans_les_mpq() {
        let d = quest3d_mpq::chemin_du_client_de_test();
        let Ok(set) = MpqSet::open(d, &[format!("{d}/enUS")]) else {
            eprintln!("client WotLK absent : test ignore");
            return;
        };
        let index = ItemDisplayInfoIndex::load(&set);
        for id in [1542u32, 43638, 14029, 22291, 5194, 43812, 8690, 6442, 472, 18730, 47921] {
            let (modele, _) = index.get_weapon_art(id).unwrap_or_else(|| panic!("display {id} : aucun modele"));
            let nom = modele.trim().replace('/', "\\");
            let nom = if nom.to_ascii_lowercase().ends_with(".m2") { nom } else { format!("{}.m2", nom.trim_end_matches(".mdx")) };
            let trouve = [r"Item\ObjectComponents\Weapon\", r"Item\ObjectComponents\Shield\"]
                .iter()
                .any(|d| set.has_file(&format!("{d}{nom}")));
            assert!(trouve, "display {id} : {nom} absent des MPQ");
        }
    }
}
