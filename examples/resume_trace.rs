//! TSK-1061 : resume d'une trace `trace-*.json` (feature `bevy/trace_chrome`) en un rapport de
//! quelques Ko, a envoyer a la place de la trace (des centaines de Mo).
//!
//! `cargo run --release --example resume_trace -- trace-1234.json [sortie.txt]`
//!
//! Pour chaque portee (systeme, schedule, etape de rendu) : temps total par seconde de trace,
//! temps propre (sans les portees enfants), nombre d'appels, moyenne et pire. Lu ligne a ligne :
//! la trace n'est jamais chargee entiere en memoire.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};

#[derive(Default)]
struct Cumul {
    total: f64,
    propre: f64,
    appels: u64,
    pire: f64,
}

struct Ouverte {
    nom: String,
    debut: f64,
    enfants: f64,
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(entree) = args.first() else {
        eprintln!("usage : cargo run --release --example resume_trace -- trace.json [sortie.txt]");
        std::process::exit(2);
    };
    let sortie = args.get(1).cloned().unwrap_or_else(|| "resume_trace.txt".into());
    let fichier = std::fs::File::open(entree).unwrap_or_else(|e| panic!("{entree} : {e}"));
    let mut cumuls: HashMap<String, Cumul> = HashMap::new();
    let mut piles: HashMap<u64, Vec<Ouverte>> = HashMap::new();
    let mut occupe_par_fil: HashMap<u64, f64> = HashMap::new();
    let (mut t_min, mut t_max) = (f64::MAX, f64::MIN);
    let mut lignes = 0u64;
    let mut illisibles = 0u64;

    // Portees gardees pour l'analyse des images lourdes : (debut, duree, nom interne).
    let mut portees: Vec<(f64, f64, u32)> = Vec::new();
    let mut noms: HashMap<String, u32> = HashMap::new();
    let mut fermer = |cumuls: &mut HashMap<String, Cumul>, piles: &mut HashMap<u64, Vec<Ouverte>>, occupe: &mut HashMap<u64, f64>, tid: u64, fin: f64| {
        let pile = piles.entry(tid).or_default();
        let Some(o) = pile.pop() else { return };
        let duree = (fin - o.debut).max(0.0);
        if !o.nom.starts_with("multithreaded executor") && !o.nom.starts_with("par_for_each") {
            let n = noms.len() as u32;
            let id = *noms.entry(o.nom.clone()).or_insert(n);
            portees.push((o.debut, duree, id));
        }
        let c = cumuls.entry(o.nom).or_default();
        c.total += duree;
        c.propre += (duree - o.enfants).max(0.0);
        c.appels += 1;
        c.pire = c.pire.max(duree);
        match pile.last_mut() {
            Some(parent) => parent.enfants += duree,
            None => *occupe.entry(tid).or_default() += duree,
        }
    };

    for ligne in BufReader::new(fichier).lines() {
        let Ok(ligne) = ligne else { break };
        let t = ligne.trim().trim_start_matches(['[', ',']).trim_end_matches([',', ']']).trim();
        if t.is_empty() {
            continue;
        }
        lignes += 1;
        let Ok(v) = serde_json::from_str::<serde_json::Value>(t) else {
            illisibles += 1;
            continue;
        };
        let ph = v.get("ph").and_then(|p| p.as_str()).unwrap_or("");
        let ts = v.get("ts").and_then(|x| x.as_f64()).unwrap_or(0.0);
        let tid = v.get("tid").and_then(|x| x.as_u64()).unwrap_or(0);
        let nom = v.get("name").and_then(|x| x.as_str()).unwrap_or("?").to_string();
        if ts > 0.0 {
            t_min = t_min.min(ts);
            t_max = t_max.max(ts);
        }
        match ph {
            "B" => piles.entry(tid).or_default().push(Ouverte { nom, debut: ts, enfants: 0.0 }),
            "E" => fermer(&mut cumuls, &mut piles, &mut occupe_par_fil, tid, ts),
            "X" => {
                let dur = v.get("dur").and_then(|x| x.as_f64()).unwrap_or(0.0);
                piles.entry(tid).or_default().push(Ouverte { nom, debut: ts, enfants: 0.0 });
                fermer(&mut cumuls, &mut piles, &mut occupe_par_fil, tid, ts + dur);
                t_max = t_max.max(ts + dur);
            }
            _ => {}
        }
    }

    // Les horodatages sont en microsecondes.
    let duree_s = ((t_max - t_min) / 1e6).max(1e-6);
    let ms = |us: f64| us / 1000.0;
    let mut rapport = String::new();
    rapport.push_str(&format!("trace {entree} : {duree_s:.1} s, {lignes} evenements ({illisibles} illisibles)\n\n"));
    rapport.push_str("Fils les plus occupes (ms par seconde de trace) :\n");
    let mut fils: Vec<_> = occupe_par_fil.iter().collect();
    fils.sort_by(|a, b| b.1.total_cmp(a.1));
    for (tid, us) in fils.iter().take(8) {
        rapport.push_str(&format!("  fil {tid:>4} : {:8.1}\n", ms(**us) / duree_s));
    }
    let mut lignes_tri: Vec<_> = cumuls.iter().collect();
    let entete = format!("  {:>9} {:>9} {:>8} {:>8} {:>8}  {}\n", "propre/s", "total/s", "appels/s", "moy ms", "pire ms", "portee");
    rapport.push_str("\nPar temps propre (sans les portees enfants), ms par seconde :\n");
    rapport.push_str(&entete);
    lignes_tri.sort_by(|a, b| b.1.propre.total_cmp(&a.1.propre));
    for (nom, c) in lignes_tri.iter().take(80) {
        rapport.push_str(&format!(
            "  {:9.2} {:9.2} {:8.1} {:8.3} {:8.2}  {}\n",
            ms(c.propre) / duree_s,
            ms(c.total) / duree_s,
            c.appels as f64 / duree_s,
            ms(c.total) / c.appels.max(1) as f64,
            ms(c.pire),
            nom
        ));
    }
    rapport.push_str("\nPar temps total (portees enfants comprises), ms par seconde :\n");
    rapport.push_str(&entete);
    lignes_tri.sort_by(|a, b| b.1.total.total_cmp(&a.1.total));
    for (nom, c) in lignes_tri.iter().take(40) {
        rapport.push_str(&format!(
            "  {:9.2} {:9.2} {:8.1} {:8.3} {:8.2}  {}\n",
            ms(c.propre) / duree_s,
            ms(c.total) / duree_s,
            c.appels as f64 / duree_s,
            ms(c.total) / c.appels.max(1) as f64,
            ms(c.pire),
            nom
        ));
    }
    // Images lourdes : portees `schedule: name=Main` de plus de SEUIL ms ; pour chacune, la duree
    // des portees qui commencent dans sa fenetre (tous fils), comparee aux images normales.
    const SEUIL_MS: f64 = 60.0;
    let id_main = noms.get("schedule: name=Main").copied();
    let mut par_id: Vec<&str> = vec![""; noms.len()];
    for (nom, id) in &noms {
        par_id[*id as usize] = nom.as_str();
    }
    if let Some(id_main) = id_main {
        portees.sort_by(|a, b| a.0.total_cmp(&b.0));
        let images: Vec<(f64, f64)> = portees.iter().filter(|p| p.2 == id_main).map(|p| (p.0, p.1)).collect();
        let lourdes: Vec<&(f64, f64)> = images.iter().filter(|i| i.1 / 1000.0 > SEUIL_MS).collect();
        let normales: Vec<&(f64, f64)> = images.iter().filter(|i| i.1 / 1000.0 <= SEUIL_MS).collect();
        let cumuler = |fenetres: &[&(f64, f64)]| -> HashMap<u32, f64> {
            let mut c: HashMap<u32, f64> = HashMap::new();
            for (debut, duree) in fenetres {
                let i0 = portees.partition_point(|p| p.0 < *debut);
                for p in &portees[i0..] {
                    if p.0 > debut + duree {
                        break;
                    }
                    *c.entry(p.2).or_default() += p.1;
                }
            }
            c
        };
        let (cl, cn) = (cumuler(&lourdes), cumuler(&normales));
        let (nl, nn) = (lourdes.len().max(1) as f64, normales.len().max(1) as f64);
        rapport.push_str(&format!(
            "\nImages lourdes (Main > {SEUIL_MS} ms) : {} sur {} ; ms par image, lourdes / normales :\n",
            lourdes.len(),
            images.len()
        ));
        let mut tri: Vec<(&u32, &f64)> = cl.iter().collect();
        tri.sort_by(|a, b| b.1.total_cmp(a.1));
        for (id, total) in tri.iter().take(60) {
            let normal = cn.get(id).copied().unwrap_or(0.0) / nn / 1000.0;
            rapport.push_str(&format!("  {:9.2} {:9.2}  {}\n", *total / nl / 1000.0, normal, par_id[**id as usize]));
        }
    }
    print!("{rapport}");
    if let Ok(mut f) = std::fs::File::create(&sortie) {
        let _ = f.write_all(rapport.as_bytes());
        eprintln!("\nrapport ecrit dans {sortie}");
    }
}
