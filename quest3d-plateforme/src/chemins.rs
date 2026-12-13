//! Chemins du systeme de fichiers du navigateur : absolus, sans `.` ni `..`, separateur `/`.

use std::path::{Component, Path, PathBuf};

/// Forme canonique d'un chemin : relatif a la racine `/`, `.` et `..` resolus, `\` lu comme `/`.
pub fn normaliser(p: &Path) -> PathBuf {
    let texte = p.to_string_lossy().replace('\\', "/");
    let mut parties: Vec<String> = Vec::new();
    for c in Path::new(&texte).components() {
        match c {
            Component::Normal(n) => parties.push(n.to_string_lossy().into_owned()),
            Component::ParentDir => {
                parties.pop();
            }
            _ => {}
        }
    }
    PathBuf::from(format!("/{}", parties.join("/")))
}

/// Dossiers parents de `p` (sans `/`), du plus proche au plus lointain.
pub fn parents(p: &Path) -> impl Iterator<Item = &Path> {
    p.ancestors().skip(1).filter(|a| a.as_os_str() != "/" && !a.as_os_str().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_chemins_se_normalisent() {
        assert_eq!(normaliser(Path::new("Data/enUS/../patch.MPQ")), PathBuf::from("/Data/patch.MPQ"));
        assert_eq!(normaliser(Path::new("/web/./Data//common.MPQ")), PathBuf::from("/web/Data/common.MPQ"));
        assert_eq!(normaliser(Path::new("Interface\\FrameXML\\UIParent.lua")), PathBuf::from("/Interface/FrameXML/UIParent.lua"));
        assert_eq!(normaliser(Path::new("")), PathBuf::from("/"));
        let p = PathBuf::from("/a/b/c.txt");
        assert_eq!(parents(&p).collect::<Vec<_>>(), vec![Path::new("/a/b"), Path::new("/a")]);
    }
}
