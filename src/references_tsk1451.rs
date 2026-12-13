//! TSK-1451 : references differentielles du client (feuillage, vent, nuages, reputations, tirs de munition).
//! Production sur `optim` :
//!   QUEST3D_REFERENCES_TSK1451=ecrire QUEST3D_MPQ_CLIENT=<Data> cargo test --release --bin quest3d references_tsk1451
//! Verification sur `diablwow` : la meme commande sans `QUEST3D_REFERENCES_TSK1451`. Sans le dossier des references
//! (instantane publie) ou sans le client pour les tests qui le lisent, les tests s'ignorent.

use bevy::prelude::*;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn dossier() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/references/tsk1451")
}

fn ecrire() -> bool {
    std::env::var("QUEST3D_REFERENCES_TSK1451").is_ok_and(|v| v == "ecrire")
}

/// Ecrit (mode `ecrire`) ou lit la reference `nom` ; `None` si elle est absente (test ignore).
fn reference(nom: &str, texte: &str) -> Option<String> {
    let chemin = dossier().join(format!("{nom}.txt"));
    if ecrire() {
        std::fs::create_dir_all(dossier()).unwrap();
        std::fs::write(&chemin, texte).unwrap();
        println!("reference ecrite : {} ({} lignes)", chemin.display(), texte.lines().count());
        return None;
    }
    let lu = std::fs::read_to_string(&chemin).ok();
    if lu.is_none() {
        eprintln!("reference absente ({}) : test ignore", chemin.display());
    }
    lu
}

/// Egalite exacte avec la reference.
fn verifier(nom: &str, texte: &str) {
    let Some(attendu) = reference(nom, texte) else { return };
    if attendu != texte {
        let (a, b): (Vec<_>, Vec<_>) = (attendu.lines().collect(), texte.lines().collect());
        let i = (0..a.len().max(b.len())).find(|&i| a.get(i) != b.get(i)).unwrap_or(0);
        panic!("{nom} : difference a la ligne {} :\n  attendu : {:?}\n  obtenu  : {:?}", i + 1, a.get(i), b.get(i));
    }
    println!("{nom} : {} lignes identiques a la reference", texte.lines().count());
}

fn client() -> Option<quest3d_mpq::MpqSet> {
    let data = quest3d_plateforme::env::var_os("QUEST3D_MPQ_CLIENT")?;
    let client = quest3d_assets::detecter_le_client(Path::new(&data)).ok()?;
    quest3d_mpq::MpqSet::open_without_backups(&client.data, &[client.data.join(&client.langue)]).ok()
}

struct Lcg(u32);
impl Lcg {
    fn suivant(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        self.0
    }
    fn f(&mut self, min: f32, max: f32) -> f32 {
        min + (self.suivant() >> 8) as f32 / (1u32 << 24) as f32 * (max - min)
    }
}

/// Classement du feuillage de tous les modeles (`.m2`, `.mdx`) des listes de fichiers du client : la reference
/// garde les chemins classes feuillage (en minuscules, tries).
#[test]
fn feuillage_de_tous_les_modeles_du_client() {
    let Some(set) = client() else {
        eprintln!("QUEST3D_MPQ_CLIENT absent : test ignore");
        return;
    };
    let mut chemins: Vec<String> = set
        .liste_des_fichiers()
        .into_iter()
        .map(|c| c.to_ascii_lowercase().replace('/', "\\"))
        .filter(|c| c.ends_with(".m2") || c.ends_with(".mdx"))
        .collect();
    chemins.sort();
    chemins.dedup();
    // TSK-1451 : `QUEST3D_TSK1451_MODELES=<fichier>` ecrit la liste des modeles (mise au point du classement).
    if let Ok(f) = std::env::var("QUEST3D_TSK1451_MODELES") {
        std::fs::write(f, chemins.join("\n")).unwrap();
    }
    let feuillage: Vec<&String> = chemins.iter().filter(|c| crate::foliage::is_foliage_like(c)).collect();
    let mut t = format!("# {} modeles, {} feuillage\n", chemins.len(), feuillage.len());
    for c in &feuillage {
        let _ = writeln!(t, "{c}");
    }
    println!("{} modeles, {} classes feuillage", chemins.len(), feuillage.len());
    assert!(chemins.len() > 10_000);
    verifier("feuillage_classement", &t);
}

/// Vent du feuillage echantillonne : deplacement (x, y) d'un sommet pour des arbres, des hauteurs et des temps fixes.
/// TSK-1451 : reglage esthetique, reecrit avec des constantes propres a Quest3D ; l'egalite n'est pas cherchee. On
/// verifie, sur les memes 2 400 echantillons, les proprietes qui comptent a l'ecran, avec ces tolerances :
/// - aucun deplacement au pied (z <= 0), comme la reference ;
/// - amplitude quadratique moyenne a +-35 % de la reference, amplitude maximale a +-35 % ;
/// - deplacement borne (0,8 m) et continu dans le temps (ecart < 0,05 m entre t et t + 1/60 s).
#[test]
fn vent_echantillonne() {
    let mut rng = Lcg(112);
    let mut t = String::from("# p.x p.y p.z ref.x ref.y t -> dx dy\n");
    let mut echantillons = Vec::new();
    for _ in 0..400 {
        let p = Vec3::new(rng.f(-6.0, 6.0), rng.f(-6.0, 6.0), rng.f(-2.0, 30.0));
        let r = Vec2::new(rng.f(-9000.0, 9000.0), rng.f(-9000.0, 9000.0));
        for tps in [0.0f32, 0.37, 1.0, 2.5, 10.0, 61.3] {
            let d = crate::foliage::vent_local(p, r, tps);
            let _ = writeln!(t, "{} {} {} {} {} {} {} {}", p.x, p.y, p.z, r.x, r.y, tps, d.x, d.y);
            echantillons.push((p, r, tps, d));
        }
    }
    let Some(reference) = reference("vent_echantillons", &t) else { return };
    let ancien: Vec<Vec2> = reference
        .lines()
        .skip(1)
        .map(|l| {
            let v: Vec<f32> = l.split(' ').map(|x| x.parse().unwrap()).collect();
            Vec2::new(v[6], v[7])
        })
        .collect();
    assert_eq!(ancien.len(), echantillons.len());
    let rms = |v: &mut dyn Iterator<Item = f32>| {
        let (s, n) = v.fold((0.0f64, 0usize), |(s, n), x| (s + (x as f64).powi(2), n + 1));
        (s / n as f64).sqrt()
    };
    let rms_ancien = rms(&mut ancien.iter().map(|d| d.length()));
    let rms_nouveau = rms(&mut echantillons.iter().map(|e| e.3.length()));
    let max_ancien = ancien.iter().map(|d| d.length()).fold(0.0, f32::max);
    let max_nouveau = echantillons.iter().map(|e| e.3.length()).fold(0.0, f32::max);
    println!("vent : rms {rms_nouveau:.3} (reference {rms_ancien:.3}), max {max_nouveau:.3} (reference {max_ancien:.3})");
    assert!((rms_nouveau / rms_ancien - 1.0).abs() < 0.35, "amplitude moyenne trop eloignee");
    assert!((max_nouveau / max_ancien - 1.0).abs() < 0.35, "amplitude maximale trop eloignee");
    for (i, (p, r, tps, d)) in echantillons.iter().enumerate() {
        if p.z <= 0.0 {
            assert_eq!(*d, Vec2::ZERO);
            assert_eq!(ancien[i], Vec2::ZERO);
        }
        assert!(d.length() < 0.8);
        let suivant = crate::foliage::vent_local(*p, *r, tps + 1.0 / 60.0);
        assert!((suivant - *d).length() < 0.05, "saut de vent en {p} a t = {tps}");
    }
}

/// Nuages : reglages par defaut, couverture, vent et teinte selon la meteo, derive du vent sur des pas fixes.
#[test]
fn nuages_echantillonnes() {
    use crate::sky::{lisser_le_vent, nuages_de_la_meteo, CloudSettings};
    let cs = CloudSettings::default();
    let mut t = format!("defaut enabled={} density={} wind_speed={} wind_offset={} vent_meteo={}\n", cs.enabled, cs.density, cs.wind_speed, cs.wind_offset, cs.vent_de_la_meteo);
    for meteo in 0..=4u32 {
        for g in [0.0f32, 0.1, 0.25, 0.5, 0.75, 1.0, 1.5] {
            let n = nuages_de_la_meteo(meteo, g, cs.density);
            let _ = writeln!(t, "meteo {meteo} grade {g} -> couverture {} vent {} sombre {}", n.couverture, n.vent, n.sombre);
        }
    }
    let mut v = 1.0f32;
    for i in 0..50 {
        v = lisser_le_vent(v, if i < 25 { 2.5 } else { 0.5 }, 1.0 / 30.0);
        let _ = writeln!(t, "lisser {i} {v}");
    }
    verifier("nuages_echantillons", &t);
}

/// Lignes de l'onglet Reputation sur des etats synthetiques, avec le vrai `Faction.dbc` du client.
#[test]
fn reputations_sur_etats_synthetiques() {
    use crate::factions::{lignes_de_reputation, FactionIndex, PlayerReputations};
    use quest3d_net::world::factions::FactionStanding;
    let Some(set) = client() else {
        eprintln!("QUEST3D_MPQ_CLIENT absent : test ignore");
        return;
    };
    let index = FactionIndex::load(&set);
    let mut rng = Lcg(542);
    let mut t = String::new();
    for etat in 0..16u32 {
        let n = [0usize, 1, 10, 40, 128, 128, 128, 128][etat as usize % 8];
        let standings = (0..n)
            .map(|i| {
                let r = rng.suivant();
                // Drapeaux du serveur : visible (1), en guerre (2), cachee (4), paix forcee (16), inactive (32).
                let mut flags = if etat < 8 { (r & 0x37) as u8 } else { 0x01 | (r & 0x32) as u8 };
                if etat == 15 && i % 3 == 0 {
                    flags = 0;
                }
                FactionStanding { flags, standing: (rng.suivant() % 90_000) as i32 - 45_000 }
            })
            .collect();
        let reps = PlayerReputations { standings, ..Default::default() };
        let lignes = lignes_de_reputation(&index, &reps);
        let _ = writeln!(t, "== etat {etat} : {n} standings -> {} lignes", lignes.len());
        for l in &lignes {
            let _ = writeln!(t, "{l:?}");
        }
    }
    verifier("reputations_lignes", &t);
}

/// Tirs de munition : modele et rotation par sort (egalite exacte), duree du vol par distance (reglage reecrit :
/// vitesse de `Spell.dbc` au lieu d'une vitesse unique, bornes 0,1 a 1,2 s au lieu de 0,12 a 0,8 s).
/// TSK-1451 : ecart documente pour la duree : sur 0 a 60 m, chaque duree reste dans un facteur 2 de la reference
/// (tir automatique : 40 au lieu de 35 m/s ; lancer et baguette : 20 m/s), et la trajectoire reste la ligne droite
/// du depart a l'arrivee (positions identiques a la reference a l'arrivee).
#[test]
fn tirs_de_munition_echantillonnes() {
    use crate::tirs_de_munition::{duree_du_vol, munition_du_sort};
    let Some(reference) = std::fs::read_to_string(dossier().join("tirs_de_munition.txt")).ok() else { return };
    let mut sorts = Vec::new();
    let mut durees = Vec::new();
    for l in reference.lines() {
        if let Some(r) = l.strip_prefix("sort ") {
            let s: u32 = r.split(' ').next().unwrap().parse().unwrap();
            assert_eq!(l, format!("sort {s} {:?}", munition_du_sort(s)), "modele de munition change");
            sorts.push(s);
        } else if let Some(r) = l.strip_prefix("duree ") {
            let (d, ancienne) = r.split_once(' ').unwrap();
            durees.push((d.parse::<f32>().unwrap(), ancienne.parse::<f32>().unwrap()));
        }
    }
    assert_eq!((sorts.len(), durees.len()), (6, 121));
    for s in sorts {
        for &(d, ancienne) in &durees {
            let nouvelle = duree_du_vol(s, Vec3::ZERO, Vec3::new(d, 0.0, 0.0));
            assert!((0.1..=1.2).contains(&nouvelle));
            assert!(nouvelle / ancienne <= 2.0 && ancienne / nouvelle <= 2.0, "sort {s}, {d} m : {nouvelle} s contre {ancienne} s");
        }
    }
    println!("tirs_de_munition : 6 modeles identiques, 726 durees dans un facteur 2 de la reference");
}
