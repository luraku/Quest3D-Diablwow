//! TSK-1153 lot B : l'apparence 3.3.5a (peau, visage, coiffure, couleur des cheveux, pilosite) face
//! aux choix HD de Forever, pour une race et un sexe : geosets des coiffures et pilosites des deux
//! cotes, couleur moyenne des peaux et des cheveux des deux cotes.
//! `tsk1153_correspondance <Data 3.3.5a> <.../_forever_> <race> <sexe>`
use std::path::Path;

use quest3d_casc::{CascOpenOptions, CascStorage};
use quest3d_formats::dbc::DbcTable;
use quest3d_donnees_modernes::personnage_hd::Donnees;
use quest3d_mpq::MpqSet;

/// Couleur moyenne des pixels assez opaques.
fn moyenne(rgba: &[u8]) -> [u8; 3] {
    let (mut s, mut n) = ([0u64; 3], 0u64);
    for p in rgba.as_chunks::<4>().0.iter().filter(|p| p[3] > 128) {
        for k in 0..3 {
            s[k] += p[k] as u64;
        }
        n += 1;
    }
    s.map(|v| (v / n.max(1)) as u8)
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let d = Path::new(&a[1]);
    let enus = d.join("enUS");
    let extra: Vec<&Path> = if enus.is_dir() { vec![enus.as_path()] } else { vec![] };
    let mpq = MpqSet::open(d, &extra).expect("MpqSet");
    let casc = CascStorage::open_with(Path::new(&a[2]), &CascOpenOptions::from_env()).expect("CASC");
    let (race, sexe): (u32, u32) = (a[3].parse().unwrap(), a[4].parse().unwrap());
    let hd = Donnees::charger(|nom| {
        let f = casc.resolve_path(&format!("dbfilesclient/{}.db2", nom.to_ascii_lowercase()))?;
        casc.read_partiel_by_file_data_id(f).ok().map(|(o, _)| o)
    })
    .expect("tables HD");
    let m = hd.modele(race, sexe).expect("modele HD");

    // 3.3.5a
    let table = |n: &str| DbcTable::parse(&mpq.read(&format!(r"DBFilesClient\{n}.dbc")).expect(n)).expect(n);
    let coiffures = table("CharHairGeosets");
    println!("== 3.3.5a coiffures (variation -> geoset, crane)");
    for i in 0..coiffures.record_count {
        let r = coiffures.get_row_by_index(i).unwrap();
        if (r.get_u32(1), r.get_u32(2)) == (race, sexe) {
            println!("  {} -> {} {}", r.get_u32(3), r.get_u32(4), r.get_u32(5));
        }
    }
    let pilosites = table("CharacterFacialHairStyles");
    println!("== 3.3.5a pilosites (variation -> champs 3 a 7, nombre de champs {})", pilosites.field_count);
    for i in 0..pilosites.record_count {
        let r = pilosites.get_row_by_index(i).unwrap();
        if (r.get_u32(0), r.get_u32(1)) == (race, sexe) {
            println!("  {} -> {:?}", r.get_u32(2), (3..pilosites.field_count).map(|f| r.get_u32(f)).collect::<Vec<_>>());
        }
    }
    let sections = table("CharSections");
    let couleur_335 = |section: u32, variation: u32, couleur: u32| -> Option<[u8; 3]> {
        (0..sections.record_count).map(|i| sections.get_row_by_index(i).unwrap()).find_map(|r| {
            ((r.get_u32(1), r.get_u32(2), r.get_u32(3), r.get_u32(8), r.get_u32(9)) == (race, sexe, section, variation, couleur))
                .then(|| r.get_string(4).to_string())
                .and_then(|t| mpq.read(&t))
                .and_then(|o| quest3d_formats::blp::decode_blp(&o).ok())
                .map(|(px, _, _)| moyenne(&px))
        })
    };

    // HD : par option, chaque choix, ses geosets et la couleur moyenne de ses materiaux.
    for (option, _, choix) in hd.options(m.chr_model) {
        let nom = hd.nom_d_option(option).to_string();
        println!("== HD option {option} « {nom} »");
        for (rang, c) in choix.iter().enumerate() {
            let toiles = hd.toiles(m.disposition, &[*c]);
            let couleurs: Vec<String> = toiles
                .iter()
                .flat_map(|t| t.calques.iter().map(move |k| (t.type_texture, k.fichier)))
                .filter_map(|(ty, f)| casc.read_by_file_data_id(f).ok().and_then(|o| quest3d_formats::blp::decode_blp(&o).ok()).map(|(px, _, _)| format!("type{ty}:{:?}", moyenne(&px))))
                .collect();
            let reference = match nom.as_str() {
                "Peau" => couleur_335(0, 0, rang as u32).map(|c| format!(" | 3.3.5a peau {rang} {c:?}")),
                "Couleur des cheveux" => couleur_335(3, 0, rang as u32).or_else(|| couleur_335(3, 1, rang as u32)).map(|c| format!(" | 3.3.5a cheveux {rang} {c:?}")),
                _ => None,
            }
            .unwrap_or_default();
            println!("  rang {rang} choix {c} « {} » geosets {:?} {}{reference}", hd.nom_de_choix(*c), hd.geosets(&[*c]), couleurs.join(" "));
        }
    }
}
