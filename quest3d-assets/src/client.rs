//! TSK-1009 -- detection du client pointe par `--client` : dossier `Data`, langue, archives MPQ
//! (nom et taille, dans l'ordre de priorite de `quest3d-mpq`), build (version de `Wow.exe` quand il
//! est a cote), correctifs hors du 3.3.5a d'origine (clients HD et personnalises), empreinte.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Archives d'un client 3.3.5a d'origine (noms en minuscules, `xxxx` pour la langue).
const ARCHIVES_D_ORIGINE: &[&str] = &[
    "common.mpq",
    "common-2.mpq",
    "expansion.mpq",
    "lichking.mpq",
    "patch.mpq",
    "patch-2.mpq",
    "patch-3.mpq",
    "locale-xxxx.mpq",
    "speech-xxxx.mpq",
    "expansion-locale-xxxx.mpq",
    "expansion-speech-xxxx.mpq",
    "lichking-locale-xxxx.mpq",
    "lichking-speech-xxxx.mpq",
    "base-xxxx.mpq",
    "patch-xxxx.mpq",
    "patch-xxxx-2.mpq",
    "patch-xxxx-3.mpq",
];

/// Build de 3.3.5a.
pub const BUILD_3_3_5A: u32 = 12340;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Archive {
    /// Chemin relatif au dossier `Data` (`patch-3.MPQ`, `enUS/patch-enUS-3.MPQ`), separateur `/`.
    pub nom: String,
    pub taille: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientDetecte {
    pub data: PathBuf,
    pub langue: String,
    /// Build lu dans `Wow.exe` (ressource `FileVersion`), `None` sans executable Windows a cote.
    pub build: Option<u32>,
    /// De la plus prioritaire a la moins prioritaire.
    pub archives: Vec<Archive>,
    /// Archives absentes d'un 3.3.5a d'origine (correctifs HD, personnalises).
    pub correctifs_supplementaires: Vec<String>,
    /// SHA-256 des noms et tailles des archives, en hexadecimal : deux machines qui ont le meme client
    /// ont la meme empreinte (les dates de modification, qui changent a la copie, n'y entrent pas).
    pub empreinte: String,
}

impl ClientDetecte {
    /// Un client avec des correctifs au-dela du 3.3.5a d'origine (client HD notamment).
    pub fn est_modifie(&self) -> bool {
        !self.correctifs_supplementaires.is_empty()
    }

    /// Resume d'une ligne pour le journal.
    pub fn resume(&self) -> String {
        let build = self.build.map_or_else(|| "build inconnu".to_string(), |b| format!("build {b}"));
        let correctifs = if self.est_modifie() { format!(", {} correctif(s) en plus : {}", self.correctifs_supplementaires.len(), self.correctifs_supplementaires.join(", ")) } else { ", client d'origine".into() };
        // L'empreinte (noms et tailles des archives) se compare d'une machine a l'autre.
        let empreinte = &self.empreinte[..self.empreinte.len().min(12)];
        format!("{} ({}, {}, {} archives{correctifs}, empreinte {empreinte})", self.data.display(), self.langue, build, self.archives.len())
    }
}

/// Detecte le client sous `data` (le dossier `Data`, ou son parent). Erreur si aucune archive.
pub fn detecter_le_client(data: &Path) -> Result<ClientDetecte, String> {
    let data = if data.join("Data").est_dossier() && !contient_des_mpq(data) { data.join("Data") } else { data.to_path_buf() };
    if !data.est_dossier() {
        return Err(format!("{} n'est pas un dossier", data.display()));
    }
    let langue = quest3d_mpq::langue_du_client(&data);
    let mut archives = Vec::new();
    let mut ajouter = |chemin: &Path, prefixe: &str| {
        let Ok(entrees) = quest3d_plateforme::fs::read_dir(chemin) else { return };
        for e in entrees.flatten() {
            let p = e.path();
            let est_mpq = p.extension().is_some_and(|x| x.eq_ignore_ascii_case("mpq"));
            if !p.est_fichier() || !est_mpq || quest3d_mpq::is_backup_archive(&p) {
                continue;
            }
            let nom = format!("{prefixe}{}", p.file_name().unwrap_or_default().to_string_lossy());
            archives.push(Archive { nom, taille: e.metadata().map(|m| m.len()).unwrap_or(0) });
        }
    };
    ajouter(&data, "");
    ajouter(&data.join(&langue), &format!("{langue}/"));
    if archives.is_empty() {
        return Err(format!("aucune archive MPQ sous {} : pointer --client sur le dossier Data d'un client 3.3.5a", data.display()));
    }
    archives.sort_by_key(|a| std::cmp::Reverse(a.nom.to_ascii_lowercase()));
    archives.sort_by_key(|a| std::cmp::Reverse(priorite(&a.nom)));
    let origine: Vec<String> = ARCHIVES_D_ORIGINE.iter().map(|n| n.replace("xxxx", &langue.to_ascii_lowercase())).collect();
    let correctifs_supplementaires = archives
        .iter()
        .map(|a| a.nom.rsplit('/').next().unwrap_or(&a.nom).to_string())
        .filter(|n| !origine.contains(&n.to_ascii_lowercase()))
        .collect();
    let empreinte = empreinte_des_archives(&archives);
    let build = data.parent().and_then(build_de_l_executable);
    Ok(ClientDetecte { data, langue, build, archives, correctifs_supplementaires, empreinte })
}

fn contient_des_mpq(dossier: &Path) -> bool {
    quest3d_plateforme::fs::read_dir(dossier).map(|d| d.flatten().any(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("mpq")))).unwrap_or(false)
}

/// Rang d'une archive : celui de `quest3d-mpq` (correctifs au-dessus des archives de base), puis le nom.
fn priorite(nom: &str) -> (u32, u32) {
    let fichier = nom.rsplit('/').next().unwrap_or(nom).to_ascii_lowercase();
    if fichier == "patch.mpq" {
        return (1, 2);
    }
    let Some(tag) = fichier.strip_prefix("patch-").and_then(|t| t.strip_suffix(".mpq")) else { return (0, 0) };
    let est_langue = |l: &str| l.len() == 4 && l.chars().all(|c| c.is_ascii_alphabetic());
    let (langue, palier) = match tag.split_once('-') {
        Some((l, p)) if est_langue(l) => (true, p),
        None if est_langue(tag) => (true, ""),
        _ => (false, tag),
    };
    let rang = match palier.chars().next() {
        None => 1,
        Some(c) if c.is_ascii_digit() => c.to_digit(10).unwrap_or(0),
        Some(c) if c.is_ascii_alphabetic() => 10 + (c as u32 - 'a' as u32),
        _ => 0,
    };
    (1, rang * 2 + langue as u32)
}

fn empreinte_des_archives(archives: &[Archive]) -> String {
    let mut h = Sha256::new();
    let mut tries: Vec<&Archive> = archives.iter().collect();
    tries.sort_by_key(|a| a.nom.to_ascii_lowercase());
    for a in tries {
        h.update(a.nom.to_ascii_lowercase().as_bytes());
        h.update([0]);
        h.update(a.taille.to_le_bytes());
    }
    h.finalize().iter().map(|o| format!("{o:02x}")).collect()
}

/// Build lu dans la ressource de version de `Wow.exe` : la chaine UTF-16 `FileVersion` suivie de
/// `3, 3, 5, 12340` (ou `3.3.5.12340`) ; le dernier nombre est le build.
fn build_de_l_executable(dossier: &Path) -> Option<u32> {
    let exe = ["Wow.exe", "WoW.exe", "wow.exe"].iter().map(|n| dossier.join(n)).find(|p| p.est_fichier())?;
    let octets = quest3d_plateforme::fs::read(exe).ok()?;
    build_dans_la_ressource(&octets)
}

/// Cherche `FileVersion` en UTF-16LE et lit la valeur qui suit.
pub fn build_dans_la_ressource(octets: &[u8]) -> Option<u32> {
    let cle: Vec<u8> = "FileVersion".encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
    let mut debut = 0;
    while let Some(i) = octets[debut..].windows(cle.len()).position(|w| w == cle.as_slice()) {
        let mut j = debut + i + cle.len();
        // Terminateur et alignement : des zeros jusqu'au premier caractere.
        while j + 1 < octets.len() && octets[j] == 0 && octets[j + 1] == 0 {
            j += 2;
        }
        let mut valeur = String::new();
        while j + 1 < octets.len() {
            let c = u16::from_le_bytes([octets[j], octets[j + 1]]);
            if c == 0 {
                break;
            }
            valeur.push(char::from_u32(c as u32).unwrap_or('?'));
            j += 2;
        }
        let nombres: Vec<u32> = valeur.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).collect();
        if nombres.len() >= 4 {
            return nombres.last().copied();
        }
        debut += i + cle.len();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dossier_temporaire(nom: &str) -> PathBuf {
        let d = quest3d_plateforme::env::temp_dir().join(format!("quest3d-assets-{nom}-{}", std::process::id()));
        let _ = quest3d_plateforme::fs::remove_dir_all(&d);
        quest3d_plateforme::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn un_client_hd_se_detecte_par_ses_correctifs_et_son_empreinte() {
        let racine = dossier_temporaire("client");
        let data = racine.join("Data");
        quest3d_plateforme::fs::create_dir_all(data.join("enUS")).unwrap();
        quest3d_plateforme::fs::create_dir_all(racine.join("WTF")).unwrap();
        quest3d_plateforme::fs::write(racine.join("WTF/Config.wtf"), "SET locale \"enUS\"\n").unwrap();
        for (n, t) in [("common.MPQ", 10), ("patch.MPQ", 3), ("patch-3.MPQ", 4), ("patch-z.MPQ", 7), ("enUS/patch-enUS-3.MPQ", 5), ("enUS/backup-enUS.MPQ", 9)] {
            quest3d_plateforme::fs::write(data.join(n), vec![0u8; t]).unwrap();
        }
        // Ressource de version minimale d'un Wow.exe.
        let mut exe = b"MZ....".to_vec();
        exe.extend("FileVersion".encode_utf16().flat_map(|c| c.to_le_bytes()));
        exe.extend([0, 0, 0, 0]);
        exe.extend("3, 3, 5, 12340".encode_utf16().flat_map(|c| c.to_le_bytes()));
        exe.extend([0, 0]);
        quest3d_plateforme::fs::write(racine.join("Wow.exe"), exe).unwrap();

        let c = detecter_le_client(&racine).expect("client");
        assert_eq!(c.data, data, "le parent de Data est accepte");
        assert_eq!((c.langue.as_str(), c.build), ("enUS", Some(BUILD_3_3_5A)));
        let noms: Vec<&str> = c.archives.iter().map(|a| a.nom.as_str()).collect();
        assert_eq!(noms, ["patch-z.MPQ", "enUS/patch-enUS-3.MPQ", "patch-3.MPQ", "patch.MPQ", "common.MPQ"], "ordre de priorite, sans backup");
        assert_eq!(c.correctifs_supplementaires, ["patch-z.MPQ"]);
        assert!(c.est_modifie());
        assert_eq!(c.empreinte.len(), 64);
        let meme = detecter_le_client(&data).unwrap();
        assert_eq!(meme.empreinte, c.empreinte, "meme client, meme empreinte");
        quest3d_plateforme::fs::write(data.join("patch-z.MPQ"), vec![0u8; 8]).unwrap();
        assert_ne!(detecter_le_client(&data).unwrap().empreinte, c.empreinte, "une archive changee change l'empreinte");
        assert!(detecter_le_client(&racine.join("WTF")).is_err(), "pas d'archive : erreur");
        let _ = quest3d_plateforme::fs::remove_dir_all(&racine);
    }
}
