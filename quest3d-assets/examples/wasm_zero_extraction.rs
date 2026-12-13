//! TSK-1202 : essai sans fenetre de la zero extraction dans le navigateur. Construit en cdylib wasm32,
//! passe par wasm-bindgen et lance par Node (`docs/audits/TSK-1202/zero_extraction.sh` de quest-manager),
//! qui declare les MPQ d'un vrai client comme fichiers du navigateur et sert leurs tranches. Couvre la
//! lecture des MPQ par tranches (`quest3d-mpq`) et le systeme de fichiers en memoire (`quest3d-plateforme`) :
//! l'interface et les polices se compilent comme sur le bureau, dans la memoire du navigateur.

#[cfg(target_arch = "wasm32")]
mod essai {
    use std::path::{Path, PathBuf};

    use quest3d_plateforme::fs;
    use wasm_bindgen::prelude::*;
    use web_time::Instant;

    /// FNV-1a 64 bits (comparaison avec la sortie du bureau, meme calcul en Python).
    fn fnv(o: &[u8]) -> u64 {
        o.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3))
    }

    fn lister(racine: &Path, d: &Path, lignes: &mut Vec<String>) {
        let Ok(entrees) = fs::read_dir(d) else { return };
        for e in entrees.flatten() {
            let p = e.path();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                lister(racine, &p, lignes);
            } else if let Ok(o) = fs::read(&p) {
                lignes.push(format!("{}\t{}\t{:016x}", p.strip_prefix(racine).unwrap().display(), o.len(), fnv(&o)));
            }
        }
    }

    /// Taille et empreinte d'un fichier des MPQ du client (`data` : dossier `Data` declare par la page).
    #[wasm_bindgen]
    pub fn essai_mpq(data: String, nom: String) -> String {
        let debut = Instant::now();
        let set = match quest3d_mpq::MpqSet::open_without_backups(&data, &[PathBuf::from(&data).join("enUS")]) {
            Ok(s) => s,
            Err(e) => return format!("ERREUR ouverture : {e}"),
        };
        let ouverture = debut.elapsed();
        match set.read(&nom) {
            Some(o) => format!("{} archive(s) ouvertes en {} ms ; {nom} : {} octets, {:016x}", set.archive_count(), ouverture.as_millis(), o.len(), fnv(&o)),
            None => format!("ERREUR {nom} absent"),
        }
    }

    /// Execute l'etape `ui` ou `polices` du generateur vers `sortie` (memoire), puis liste ce qui est ecrit.
    #[wasm_bindgen]
    pub fn essai_etape(data: String, sortie: String, profil: String, etape: String) -> String {
        let etape = match etape.as_str() {
            "ui" => quest3d_assets::Etape::Ui,
            "polices" => quest3d_assets::Etape::Polices,
            autre => return format!("ERREUR etape {autre}"),
        };
        let d = quest3d_assets::Demande {
            client: data.into(),
            profil,
            sortie: PathBuf::from(&sortie),
            etapes: vec![etape],
            forcer: false,
            constater: false,
            retouches: None,
            bases_du_monde: Vec::new(),
        };
        let debut = Instant::now();
        let mut journal = Vec::new();
        let bilan = match quest3d_assets::executer(&d, &mut |l| journal.push(l)) {
            Ok(b) => b,
            Err(e) => return format!("ERREUR {e}\n{}", journal.join("\n")),
        };
        let duree = debut.elapsed();
        if bilan.echecs > 0 {
            return format!("ERREUR {} echec(s)\n{}", bilan.echecs, journal.join("\n"));
        }
        let mut lignes = Vec::new();
        lister(Path::new(&sortie), Path::new(&sortie), &mut lignes);
        lignes.sort();
        format!("# {} fichier(s) en {:.1} s\n{}", lignes.len(), duree.as_secs_f32(), lignes.join("\n"))
    }

    /// TSK-1202 : BLP dont l'en-tete annonce un niveau qui deborde (decalage 3956, longueur 2^32 - 3956) :
    /// sur 32 bits la somme revient a 0. Doit rendre une erreur, pas paniquer (une panique arrete le module).
    #[wasm_bindgen]
    pub fn essai_blp_hors_limites() -> String {
        let mut o = vec![0u8; 4096];
        o[0..4].copy_from_slice(b"BLP2");
        o[4..8].copy_from_slice(&1u32.to_le_bytes());
        o[8] = 2; // DXT
        o[12..16].copy_from_slice(&64u32.to_le_bytes());
        o[16..20].copy_from_slice(&64u32.to_le_bytes());
        o[20..24].copy_from_slice(&3956u32.to_le_bytes());
        o[84..88].copy_from_slice(&(u32::MAX - 3955).to_le_bytes());
        match std::panic::catch_unwind(|| quest3d_formats::blp::BlpImage::parse(&o).map(|_| ())) {
            Ok(Ok(())) => "ERREUR accepte".into(),
            Ok(Err(e)) => format!("refuse : {e}"),
            Err(_) => "ERREUR panique".into(),
        }
    }
}
