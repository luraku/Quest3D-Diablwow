//! TSK-1418 C02 : empreintes d'atlas composés sur le client réel, gelées avant la migration vers
//! `Personnalisation` et comparées après. Fichier de référence : `empreintes_atlas.txt`.
//! `QUEST3D_EMPREINTES_ECRIRE=1` réécrit le fichier (à ne faire qu'avant un changement voulu).

use crate::atlas::composite_player_atlas;
use crate::indices::{CharSectionsIndex, ItemDisplayInfoIndex};
use crate::types::CharacterAppearance;
use crate::{build_npc_composite_atlas, Personnalisation, RawRgbaAtlas};
use quest3d_mpq::MpqSet;

const REFERENCE: &str = include_str!("empreintes_atlas.txt");

fn fnv1a(octets: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for o in octets {
        h ^= *o as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn empreinte(atlas: &RawRgbaAtlas) -> u64 {
    let mut octets = Vec::with_capacity(atlas.data.len() + 8);
    octets.extend_from_slice(&atlas.width.to_le_bytes());
    octets.extend_from_slice(&atlas.height.to_le_bytes());
    octets.extend_from_slice(&atlas.data);
    fnv1a(&octets)
}

/// (nom, race, sexe, peau, visage, coiffure, couleur de cheveux, pilosité, équipement)
#[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
fn fixtures() -> Vec<(&'static str, Personnalisation, Vec<(usize, u32)>)> {
    let p = |race, sexe, peau, visage, coiffure, couleur_cheveux, pilosite| Personnalisation {
        race,
        sexe,
        peau,
        visage,
        coiffure,
        couleur_cheveux,
        pilosite,
    };
    vec![
        ("orc_m_equipe", p(2, 0, 0, 0, 0, 0, 0), vec![(4, 1460), (6, 1463), (7, 1465)]),
        ("humain_f", p(1, 1, 3, 2, 4, 5, 1), vec![]),
        ("nain_m_barbe", p(3, 0, 2, 5, 3, 2, 4), vec![]),
        ("elfe_sang_m", p(10, 0, 1, 2, 3, 4, 0), vec![]),
        ("elfe_sang_f", p(10, 1, 2, 1, 5, 3, 2), vec![]),
        ("elfe_sang_m_equipe", p(10, 0, 0, 0, 0, 0, 0), vec![(3, 1460), (4, 1460), (6, 1463), (9, 1465)]),
        ("draenei_f", p(11, 1, 4, 3, 2, 1, 3), vec![]),
        ("tauren_m", p(6, 0, 5, 1, 2, 1, 2), vec![]),
        ("mort_vivant_f", p(5, 1, 1, 4, 3, 2, 1), vec![]),
        ("troll_m", p(8, 0, 2, 3, 1, 4, 2), vec![]),
    ]
}

fn calculer(mpq: &MpqSet) -> Vec<String> {
    let cs = CharSectionsIndex::load(mpq);
    let id = ItemDisplayInfoIndex::load(mpq);
    let mut lignes = Vec::new();
    for (nom, p, equipement) in fixtures() {
        let mut equip = [None; 19];
        for (emplacement, affichage) in &equipement {
            equip[*emplacement] = Some(*affichage);
        }
        let pnj = build_npc_composite_atlas(mpq, &cs, &id, p, &equip).expect("atlas de PNJ");
        let appearance = CharacterAppearance {
            name: "fixture".into(),
            race: p.race,
            gender: p.sexe,
            skin: p.peau,
            face: p.visage,
            hair_style: p.coiffure,
            hair_color: p.couleur_cheveux,
            facial_hair: p.pilosite,
            class: 1,
            initial_equipment: [(0, 0); 23],
        };
        let joueur = composite_player_atlas(mpq, &cs, &id, &appearance, &equip).expect("atlas de joueur");
        let resolu = cs.resolve(p);
        let resolu = format!(
            "{}|{}|{}|{}|{}|{}|{}|{}",
            resolu.body_skin,
            resolu.skin_extra,
            resolu.face_lower,
            resolu.face_upper,
            resolu.facial_hair_lower,
            resolu.facial_hair_upper,
            resolu.hair,
            resolu.underwear.join(",")
        );
        lignes.push(format!(
            "{nom} pnj={:016x} joueur={:016x} sections={:016x}",
            empreinte(&pnj),
            empreinte(&joueur),
            fnv1a(resolu.as_bytes())
        ));
    }
    lignes
}

#[test]
fn tsk1418_les_atlas_des_fixtures_gardent_leur_empreinte() {
    let d = quest3d_mpq::chemin_du_client_de_test();
    let Ok(mpq) = MpqSet::open(d, &[format!("{d}/enUS")]) else {
        eprintln!("client WotLK absent : test ignore");
        return;
    };
    let lignes = calculer(&mpq);
    for l in &lignes {
        println!("[TSK-1418] {l}");
    }
    if std::env::var("QUEST3D_EMPREINTES_ECRIRE").is_ok() {
        let chemin = concat!(env!("CARGO_MANIFEST_DIR"), "/src/empreintes_atlas.txt");
        std::fs::write(chemin, lignes.join("\n") + "\n").expect("ecriture des empreintes");
        return;
    }
    let attendues: Vec<&str> = REFERENCE.lines().filter(|l| !l.trim().is_empty()).collect();
    assert_eq!(attendues.len(), lignes.len(), "nombre de fixtures");
    for (a, l) in attendues.iter().zip(&lignes) {
        assert_eq!(*a, l.as_str());
    }
}
