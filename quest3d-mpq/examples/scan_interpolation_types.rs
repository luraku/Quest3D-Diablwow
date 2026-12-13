//! TSK-373 : scanne l'ensemble des `.m2` d'un client WotLK 3.3.5a monté et tally la
//! distribution de `M2Track::interpolation_type` (translation/rotation/scale des bones)
//! pour trancher si l'hermite/bézier (types 2/3) sont réellement utilisés sur ce contenu,
//! plutôt que de se fier uniquement à la doc communautaire ou à la référence WoWee.
//!
//! Usage : cargo run -p quest3d-mpq --example scan_interpolation_types -- <data_dir>

use std::collections::HashMap;
use std::env;

use quest3d_mpq::{MpqArchive, MpqSet};

fn main() {
    let data_dir = env::args().nth(1).expect("usage: scan_interpolation_types <data_dir>");

    let mut m2_paths: std::collections::HashSet<String> = std::collections::HashSet::new();
    for entry in std::fs::read_dir(&data_dir).expect("lecture data_dir") {
        let entry = entry.unwrap();
        let path = entry.path();
        if path.extension().map(|e| e.eq_ignore_ascii_case("mpq")).unwrap_or(false) {
            let Ok(archive) = MpqArchive::open(&path) else { continue };
            let Ok(Some(listfile)) = archive.read_file("(listfile)") else { continue };
            for line in listfile.split(|&b| b == b'\n') {
                let s = String::from_utf8_lossy(line).trim().trim_matches('\r').to_string();
                if s.to_ascii_lowercase().ends_with(".m2") {
                    m2_paths.insert(s);
                }
            }
        }
    }
    eprintln!("{} chemins .m2 uniques trouvés dans le (listfile)", m2_paths.len());

    let mpq = MpqSet::open(&data_dir, &Vec::<String>::new()).expect("ouverture MpqSet");

    let mut type_counts: HashMap<u16, u64> = HashMap::new();
    let mut models_with_hermite_or_bezier: Vec<String> = Vec::new();
    let mut parsed = 0u64;
    let mut failed = 0u64;

    for path in &m2_paths {
        let Some(bytes) = mpq.read(path) else { failed += 1; continue };
        let Ok(m2) = quest3d_formats::m2::M2Model::parse(&bytes) else { failed += 1; continue };
        parsed += 1;

        let mut has_hermite_or_bezier = false;
        for bone in &m2.bones {
            for track in [&bone.translation, &bone.rotation, &bone.scale] {
                *type_counts.entry(track.interpolation_type).or_insert(0) += 1;
                if track.interpolation_type == 2 || track.interpolation_type == 3 {
                    has_hermite_or_bezier = true;
                }
            }
        }
        if has_hermite_or_bezier {
            models_with_hermite_or_bezier.push(path.clone());
        }
    }

    println!("--- Résultat scan interpolation_type (TSK-373) ---");
    println!("Modèles .m2 parsés avec succès : {parsed} (échecs: {failed})");
    let mut counts: Vec<_> = type_counts.into_iter().collect();
    counts.sort_by_key(|(t, _)| *t);
    for (t, count) in counts {
        let label = match t {
            0 => "none/constant",
            1 => "linear",
            2 => "hermite",
            3 => "bezier",
            _ => "inconnu",
        };
        println!("  type={t} ({label}): {count} pistes (translation+rotation+scale cumulées)");
    }
    println!(
        "Modèles avec au moins une piste hermite/bezier : {} / {}",
        models_with_hermite_or_bezier.len(),
        parsed
    );
    for m in models_with_hermite_or_bezier.iter().take(30) {
        println!("  - {m}");
    }
    if models_with_hermite_or_bezier.len() > 30 {
        println!("  ... ({} de plus)", models_with_hermite_or_bezier.len() - 30);
    }
}
