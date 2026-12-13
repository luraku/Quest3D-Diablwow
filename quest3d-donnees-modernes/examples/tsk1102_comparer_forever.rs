//! TSK-1102 : les memes modeles et textures dans le client 3.3.5a (MPQ) et dans Forever (CASC) :
//! version, sommets, triangles du premier profil de peau, textures et leurs dimensions.
//! `tsk1102_comparer_forever <Data 3.3.5a> <.../_forever_> <chemin.m2>...`
//! (`QUEST3D_TACT_KEYS` pour les fichiers chiffres).
use std::path::Path;

use quest3d_casc::{CascOpenOptions, CascStorage};
use quest3d_formats::m2::{M2Model, M2Skin};
use quest3d_mpq::MpqSet;

fn dimensions(o: &[u8]) -> String {
    if o.len() >= 20 && o.starts_with(b"BLP2") {
        format!("{}x{}", u32::from_le_bytes(o[12..16].try_into().unwrap()), u32::from_le_bytes(o[16..20].try_into().unwrap()))
    } else {
        "?".into()
    }
}

fn triangles(skin: Option<&[u8]>) -> String {
    skin.and_then(|s| M2Skin::parse(s).ok()).map(|s| (s.triangles.len() / 3).to_string()).unwrap_or_else(|| "?".into())
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let d = Path::new(&a[1]);
    let enus = d.join("enUS");
    let extra: Vec<&Path> = if enus.is_dir() { vec![enus.as_path()] } else { vec![] };
    let mpq = MpqSet::open(d, &extra).expect("MpqSet");
    let casc = CascStorage::open_with(Path::new(&a[2]), &CascOpenOptions::from_env()).expect("CASC");
    for chemin in &a[3..] {
        println!("== {chemin}");
        // Texture seule : dimensions des deux cotes.
        if chemin.to_ascii_lowercase().ends_with(".blp") {
            let a = mpq.read(chemin).map(|o| dimensions(&o)).unwrap_or_else(|| "absente".into());
            let f = casc.resolve_path(chemin).and_then(|f| casc.read_by_file_data_id(f).ok()).map(|o| dimensions(&o)).unwrap_or_else(|| "absente".into());
            println!("  3.3.5a {a} | Forever {f}");
            continue;
        }
        // 3.3.5a
        match mpq.read(chemin).and_then(|o| M2Model::parse(&o).ok()) {
            Some(m) => {
                let skin = mpq.read(&chemin.replace(".m2", "00.skin").replace(".M2", "00.skin"));
                let tex: Vec<String> = m
                    .textures
                    .iter()
                    .filter(|t| !t.filename.is_empty())
                    .map(|t| format!("{} {}", t.filename, mpq.read(&t.filename).map(|o| dimensions(&o)).unwrap_or_else(|| "absente".into())))
                    .collect();
                println!("  3.3.5a  : v{} sommets {} triangles {} textures {:?}", m.version, m.vertices.len(), triangles(skin.as_deref()), tex);
            }
            None => println!("  3.3.5a  : absent"),
        }
        // Forever
        let Some(fdid) = casc.resolve_path(chemin) else {
            println!("  Forever : chemin inconnu de la racine");
            continue;
        };
        match casc.read_by_file_data_id(fdid).ok().and_then(|o| M2Model::parse(&o).ok()) {
            Some(m) => {
                let skin = m.skin_file_ids.first().and_then(|f| casc.read_by_file_data_id(*f).ok());
                let tex: Vec<String> = m
                    .texture_file_ids
                    .iter()
                    .filter(|f| **f != 0)
                    .map(|f| format!("{f} {}", casc.read_by_file_data_id(*f).map(|o| dimensions(&o)).unwrap_or_else(|e| format!("({e})"))))
                    .collect();
                let noms: Vec<&str> = m.textures.iter().map(|t| t.filename.as_str()).filter(|n| !n.is_empty()).collect();
                println!("  Forever : FileDataID {fdid} v{} sommets {} triangles {} textures {:?} {:?}", m.version, m.vertices.len(), triangles(skin.as_deref()), tex, noms);
            }
            None => println!("  Forever : FileDataID {fdid} illisible"),
        }
    }
}
