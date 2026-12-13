//! TSK-1202 : source d'assets `file://` du navigateur. Sur le bureau, `file://` lit le disque
//! (`FileAssetReader`) ; dans le navigateur, elle lit le systeme de fichiers de `quest3d_plateforme`
//! (polices compilees au lancement, fichiers du dossier `Data` choisi par le joueur).

use std::path::Path;

use bevy::asset::io::{AssetReader, AssetReaderError, PathStream, Reader, VecReader};

pub struct LecteurDuNavigateur;

impl AssetReader for LecteurDuNavigateur {
    async fn read<'a>(&'a self, path: &'a Path) -> Result<impl Reader + 'a, AssetReaderError> {
        quest3d_plateforme::fs::read(Path::new("/").join(path)).map(VecReader::new).map_err(|_| AssetReaderError::NotFound(path.to_path_buf()))
    }

    async fn read_meta<'a>(&'a self, path: &'a Path) -> Result<impl Reader + 'a, AssetReaderError> {
        Err::<VecReader, _>(AssetReaderError::NotFound(path.to_path_buf()))
    }

    async fn read_directory<'a>(&'a self, path: &'a Path) -> Result<Box<PathStream>, AssetReaderError> {
        Err(AssetReaderError::NotFound(path.to_path_buf()))
    }

    async fn is_directory<'a>(&'a self, path: &'a Path) -> Result<bool, AssetReaderError> {
        Ok(quest3d_plateforme::fs::metadata(Path::new("/").join(path)).is_ok_and(|m| m.is_dir()))
    }
}
