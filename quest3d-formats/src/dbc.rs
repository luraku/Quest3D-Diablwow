//! Lecteur de fichiers DBC (World of Warcraft Database Client / WDBC).
//! TSK-228 : Indexation en mémoire et extraction instantanée par ID.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::collections::HashMap;
use std::io;

pub struct DbcTable {
    pub record_count: usize,
    pub field_count: usize,
    pub record_size: usize,
    records_data: Vec<u8>,
    string_block: Vec<u8>,
    id_to_record_index: HashMap<u32, usize>,
}

impl DbcTable {
    pub fn parse(data: &[u8]) -> io::Result<Self> {
        if data.len() < 20 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "DBC trop court"));
        }

        let magic = &data[0..4];
        if magic != b"WDBC" {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "Magic WDBC invalide"));
        }

        let record_count = u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize;
        let field_count = u32::from_le_bytes(data[8..12].try_into().unwrap()) as usize;
        let record_size = u32::from_le_bytes(data[12..16].try_into().unwrap()) as usize;
        let string_block_size = u32::from_le_bytes(data[16..20].try_into().unwrap()) as usize;

        let records_start = 20;
        let records_len = record_count * record_size;
        let string_block_start = records_start + records_len;

        if string_block_start.saturating_add(string_block_size) > data.len() {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "DBC tronqué"));
        }

        let records_data = data[records_start..string_block_start].to_vec();
        let string_block = data[string_block_start..string_block_start + string_block_size].to_vec();

        let mut id_to_record_index = HashMap::with_capacity(record_count);
        for i in 0..record_count {
            let offset = i * record_size;
            if offset + 4 <= records_data.len() {
                let id = u32::from_le_bytes(records_data[offset..offset + 4].try_into().unwrap());
                id_to_record_index.insert(id, i);
            }
        }

        Ok(Self {
            record_count,
            field_count,
            record_size,
            records_data,
            string_block,
            id_to_record_index,
        })
    }

    /// TSK-982, TSK-1102 : `WDBC` ou `WDC3`/`WDC4`/`WDC5` (DB2), au meme format de lecture.
    pub fn parse_any(data: &[u8]) -> io::Result<Self> {
        if data.starts_with(b"WDC3") || data.starts_with(b"WDC4") || data.starts_with(b"WDC5") {
            let w = crate::db2::Db2::parse(data)?;
            let field_count = w.field_count;
            let record_size = field_count * 4;
            let mut records_data = Vec::with_capacity(w.rows.len() * record_size);
            let mut id_to_record_index = HashMap::with_capacity(w.rows.len());
            for (i, (ligne, id)) in w.rows.iter().zip(&w.ids).enumerate() {
                for f in 0..field_count {
                    records_data.extend_from_slice(&ligne.get(f).copied().unwrap_or(0).to_le_bytes());
                }
                id_to_record_index.entry(*id).or_insert(i);
            }
            return Ok(Self { record_count: w.rows.len(), field_count, record_size, records_data, string_block: w.string_block, id_to_record_index });
        }
        if data.starts_with(b"WDB2") || data.starts_with(b"WDC1") || data.starts_with(b"WDC2") {
            return Err(io::Error::new(io::ErrorKind::Unsupported, format!("format DB2 {} non gere (WDC3 a WDC5 seulement)", String::from_utf8_lossy(&data[0..4]))));
        }
        Self::parse(data)
    }

    pub fn get_row(&self, id: u32) -> Option<DbcRow<'_>> {
        let &row_idx = self.id_to_record_index.get(&id)?;
        Some(DbcRow {
            table: self,
            row_idx,
        })
    }

    pub fn get_row_by_index(&self, row_idx: usize) -> Option<DbcRow<'_>> {
        if row_idx >= self.record_count {
            return None;
        }
        Some(DbcRow {
            table: self,
            row_idx,
        })
    }

    pub fn get_string(&self, offset: usize) -> &str {
        if offset >= self.string_block.len() {
            return "";
        }
        let slice = &self.string_block[offset..];
        let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
        std::str::from_utf8(&slice[..end]).unwrap_or("")
    }
}

pub struct DbcRow<'a> {
    table: &'a DbcTable,
    row_idx: usize,
}

impl<'a> DbcRow<'a> {
    pub fn get_u32(&self, field_index: usize) -> u32 {
        let offset = self.row_idx * self.table.record_size + field_index * 4;
        if offset + 4 <= self.table.records_data.len() {
            u32::from_le_bytes(self.table.records_data[offset..offset + 4].try_into().unwrap())
        } else {
            0
        }
    }

    pub fn get_i32(&self, field_index: usize) -> i32 {
        self.get_u32(field_index) as i32
    }

    pub fn get_f32(&self, field_index: usize) -> f32 {
        f32::from_bits(self.get_u32(field_index))
    }

    pub fn get_string(&self, field_index: usize) -> &'a str {
        let str_offset = self.get_u32(field_index) as usize;
        self.table.get_string(str_offset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_mpq::MpqSet;
    use std::path::Path;

    /// TSK-367 : le CharSections.dbc du client WotLK 3.3.5a livré ici a une mise en
    /// page "textures-first" à 10 champs (Tex1 au champ 4, ColorIndex au champ 9),
    /// différente de la mise en page "variation-first" à 9 champs supposée ailleurs
    /// dans le code (voir CharSectionsIndex::load dans char_composite.rs). Ce test
    /// fige les faits bruts du fichier pour éviter une régression de mapping de colonnes.
    #[test]
    fn char_sections_dbc_has_wotlk_textures_first_layout() {
        let possible_dirs = [
            quest3d_mpq::chemin_du_client_de_test(),
            &quest3d_mpq::wow("Client/Data"),
        ];
        let mut base_dir = None;
        for dir in possible_dirs {
            if Path::new(dir).existe() {
                base_dir = Some(dir);
                break;
            }
        }
        let Some(data_dir) = base_dir else {
            eprintln!("Dossier WotLK non trouvé, test ignoré");
            return;
        };
        let enus_dir = format!("{}/enUS", data_dir);
        let mpq_set = MpqSet::open(data_dir, &[enus_dir]).expect("Ouverture MpqSet WotLK");
        let bytes = mpq_set
            .read(r"DBFilesClient\CharSections.dbc")
            .expect("CharSections.dbc introuvable");
        let table = DbcTable::parse(&bytes).expect("parse CharSections.dbc");
        assert_eq!(table.field_count, 10, "CharSections.dbc WotLK attendu à 10 champs");

        // Ligne 0 : Humain Mâle, Section 0 (peau), variation/couleur 0.
        let row0 = table.get_row_by_index(0).unwrap();
        assert_eq!(row0.get_u32(1), 1, "champ 1 = RaceID (Humain)");
        assert_eq!(row0.get_u32(2), 0, "champ 2 = SexID (Mâle)");
        assert_eq!(row0.get_u32(3), 0, "champ 3 = BaseSection (peau)");
        assert_eq!(row0.get_u32(9), 0, "champ 9 = ColorIndex, pas champ 5");
        assert_eq!(
            row0.get_string(4),
            r"Character\Human\Male\HumanMaleSkin00_00.blp",
            "champ 4 = TextureName1 réel (dépend de la couleur), pas champ 6"
        );

        // Ligne 1 : même combo, ColorIndex=1 -> le nom de texture doit changer en conséquence.
        let row1 = table.get_row_by_index(1).unwrap();
        assert_eq!(row1.get_u32(9), 1);
        assert_eq!(row1.get_string(4), r"Character\Human\Male\HumanMaleSkin00_01.blp");
    }

    /// TSK-367 : CharSections.dbc BaseSection=2 (pilosité/tatouages faciaux) contient
    /// de vraies données pour les Trolls, ex. `Character\Troll\FacialLowerHair01_10.blp`
    /// / `FacialUpperHair06_10.blp`, indexées par (variation=facial_hair_id, color=hair_color).
    /// Fige ce fait pour éviter une régression sur CharSectionsIndex::resolve.
    #[test]
    fn char_sections_dbc_has_troll_facial_hair_section() {
        let possible_dirs = [
            quest3d_mpq::chemin_du_client_de_test(),
            &quest3d_mpq::wow("Client/Data"),
        ];
        let mut base_dir = None;
        for dir in possible_dirs {
            if Path::new(dir).existe() {
                base_dir = Some(dir);
                break;
            }
        }
        let Some(data_dir) = base_dir else {
            eprintln!("Dossier WotLK non trouvé, test ignoré");
            return;
        };
        let enus_dir = format!("{}/enUS", data_dir);
        let mpq_set = MpqSet::open(data_dir, &[enus_dir]).expect("Ouverture MpqSet WotLK");
        let bytes = mpq_set
            .read(r"DBFilesClient\CharSections.dbc")
            .expect("CharSections.dbc introuvable");
        let table = DbcTable::parse(&bytes).expect("parse CharSections.dbc");

        let found = (0..table.record_count).any(|i| {
            let row = table.get_row_by_index(i).unwrap();
            row.get_u32(1) == 8
                && row.get_u32(3) == 2
                && row.get_string(4) == r"Character\Troll\FacialLowerHair01_10.blp"
        });
        assert!(found, "ligne Troll section=2 var=6 color=10 attendue dans CharSections.dbc");
    }
}

#[cfg(test)]
mod tsk619_tables_de_conversion {
    use super::*;

    /// TSK-619 C01 : `gtCombatRatings.dbc` est lisible, sa forme est celle
    /// attendue, et ses valeurs correspondent aux constantes publiees de
    /// 3.3.5a -- reference **independante de ce lecteur**, verifiable a la
    /// main : au niveau 80 il faut 45,906 de cote pour 1 % de critique en
    /// melee, 45,25 pour l'esquive et la parade, 32,79 pour la hate.
    ///
    /// La table est un tableau plat de 32 cotes x 100 niveaux, une colonne de
    /// flottants : l'index vaut `cote * 100 + niveau - 1`.
    #[test]
    fn gtcombatratings_a_la_forme_et_les_valeurs_publiees() {
        let dir = quest3d_mpq::chemin_du_client_de_test();
        if !std::path::Path::new(dir).existe() {
            eprintln!("client WotLK absent de ce poste, sondage ignore");
            return;
        }
        let mpq = quest3d_mpq::MpqSet::open(dir, &[] as &[&str]).unwrap();
        let donnees = mpq
            .read(r"DBFilesClient\gtCombatRatings.dbc")
            .expect("gtCombatRatings.dbc absent de l'archive");
        let table = DbcTable::parse(&donnees).expect("parse gtCombatRatings.dbc");

        assert_eq!(table.record_count, 3200, "32 cotes x 100 niveaux attendus");
        assert_eq!(table.field_count, 1, "une seule colonne de flottants attendue");

        // (libelle, rang de la cote 0-base comme AzerothCore -- le FrameXML
        // compte a partir de 1 : `CR_CRIT_MELEE = 9` pour le rang 8 --, valeur
        // publiee au niveau 80). Les trois cotes de hate partagent le meme
        // ratio : la seule facon de montrer qu'on lit la bonne est de les
        // nommer justes, pas de constater qu'elles concordent.
        for (libelle, cote, attendu) in [
            ("critique melee", 8usize, 45.906f32),
            ("esquive", 2, 45.25),
            ("parade", 3, 45.25),
            ("hate melee", 17, 32.79),
            ("hate a distance", 18, 32.79),
        ] {
            let valeur = table
                .get_row_by_index(cote * 100 + 79)
                .unwrap_or_else(|| panic!("ligne absente pour {libelle}"))
                .get_f32(0);
            assert!(
                (valeur - attendu).abs() < 0.01,
                "{libelle} au niveau 80 : lu {valeur}, attendu {attendu} (constante publiee 3.3.5a)",
            );
        }
    }
}
