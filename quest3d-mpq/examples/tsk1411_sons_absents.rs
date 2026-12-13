//! TSK-1411 C01 : entrees de `SoundEntries.dbc` dont aucun fichier n'existe dans les MPQ montes,
//! par archive qui sert la table. `tsk1411_sons_absents <Data>`.
use quest3d_formats::dbc::DbcTable;
use std::path::Path;

fn entrees(dbc: &[u8]) -> Vec<(u32, String, Vec<String>)> {
    let t = DbcTable::parse(dbc).expect("SoundEntries");
    (0..t.record_count)
        .filter_map(|i| t.get_row_by_index(i))
        .map(|r| {
            let base = r.get_string(23);
            let f = (3..13)
                .map(|c| r.get_string(c))
                .filter(|s| !s.is_empty())
                .map(|s| if base.is_empty() { s.to_string() } else { format!("{base}\\{s}") })
                .collect();
            (r.get_u32(0), r.get_string(2).to_string(), f)
        })
        .collect()
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let d = Path::new(&a[1]);
    // Les dossiers de langue sont parcourus par `MpqSet::open` lui-meme.
    let mpq = quest3d_mpq::MpqSet::open(d, &[] as &[&Path]).expect("MpqSet");
    let mut sources = Vec::new();
    for p in mpq.chemins_des_archives() {
        let arc = quest3d_mpq::MpqArchive::open(p).expect("archive");
        if let Ok(Some(o)) = arc.read_file(r"DBFilesClient\SoundEntries.dbc") {
            sources.push((p.file_name().unwrap().to_string_lossy().to_string(), o));
        }
    }
    println!("# archives qui portent SoundEntries.dbc (priorite decroissante)");
    for (nom, o) in &sources {
        let e = entrees(o);
        let avec = e.iter().filter(|x| !x.2.is_empty()).count();
        let absentes: Vec<_> = e.iter().filter(|x| !x.2.is_empty() && !x.2.iter().any(|f| mpq.has_file(f))).collect();
        println!("{nom}: {} lignes, {avec} avec fichiers, {} sans aucun fichier present", e.len(), absentes.len());
    }
    let (servi, o) = &sources[0];
    // Second argument facultatif : un motif, pour voir l'etat de ses entrees.
    if let Some(motif) = a.get(2).and_then(|m| m.strip_prefix("fichier:")).map(|m| m.to_ascii_lowercase()) {
        for f in mpq.liste_des_fichiers().into_iter().filter(|f| f.to_ascii_lowercase().contains(&motif)) {
            println!("{f}");
        }
        return;
    }
    if let Some(motif) = a.get(2).map(|m| m.to_ascii_lowercase()) {
        for (id, nom, f) in entrees(o) {
            if nom.to_ascii_lowercase().contains(&motif) || f.iter().any(|x| x.to_ascii_lowercase().contains(&motif)) {
                println!("{id}\t{nom}\t{}", f.iter().map(|x| format!("{x}={}", mpq.has_file(x))).collect::<Vec<_>>().join(" "));
            }
        }
        return;
    }
    let stock = sources.iter().find(|(n, _)| !n.eq_ignore_ascii_case("patch-4.mpq") && n != servi).or(sources.get(1));
    let stock_e: std::collections::HashMap<u32, (String, Vec<String>)> =
        stock.map(|(_, o)| entrees(o).into_iter().map(|(i, n, f)| (i, (n, f))).collect()).unwrap_or_default();
    println!("# table servie : {servi} ; table d'origine retenue : {}", stock.map_or("aucune", |s| s.0.as_str()));
    println!("# id\tnom\tpremier fichier\trepli d'origine (meme id, fichier present)");
    let par_nom: std::collections::HashMap<String, Vec<String>> =
        stock_e.values().map(|(n, f)| (n.to_ascii_lowercase(), f.clone())).collect();
    let mut repli_nom = 0;
    let mut repli = 0;
    let mut n = 0;
    let (mut double, mut autre_ext) = (0, 0);
    for (id, nom, f) in entrees(o) {
        if f.is_empty() || f.iter().any(|x| mpq.has_file(x)) {
            continue;
        }
        n += 1;
        let r = stock_e.get(&id).filter(|(_, sf)| sf.iter().any(|x| mpq.has_file(x)));
        if r.is_some() {
            repli += 1;
        }
        let rn = par_nom.get(&nom.to_ascii_lowercase()).filter(|sf| sf.iter().any(|x| mpq.has_file(x)));
        if rn.is_some() {
            repli_nom += 1;
        }
        if f.iter().any(|x| x.contains("\\\\") && mpq.has_file(&x.replace("\\\\", "\\"))) {
            double += 1;
        }
        let ext = |x: &str| {
            let b = x.to_ascii_lowercase();
            if b.ends_with(".ogg") { Some(format!("{}.wav", &x[..x.len() - 4])) } else if b.ends_with(".wav") { Some(format!("{}.ogg", &x[..x.len() - 4])) } else { None }
        };
        if f.iter().any(|x| ext(x).is_some_and(|y| mpq.has_file(&y))) {
            autre_ext += 1;
        }
        println!(
            "{id}\t{nom}\t{}\t{}\t{}",
            f[0],
            r.map_or("-".to_string(), |(sn, sf)| format!("{sn} {}", sf[0])),
            rn.map_or("-".to_string(), |sf| format!("nom: {}", sf[0]))
        );
    }
    println!("# meme nom present dans la table d'origine : {repli_nom}");
    println!("# double separateur resolu : {double} ; autre extension (.ogg<->.wav) presente : {autre_ext}");
    println!("# total : {n} entrees sans fichier ; {repli} retrouvent un son a l'identique dans la table d'origine");
}
