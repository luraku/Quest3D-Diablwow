//! Navigateur : environnement et systeme de fichiers du client (voir `lib.rs`).

pub mod env {
    use std::collections::BTreeMap;
    use std::ffi::{OsStr, OsString};
    use std::path::PathBuf;
    use std::sync::Mutex;

    static VARIABLES: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());

    /// Pose une variable d'environnement depuis la page (parametres de l'adresse, choix du joueur).
    #[wasm_bindgen::prelude::wasm_bindgen]
    pub fn quest3d_env(nom: &str, valeur: &str) {
        set_var(nom, valeur);
    }

    pub fn var<K: AsRef<OsStr>>(nom: K) -> Result<String, std::env::VarError> {
        VARIABLES.lock().unwrap().get(&*nom.as_ref().to_string_lossy()).cloned().ok_or(std::env::VarError::NotPresent)
    }

    pub fn var_os<K: AsRef<OsStr>>(nom: K) -> Option<OsString> {
        var(nom).ok().map(OsString::from)
    }

    pub fn set_var<K: AsRef<OsStr>, V: AsRef<OsStr>>(nom: K, valeur: V) {
        VARIABLES.lock().unwrap().insert(nom.as_ref().to_string_lossy().into_owned(), valeur.as_ref().to_string_lossy().into_owned());
    }

    pub fn remove_var<K: AsRef<OsStr>>(nom: K) {
        VARIABLES.lock().unwrap().remove(&*nom.as_ref().to_string_lossy());
    }

    pub fn vars() -> std::vec::IntoIter<(String, String)> {
        VARIABLES.lock().unwrap().clone().into_iter().collect::<Vec<_>>().into_iter()
    }

    pub fn temp_dir() -> PathBuf {
        PathBuf::from("/tmp")
    }

    pub fn current_dir() -> std::io::Result<PathBuf> {
        Ok(PathBuf::from("/"))
    }
}

pub mod fs {
    use std::collections::{BTreeMap, BTreeSet};
    use std::ffi::OsString;
    use std::io;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    use wasm_bindgen::prelude::*;
    use web_time::SystemTime;

    use crate::chemins::{normaliser, parents};

    enum Contenu {
        Memoire(Vec<u8>),
        /// Fichier choisi par le joueur : identifiant donne par la page et taille.
        Navigateur { id: u32, taille: u64 },
    }

    struct Entree {
        contenu: Contenu,
        modifie: SystemTime,
    }

    #[derive(Default)]
    struct Systeme {
        fichiers: BTreeMap<PathBuf, Entree>,
        dossiers: BTreeSet<PathBuf>,
    }

    static SYSTEME: Mutex<Systeme> = Mutex::new(Systeme { fichiers: BTreeMap::new(), dossiers: BTreeSet::new() });

    #[wasm_bindgen]
    extern "C" {
        /// Fournie par la page : `taille` octets du fichier `id` a partir de `debut` (lecture synchrone).
        #[wasm_bindgen(js_name = quest3dLireTranche)]
        fn lire_tranche_js(id: u32, debut: f64, taille: u32) -> Vec<u8>;
    }

    fn absent(p: &Path) -> io::Error {
        io::Error::new(io::ErrorKind::NotFound, format!("{} absent", p.display()))
    }

    impl Systeme {
        fn poser_les_parents(&mut self, p: &Path) {
            for a in parents(p) {
                self.dossiers.insert(a.to_path_buf());
            }
        }

        fn est_dossier(&self, p: &Path) -> bool {
            p == Path::new("/") || self.dossiers.contains(p)
        }
    }

    /// Declare un fichier choisi par le joueur (dossier `Data`, `WTF`...) sous `chemin`.
    #[wasm_bindgen]
    pub fn quest3d_fichier_du_navigateur(chemin: &str, id: u32, taille: f64) {
        fichier_du_navigateur(Path::new(chemin), id, taille as u64);
    }

    pub fn fichier_du_navigateur(chemin: &Path, id: u32, taille: u64) {
        let p = normaliser(chemin);
        let mut s = SYSTEME.lock().unwrap();
        s.poser_les_parents(&p);
        s.fichiers.insert(p, Entree { contenu: Contenu::Navigateur { id, taille }, modifie: SystemTime::UNIX_EPOCH });
    }

    /// Identifiant et taille d'un fichier choisi par le joueur (archives MPQ, lues par tranches).
    pub fn source_du_navigateur(chemin: &Path) -> Option<(u32, u64)> {
        match SYSTEME.lock().unwrap().fichiers.get(&normaliser(chemin))?.contenu {
            Contenu::Navigateur { id, taille } => Some((id, taille)),
            Contenu::Memoire(_) => None,
        }
    }

    pub fn lire_tranche(id: u32, debut: u64, taille: usize) -> Vec<u8> {
        lire_tranche_js(id, debut as f64, taille as u32)
    }

    pub fn read<P: AsRef<Path>>(p: P) -> io::Result<Vec<u8>> {
        let p = normaliser(p.as_ref());
        let s = SYSTEME.lock().unwrap();
        match &s.fichiers.get(&p).ok_or_else(|| absent(&p))?.contenu {
            Contenu::Memoire(o) => Ok(o.clone()),
            Contenu::Navigateur { id, taille } => {
                let (id, taille) = (*id, *taille);
                drop(s);
                Ok(lire_tranche(id, 0, taille as usize))
            }
        }
    }

    pub fn read_to_string<P: AsRef<Path>>(p: P) -> io::Result<String> {
        String::from_utf8(read(p)?).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    }

    pub fn write<P: AsRef<Path>, C: AsRef<[u8]>>(p: P, contenu: C) -> io::Result<()> {
        let p = normaliser(p.as_ref());
        let mut s = SYSTEME.lock().unwrap();
        if let Some(parent) = p.parent() {
            if !s.est_dossier(parent) {
                return Err(absent(parent));
            }
        }
        s.fichiers.insert(p, Entree { contenu: Contenu::Memoire(contenu.as_ref().to_vec()), modifie: SystemTime::now() });
        Ok(())
    }

    pub fn create_dir_all<P: AsRef<Path>>(p: P) -> io::Result<()> {
        let p = normaliser(p.as_ref());
        let mut s = SYSTEME.lock().unwrap();
        s.poser_les_parents(&p);
        if p != Path::new("/") {
            s.dossiers.insert(p);
        }
        Ok(())
    }

    pub fn create_dir<P: AsRef<Path>>(p: P) -> io::Result<()> {
        create_dir_all(p)
    }

    pub fn remove_file<P: AsRef<Path>>(p: P) -> io::Result<()> {
        let p = normaliser(p.as_ref());
        SYSTEME.lock().unwrap().fichiers.remove(&p).map(|_| ()).ok_or_else(|| absent(&p))
    }

    pub fn remove_dir_all<P: AsRef<Path>>(p: P) -> io::Result<()> {
        let p = normaliser(p.as_ref());
        let mut s = SYSTEME.lock().unwrap();
        if !s.est_dossier(&p) {
            return Err(absent(&p));
        }
        s.fichiers.retain(|f, _| !f.starts_with(&p));
        s.dossiers.retain(|d| !d.starts_with(&p));
        Ok(())
    }

    pub fn remove_dir<P: AsRef<Path>>(p: P) -> io::Result<()> {
        remove_dir_all(p)
    }

    pub fn rename<P: AsRef<Path>, Q: AsRef<Path>>(de: P, vers: Q) -> io::Result<()> {
        let (de, vers) = (normaliser(de.as_ref()), normaliser(vers.as_ref()));
        let mut s = SYSTEME.lock().unwrap();
        if let Some(e) = s.fichiers.remove(&de) {
            s.poser_les_parents(&vers);
            s.fichiers.insert(vers, e);
            return Ok(());
        }
        if !s.dossiers.contains(&de) {
            return Err(absent(&de));
        }
        let fichiers: Vec<PathBuf> = s.fichiers.keys().filter(|f| f.starts_with(&de)).cloned().collect();
        for f in fichiers {
            let e = s.fichiers.remove(&f).unwrap();
            s.fichiers.insert(vers.join(f.strip_prefix(&de).unwrap()), e);
        }
        let dossiers: Vec<PathBuf> = s.dossiers.iter().filter(|d| d.starts_with(&de)).cloned().collect();
        for d in dossiers {
            s.dossiers.remove(&d);
            s.dossiers.insert(vers.join(d.strip_prefix(&de).unwrap()));
        }
        s.poser_les_parents(&vers);
        Ok(())
    }

    pub fn copy<P: AsRef<Path>, Q: AsRef<Path>>(de: P, vers: Q) -> io::Result<u64> {
        let o = read(de)?;
        let n = o.len() as u64;
        write(vers, o)?;
        Ok(n)
    }

    pub fn exists<P: AsRef<Path>>(p: P) -> io::Result<bool> {
        Ok(metadata(p).is_ok())
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct FileType {
        dossier: bool,
    }

    impl FileType {
        pub fn is_dir(&self) -> bool {
            self.dossier
        }
        pub fn is_file(&self) -> bool {
            !self.dossier
        }
        pub fn is_symlink(&self) -> bool {
            false
        }
    }

    #[derive(Clone, Debug)]
    pub struct Metadata {
        type_: FileType,
        taille: u64,
        modifie: SystemTime,
    }

    impl Metadata {
        pub fn len(&self) -> u64 {
            self.taille
        }
        pub fn is_dir(&self) -> bool {
            self.type_.dossier
        }
        pub fn is_file(&self) -> bool {
            !self.type_.dossier
        }
        pub fn file_type(&self) -> FileType {
            self.type_
        }
        pub fn modified(&self) -> io::Result<SystemTime> {
            Ok(self.modifie)
        }
    }

    pub fn metadata<P: AsRef<Path>>(p: P) -> io::Result<Metadata> {
        let p = normaliser(p.as_ref());
        let s = SYSTEME.lock().unwrap();
        if let Some(e) = s.fichiers.get(&p) {
            let taille = match &e.contenu {
                Contenu::Memoire(o) => o.len() as u64,
                Contenu::Navigateur { taille, .. } => *taille,
            };
            return Ok(Metadata { type_: FileType { dossier: false }, taille, modifie: e.modifie });
        }
        if s.est_dossier(&p) {
            return Ok(Metadata { type_: FileType { dossier: true }, taille: 0, modifie: SystemTime::UNIX_EPOCH });
        }
        Err(absent(&p))
    }

    pub struct DirEntry {
        chemin: PathBuf,
        meta: Metadata,
    }

    impl DirEntry {
        pub fn path(&self) -> PathBuf {
            self.chemin.clone()
        }
        pub fn file_name(&self) -> OsString {
            self.chemin.file_name().unwrap_or_default().to_os_string()
        }
        pub fn file_type(&self) -> io::Result<FileType> {
            Ok(self.meta.type_)
        }
        pub fn metadata(&self) -> io::Result<Metadata> {
            Ok(self.meta.clone())
        }
    }

    pub struct ReadDir(std::vec::IntoIter<DirEntry>);

    impl Iterator for ReadDir {
        type Item = io::Result<DirEntry>;
        fn next(&mut self) -> Option<Self::Item> {
            self.0.next().map(Ok)
        }
    }

    /// Entrees directes du dossier `p`, dans l'ordre des noms.
    pub fn read_dir<P: AsRef<Path>>(p: P) -> io::Result<ReadDir> {
        let p = normaliser(p.as_ref());
        let enfants: Vec<PathBuf> = {
            let s = SYSTEME.lock().unwrap();
            if !s.est_dossier(&p) {
                return Err(absent(&p));
            }
            let direct = |c: &&PathBuf| c.parent() == Some(p.as_path());
            s.dossiers.iter().filter(direct).chain(s.fichiers.keys().filter(direct)).cloned().collect()
        };
        let mut entrees: Vec<DirEntry> = enfants.into_iter().filter_map(|c| metadata(&c).ok().map(|meta| DirEntry { chemin: c, meta })).collect();
        entrees.sort_by(|a, b| a.chemin.cmp(&b.chemin));
        Ok(ReadDir(entrees.into_iter()))
    }
}
