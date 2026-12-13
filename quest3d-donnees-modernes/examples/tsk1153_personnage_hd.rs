//! TSK-1153 lot A : le personnage HD d'une race et d'un sexe dans Forever (CASC) : modele, choix par
//! defaut, geosets, toiles et calques ; chaque toile composee en PNG dans `<sortie>`.
//! `tsk1153_personnage_hd <.../_forever_> <race> <sexe> <sortie> [peau,visage,coiffure,couleur,pilosite]` (`QUEST3D_CASC_LISTFILE`,
//! `QUEST3D_TACT_KEYS`).
use std::path::Path;

use quest3d_casc::{CascOpenOptions, CascStorage};
use quest3d_formats::m2::{M2Model, M2Skin};
use quest3d_donnees_modernes::personnage_hd::{composer, Donnees};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let casc = CascStorage::open_with(Path::new(&a[1]), &CascOpenOptions::from_env()).expect("CASC");
    let (race, sexe): (u32, u32) = (a[2].parse().unwrap(), a[3].parse().unwrap());
    let sortie = Path::new(&a[4]);
    std::fs::create_dir_all(sortie).unwrap();
    let lire = |fdid: u32| casc.read_by_file_data_id(fdid).ok();
    let d = Donnees::charger(|nom| {
        let f = casc.resolve_path(&format!("dbfilesclient/{}.db2", nom.to_ascii_lowercase()))?;
        casc.read_partiel_by_file_data_id(f).ok().map(|(o, _)| o)
    })
    .expect("tables");
    for av in d.avertissements() {
        println!("avertissement {av}");
    }
    let m = d.modele(race, sexe).expect("pas de modele pour cette race et ce sexe");
    println!("modele {m:?}");
    if let Some(o) = lire(m.fichier) {
        // Chunks du conteneur MD21 (squelette externe, animations par FileDataID...).
        let mut pos = 0usize;
        let mut chunks = Vec::new();
        while pos + 8 <= o.len() {
            let taille = u32::from_le_bytes(o[pos + 4..pos + 8].try_into().unwrap()) as usize;
            chunks.push(format!("{}:{}", String::from_utf8_lossy(&o[pos..pos + 4]), taille));
            pos += 8 + taille;
        }
        println!("chunks {chunks:?}");
    }
    match lire(m.fichier).and_then(|o| M2Model::parse(&o).ok()) {
        Some(m2) => {
            println!("os {} sequences {} attaches {} skin_file_ids {:?}", m2.bones.len(), m2.animations.len(), m2.attachments.len(), m2.skin_file_ids);
            if let Some(skin) = m2.skin_file_ids.first().and_then(|f| lire(*f)).and_then(|s| M2Skin::parse(&s).ok()) {
                let extraits: usize = (0..skin.submeshes.len()).filter_map(|i| m2.extract_submesh_geometry(&skin, i)).map(|g| g.indices.len()).sum();
                let illisibles = (0..skin.submeshes.len()).filter(|i| m2.extract_submesh_geometry(&skin, *i).is_none()).count();
                println!("sous-maillages : {} indices extraits sur {}, {illisibles} illisible(s)", extraits, skin.triangles.len());
                let max_tri = skin.triangles.iter().max().copied().unwrap_or(0);
                let max_idx = skin.indices.iter().max().copied().unwrap_or(0);
                let vs: Vec<(u16, u16, u16)> = skin.submeshes.iter().take(6).map(|s| (s.level, s.vertex_start, s.vertex_count)).collect();
                println!("skin : {} sommets references (max triangle {max_tri}, max sommet {max_idx}) ; (level, vertex_start, vertex_count) {vs:?}", skin.indices.len());
            }
            let skin = m2.skin_file_ids.first().and_then(|f| lire(*f)).and_then(|s| M2Skin::parse(&s).ok());
            let types: Vec<u32> = m2.textures.iter().map(|t| t.texture_type).collect();
            println!(
                "m2 v{} sommets {} triangles {} sous-maillages {} types de texture {types:?}",
                m2.version,
                m2.vertices.len(),
                skin.as_ref().map_or(0, |s| s.triangles.len() / 3),
                skin.as_ref().map_or(0, |s| s.submeshes.len())
            );
        }
        None => println!("m2 {} illisible", m.fichier),
    }
    let options = d.options(m.chr_model);
    for (id, f, c) in &options {
        let noms: Vec<String> = c.iter().take(12).map(|x| format!("{x}:{}", d.nom_de_choix(*x))).collect();
        println!("option {id} « {} » drapeaux {f:#x} {:?} {} choix {noms:?}", d.nom_d_option(*id), d.personnalisation_d_option(*id), c.len());
    }
    let mut conv = d.conversions(race, sexe);
    conv.sort();
    println!("{} conversions (option, valeur, choix, option dependante, valeur dependante) :", conv.len());
    for c in &conv {
        println!("  {c:?} « {} »", d.nom_de_choix(c.2));
    }
    // Apparence 3.3.5 facultative : `peau,visage,coiffure,couleur,pilosite`.
    let choix = match a.get(5) {
        Some(o) => {
            let v: Vec<u32> = o.split(',').map(|x| x.parse().unwrap()).collect();
            d.choix_de_l_apparence(race, sexe, m.chr_model, [v[0], v[1], v[2], v[3], v[4]])
        }
        None => d.choix_par_defaut(m.chr_model),
    };
    println!("choix : {:?}", choix.iter().map(|c| format!("{c} {}", d.nom_de_choix(*c))).collect::<Vec<_>>());
    println!("geosets {:?}", d.geosets(&choix));
    println!("sections {:?}", d.sections(m.disposition));
    for t in d.toiles(m.disposition, &choix) {
        println!("toile type {} {}x{} :", t.type_texture, t.largeur, t.hauteur);
        for c in &t.calques {
            println!("  cible {} fichier {} mode {} {:?}", c.cible, c.fichier, c.mode, c.rect);
        }
        let px = composer(&t, |f| lire(f).and_then(|o| quest3d_formats::blp::decode_blp(&o).ok()));
        let chemin = sortie.join(format!("race{race}_sexe{sexe}_type{}.png", t.type_texture));
        image::RgbaImage::from_raw(t.largeur, t.hauteur, px).unwrap().save(&chemin).unwrap();
        println!("  -> {}", chemin.display());
    }
}
