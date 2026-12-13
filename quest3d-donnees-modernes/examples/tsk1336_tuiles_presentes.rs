//! TSK-1336 : les tuiles ADT d'une carte sont-elles lisibles dans un client CASC ? Distingue « absente de la racine »,
//! « connue mais illisible » (données non téléchargées ou chiffrées) et « lue ». Sans fenêtre.
//!   cargo run -p quest3d-donnees-modernes --example tsk1336_tuiles_presentes -- <dossier client> [carte] [x0-x1] [y0-y1]
use quest3d_donnees_modernes::SourceCasc;

fn intervalle(a: Option<String>, defaut: (usize, usize)) -> (usize, usize) {
    a.and_then(|s| {
        let (x, y) = s.split_once('-')?;
        Some((x.parse().ok()?, y.parse().ok()?))
    })
    .unwrap_or(defaut)
}

fn main() {
    let mut args = std::env::args().skip(1);
    let dossier = args.next().expect("dossier du client CASC");
    let carte = args.next().unwrap_or_else(|| "Azeroth".into());
    let (x0, x1) = intervalle(args.next(), (30, 52));
    let (y0, y1) = intervalle(args.next(), (28, 50));
    let source = SourceCasc::ouvrir(std::path::Path::new(&dossier)).expect("CASC");
    // Le WDT de la carte porte le MAID (FileDataID de chaque tuile) : s'il est illisible, aucune tuile n'est trouvable.
    let wdt = format!("world\\maps\\{c}\\{c}.wdt", c = carte.to_ascii_lowercase());
    // Retail : la racine CASC ne nomme pas les WDT ; Azeroth = FileDataID 775971 (listfile communautaire).
    let lu = source.casc().read_by_path(&wdt).or_else(|e| if carte.eq_ignore_ascii_case("Azeroth") { source.casc().read_by_file_data_id(775971) } else { Err(e) });
    let maid = match lu {
        Ok(o) => {
            println!("WDT {wdt} : {} octets", o.len());
            quest3d_donnees_modernes::lire_maid(&o).expect("MAID")
        }
        Err(e) => panic!("WDT {wdt} illisible : {e:?}"),
    };
    let (mut lues, mut illisibles, mut inconnues) = (0, 0, 0);
    let mut causes: std::collections::BTreeMap<String, u32> = Default::default();
    let mut exemples = Vec::new();
    for y in y0..=y1 {
        let mut ligne = format!("{y:02} ");
        for x in x0..=x1 {
            // Champ 0 du MAID : l'ADT racine de la tuile (0 : pas de tuile).
            let c = match maid.get(y * 64 + x).map(|e| e[0]).filter(|&f| f != 0) {
                None => {
                    inconnues += 1;
                    '.'
                }
                Some(f) if source.casc().read_by_file_data_id(f).is_ok() => {
                    lues += 1;
                    '#'
                }
                Some(f) => {
                    illisibles += 1;
                    // Cause exacte, et la lecture partielle (blocs chiffres par une cle inconnue remplis de zeros).
                    let erreur = format!("{:?}", source.casc().read_by_file_data_id(f).unwrap_err());
                    let partiel = match source.casc().read_partiel_by_file_data_id(f) {
                        Ok((_, cles)) if cles.is_empty() => "partiel lu sans cle manquante".to_string(),
                        Ok((_, cles)) => format!("partiel lu, cles manquantes {:016X?}", &cles[..cles.len().min(2)]),
                        Err(e) => format!("partiel en echec {e:?}"),
                    };
                    *causes.entry(format!("{erreur} | {partiel}")).or_insert(0) += 1;
                    if exemples.len() < 3 {
                        exemples.push((x, y, f));
                    }
                    'x'
                }
            };
            ligne.push(c);
        }
        println!("{ligne}");
    }
    println!("carte {carte}, x {x0}-{x1}, y {y0}-{y1} : {lues} lues (#), {illisibles} connues mais illisibles (x), {inconnues} hors carte (.)");
    for (cause, n) in &causes {
        println!("  {n:4} x {cause}");
    }
    println!("  exemples (x, y, FileDataID) : {exemples:?}");
    for (_, _, f) in &exemples {
        for (ekey, loc, octets) in source.casc().emplacements_bruts(*f) {
            let zeros = octets.iter().all(|b| *b == 0);
            println!("  fdid {f} ekey {ekey} -> {loc:?} ; octets {:02x?}{}", &octets[..octets.len().min(40)], if zeros { " (tout a zero)" } else { "" });
        }
    }
}
