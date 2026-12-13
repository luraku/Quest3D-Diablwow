//! TSK-1449 : machoire de la morte-vivante (groupe 1) sur le client 3.3.5a réel (`QUEST3D_MPQ_CLIENT`).

use quest3d_char::{geoset_100_du_modele, CharGeosetIndex};
use quest3d_formats::dbc::DbcTable;
use quest3d_formats::m2::{M2Model, M2Skin};
use quest3d_mpq::MpqSet;

const RACES: [(u8, &str); 10] = [(1, "Human"), (2, "Orc"), (3, "Dwarf"), (4, "NightElf"), (5, "Scourge"), (6, "Tauren"), (7, "Gnome"), (8, "Troll"), (10, "BloodElf"), (11, "Draenei")];

/// Pour chaque pilosité de `CharacterFacialHairStyles.dbc`, le 1xx dessiné : la morte-vivante a toujours sa machoire
/// (102, la première), alors que la table ne lui donne que 100 (absent du modèle) ; les 19 autres modèles gardent le
/// 1xx de la table, à l'identique.
#[test]
fn tsk1449_la_morte_vivante_a_sa_machoire_les_autres_ne_changent_pas() {
    let d = quest3d_mpq::chemin_du_client_de_test();
    let Ok(set) = MpqSet::open(d, &[format!("{d}/enUS")]) else {
        eprintln!("[ignore] client WotLK absent");
        return;
    };
    let index = CharGeosetIndex::load(&set);
    let table = DbcTable::parse(&set.read(r"DBFilesClient\CharacterFacialHairStyles.dbc").expect("dbc")).expect("dbc");
    let (mut verifies, mut machoires) = (0, 0);
    for (race, nom) in RACES {
        for (sexe, sx) in ["Male", "Female"].iter().enumerate() {
            let sexe = sexe as u8;
            let m2 = M2Model::parse(&set.read(&format!(r"Character\{nom}\{sx}\{nom}{sx}.m2")).expect("m2")).expect("m2");
            let skin = M2Skin::parse(&set.read(&format!(r"Character\{nom}\{sx}\{nom}{sx}00.skin")).expect("skin")).expect("skin");
            let styles: Vec<u8> = (0..table.record_count)
                .filter_map(|i| table.get_row_by_index(i))
                .filter(|r| r.get_u32(0) == race as u32 && r.get_u32(1) == sexe as u32)
                .map(|r| r.get_u32(2) as u8)
                .collect();
            assert!(!styles.is_empty(), "{nom}{sx} : aucune pilosite");
            for style in styles {
                let (f100, _, _) = index.selected_facial(race, sexe, style);
                let dessine = geoset_100_du_modele(f100, &m2, &skin);
                verifies += 1;
                if (race, sexe) == (5, 1) {
                    assert_eq!((f100, dessine), (100, 102), "morte-vivante, pilosite {style}");
                    machoires += 1;
                } else {
                    assert_eq!(dessine, f100, "{nom}{sx}, pilosite {style} : inchange");
                }
            }
        }
    }
    println!("{verifies} pilosites verifiees, dont {machoires} machoires de morte-vivante");
    assert_eq!(machoires, 8);
}
