//! TSK-1307 (socle de TSK-1276, DEC-043) : un client moderne (CASC) servi au jeu, en memoire, derriere le trait
//! `quest3d_mpq::SourceModerne`. Commun a WotLK (personnages HD de Forever, CASC « derriere » ou « devant ») et a
//! Cata ; ce qui est propre a un client (DB2 sans nom, DBC 3.3.5 fabriques) se branche par `Tables`
//! (`quest3d-donnees-cata` pour 4.4).
//!
//! * `ouvrir(dossier, tables)` : un `MpqSet` fait du seul client moderne ;
//! * `monter(set, dossier, tables)` : un client moderne derriere des archives MPQ ;
//! * `SourceCasc` : lecture par nom ou FileDataID, DB2 lues malgre les sections chiffrees, tuiles ADT sans nom par
//!   le `MAID` du WDT, fichiers d'interface par `ManifestInterfaceData`.

use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};

use quest3d_casc::CascStorage;
use quest3d_mpq::{MpqSet, SourceModerne};

/// TSK-1153 : personnages HD (Forever, Cata).
pub mod personnage_hd;

/// TSK-1307 : tables propres a un client moderne, fournies par le mode qui les connait.
pub trait Tables: Send + Sync {
    /// DB2 que la racine CASC ne nomme pas : (table, FileDataID).
    fn sans_nom(&self) -> &'static [(&'static str, u32)];
    /// Un fichier absent du client fabrique depuis ses DB2 (DBC 3.3.5), ou `None`.
    fn fabriquer(&self, nom: &str, lire_db2: &dyn Fn(&str) -> Option<Vec<u8>>, existe: &dyn Fn(&str) -> bool) -> Option<Vec<u8>>;
}

/// TSK-1273 : dossier du client Cata des tests reels (`QUEST3D_CASC_CLIENT`). Absent : le test saute, sauf si
/// `QUEST3D_EXIGER_CLIENTS=1` (campagne Cata declaree), ou il echoue : plus de test « vert » sans client.
pub fn client_cata_de_test() -> Option<String> {
    let v = std::env::var("QUEST3D_CASC_CLIENT").ok().filter(|v| !v.trim().is_empty());
    assert!(v.is_some() || std::env::var("QUEST3D_EXIGER_CLIENTS").as_deref() != Ok("1"), "QUEST3D_CASC_CLIENT requis (QUEST3D_EXIGER_CLIENTS=1)");
    v
}

/// Un client moderne seul (CASC, aucune archive MPQ).
pub fn ouvrir(dossier: &Path, tables: Option<Box<dyn Tables>>) -> io::Result<MpqSet> {
    Ok(MpqSet::depuis_source_moderne(Arc::new(SourceCasc::ouvrir_avec(dossier, tables)?)))
}

/// Ajoute un client moderne derriere les archives de `set` ; en cas d'echec, `set` reste intact (TSK-1266).
pub fn monter(set: &mut MpqSet, dossier: &Path, tables: Option<Box<dyn Tables>>) -> io::Result<()> {
    set.monter_source_moderne(Arc::new(SourceCasc::ouvrir_avec(dossier, tables)?));
    Ok(())
}

/// TSK-1222 : `World\Maps\<carte>\<carte>_<x>_<y>[suffixe].adt` -> (carte, indice dans `MAID`, champ).
/// Champs de `SMMapFileDataIDs` : racine, `_obj0`, `_obj1`, `_tex0`, `_lod` (puis textures de carte).
fn tuile_du_nom(nom: &str) -> Option<(String, usize, usize)> {
    let n = nom.replace('/', "\\").to_ascii_lowercase();
    let reste = n.strip_prefix("world\\maps\\")?.strip_suffix(".adt")?;
    let (carte, fichier) = reste.split_once('\\')?;
    let suite = fichier.strip_prefix(carte)?.strip_prefix('_')?;
    let mut p = suite.splitn(3, '_');
    let x: usize = p.next()?.parse().ok()?;
    let y: usize = p.next()?.parse().ok()?;
    let champ = match p.next() {
        None => 0,
        Some("obj0") => 1,
        Some("obj1") => 2,
        Some("tex0") => 3,
        Some("lod") => 4,
        Some(_) => return None,
    };
    (x < 64 && y < 64).then(|| (carte.to_string(), y * 64 + x, champ))
}

/// TSK-1222 : le bloc `MAID` d'un WDT (`DIAM` sur disque), 64 x 64 entrees de 8 FileDataID.
pub fn lire_maid(wdt: &[u8]) -> Option<Vec<[u32; 8]>> {
    let mut o = wdt;
    while o.len() >= 8 {
        let taille = u32::from_le_bytes(o[4..8].try_into().ok()?) as usize;
        let corps = o.get(8..8 + taille)?;
        if &o[..4] == b"DIAM" {
            return Some(corps.as_chunks::<32>().0.iter().map(|e| std::array::from_fn(|i| u32::from_le_bytes(e[i * 4..i * 4 + 4].try_into().unwrap()))).collect());
        }
        o = &o[8 + taille..];
    }
    None
}

/// Un client moderne (CASC) servi au jeu.
#[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
pub struct SourceCasc {
    casc: CascStorage,
    /// `MAID` des WDT deja lus (carte en minuscules -> FileDataID par tuile).
    maid: Mutex<HashMap<String, Option<Arc<Vec<[u32; 8]>>>>>,
    /// TSK-1280 : `ManifestInterfaceData` (chemin en minuscules -> FileDataID), lue au premier besoin.
    interface: std::sync::OnceLock<HashMap<String, u32>>,
    tables: Option<Box<dyn Tables>>,
}

/// TSK-1280 : FileDataID de `ManifestInterfaceData`, l'index des fichiers d'interface que la racine CASC ne nomme pas.
const MANIFEST_INTERFACE_DATA: u32 = 1375801;

/// Chemin d'interface normalise : minuscules, `\`, `..` resolus.
fn cle_d_interface(nom: &str) -> String {
    let mut p: Vec<&str> = Vec::new();
    for c in nom.split(['\\', '/']) {
        match c {
            "" | "." => {}
            ".." => {
                p.pop();
            }
            _ => p.push(c),
        }
    }
    p.join("\\").to_ascii_lowercase()
}

impl SourceCasc {
    pub fn ouvrir(dossier: &Path) -> io::Result<Self> {
        Self::ouvrir_avec(dossier, None)
    }

    pub fn ouvrir_avec(dossier: &Path, tables: Option<Box<dyn Tables>>) -> io::Result<Self> {
        let casc = CascStorage::open(dossier).map_err(|e| io::Error::other(format!("CASC {} : {e}", dossier.display())))?;
        Ok(Self { casc, maid: Default::default(), interface: Default::default(), tables })
    }

    fn sans_nom(&self) -> &'static [(&'static str, u32)] {
        self.tables.as_ref().map_or(&[], |t| t.sans_nom())
    }

    /// TSK-1280 : FileDataID d'un fichier `Interface\...` par `ManifestInterfaceData` (champ 0 FDID, 1 dossier, 2 nom).
    pub fn fdid_d_interface(&self, nom: &str) -> Option<u32> {
        let cle = cle_d_interface(nom);
        if !cle.starts_with("interface\\") {
            return None;
        }
        let index = self.interface.get_or_init(|| {
            let Some(t) = self.casc.read_partiel_by_file_data_id(MANIFEST_INTERFACE_DATA).ok().and_then(|(o, _)| quest3d_formats::dbc::DbcTable::parse_any(&o).ok()) else {
                return HashMap::new();
            };
            (0..t.record_count)
                .filter_map(|i| t.get_row_by_index(i))
                .map(|r| (cle_d_interface(&format!("{}\\{}", r.get_string(1), r.get_string(2))), r.get_u32(0)))
                .collect()
        });
        index.get(&cle).copied()
    }

    pub fn casc(&self) -> &CascStorage {
        &self.casc
    }

    /// TSK-1222 : FileDataID d'une tuile ADT sans nom dans la racine CASC, par le `MAID` du WDT.
    pub fn fdid_de_tuile(&self, nom: &str) -> Option<u32> {
        let (carte, i, champ) = tuile_du_nom(nom)?;
        self.fdid_du_maid(&carte, i, champ)
    }

    fn fdid_du_maid(&self, carte: &str, i: usize, champ: usize) -> Option<u32> {
        let maid = {
            let mut cache = self.maid.lock().unwrap_or_else(|e| e.into_inner());
            if !cache.contains_key(carte) {
                let wdt = self.casc.read_by_path(&format!("world\\maps\\{carte}\\{carte}.wdt")).ok();
                cache.insert(carte.to_string(), wdt.as_deref().and_then(lire_maid).map(Arc::new));
            }
            cache.get(carte).cloned().flatten()?
        };
        Some(maid.get(i)?[champ]).filter(|&f| f != 0)
    }

    /// Une DB2 par son nom de table, ou par son FileDataID connu si la racine ne la nomme pas.
    fn lire_db2(&self, table: &str) -> Option<Vec<u8>> {
        self.lire(&format!("DBFilesClient\\{table}.db2")).or_else(|| {
            let f = self.sans_nom().iter().find(|(n, _)| *n == table)?.1;
            self.casc.read_partiel_by_file_data_id(f).ok().map(|(o, _)| o)
        })
    }
}

impl SourceModerne for SourceCasc {
    fn lire(&self, nom: &str) -> Option<Vec<u8>> {
        let c = &self.casc;
        // TSK-1100 : une DB2 se lit meme si des sections sont chiffrees par une cle inconnue.
        if nom.to_ascii_lowercase().ends_with(".db2") {
            // TSK-1299 : une DB2 que la racine ne nomme pas se trouve par son FileDataID connu (`SANS_NOM`).
            let f = c.resolve_path(nom).or_else(|| {
                let table = nom.rsplit(['\\', '/']).next()?.strip_suffix(".db2")?;
                Some(self.sans_nom().iter().find(|(n, _)| n.eq_ignore_ascii_case(table))?.1)
            });
            return f.and_then(|f| c.read_partiel_by_file_data_id(f).ok()).map(|(o, _)| o);
        }
        c.read_by_path(nom)
            .ok()
            .or_else(|| c.read_by_file_data_id(self.fdid_de_tuile(nom)?).ok())
            .or_else(|| c.read_by_file_data_id(self.fdid_d_interface(nom)?).ok())
            // TSK-1222 E2 : un DBC 3.3.5 absent du client 4.4 se fabrique depuis sa DB2.
            .or_else(|| self.tables.as_ref()?.fabriquer(nom, &|t| self.lire_db2(t), &|chemin| c.resolve_path(chemin).is_some()))
    }

    fn contient(&self, nom: &str) -> bool {
        self.casc.resolve_path(nom).is_some() || self.fdid_de_tuile(nom).is_some() || self.fdid_d_interface(nom).is_some()
    }

    fn lire_fdid(&self, fdid: u32) -> Option<Vec<u8>> {
        self.casc.read_by_file_data_id(fdid).ok()
    }

    fn contient_fdid(&self, fdid: u32) -> bool {
        self.casc.contient_le_file_data_id(fdid)
    }

    fn fdid_de_minicarte(&self, carte: &str, x: usize, y: usize) -> Option<u32> {
        (x < 64 && y < 64).then_some(())?;
        self.fdid_du_maid(&carte.to_ascii_lowercase(), y * 64 + x, 7)
    }
}

#[cfg(test)]
mod tests {
    use super::{lire_maid, tuile_du_nom};

    #[test]
    fn le_nom_de_tuile_donne_l_indice_et_le_champ_du_maid() {
        assert_eq!(tuile_du_nom("World\\Maps\\Azeroth\\Azeroth_32_48.adt"), Some(("azeroth".into(), 48 * 64 + 32, 0)));
        assert_eq!(tuile_du_nom("world/maps/Kalimdor/Kalimdor_1_2_tex0.adt"), Some(("kalimdor".into(), 2 * 64 + 1, 3)));
        assert_eq!(tuile_du_nom("World\\Maps\\Azeroth\\Azeroth_32_48_lod.adt").map(|t| t.2), Some(4));
        assert_eq!(tuile_du_nom("World\\Maps\\Azeroth\\Azeroth_32_48_tex1.adt"), None);
        assert_eq!(tuile_du_nom("World\\Maps\\Azeroth\\Azeroth.wdt"), None);
        assert_eq!(tuile_du_nom("World\\Maps\\Azeroth\\Kalimdor_1_2.adt"), None);
        let mut wdt = b"REVM\x04\x00\x00\x00\x12\x00\x00\x00DIAM".to_vec();
        wdt.extend_from_slice(&64u32.to_le_bytes());
        wdt.extend((1..=16u32).flat_map(u32::to_le_bytes));
        let m = lire_maid(&wdt).unwrap();
        assert_eq!(m.len(), 2);
        assert_eq!(m[1], [9, 10, 11, 12, 13, 14, 15, 16]);
        assert!(lire_maid(b"REVM\x04\x00\x00\x00\x12\x00\x00\x00").is_none());
    }
}
