//! Trait commun de source de données monde (DEC-012) et types échangés entre
//! backends. TSK-1426 : sortis de `quest3d-bake` (qui garde le backend
//! `BakeDataSource`), pour que le chargement natif n'en dépende plus.
//!
//! Le périmètre du trait est volontairement limité aux **données monde
//! statiques streamées par tuile** : terrain (mesh + collider + layers de
//! textures) et placements MDDF/MODF. Les services DBC/icônes/son
//! (`icon_cache.rs`, `SoundEntries.dbc`) restent des consommateurs MPQ
//! partagés par les deux modes (décision actée dans TSK-313) et ne passent
//! PAS par ce trait.

use std::path::PathBuf;

use avian3d::prelude::Collider;
use bevy::prelude::Mesh;

use crate::placement::Placement;
use crate::terrain::LayerManifest;

/// Origine des données d'une tuile chargée -- pilote dans `tiles.rs` le choix
/// du bloc de spawn (matériau à layers baké vs matériau uni natif).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    Bake,
    Native,
}

/// Layers de textures bakées d'une tuile : manifest `layers_<tx>_<ty>.json`
/// et chemins des textures `atlas_`/`alpha_` (chargées par l'appelant via
/// l'`AssetServer` de Bevy).
pub struct GroundLayers {
    pub manifest: LayerManifest,
    pub atlas_path: PathBuf,
    pub alpha_path: PathBuf,
}

/// TSK-731 : une touffe d'herbe ou de végétation basse posée au sol par les
/// « ground effects » du client (`GroundEffectTexture`/`GroundEffectDoodad`).
/// Coordonnées de scène, donc directement utilisables comme `Transform`.
#[derive(Debug, Clone, PartialEq)]
pub struct GroundClutterInstance {
    /// Chemin `.m2` du modèle (`World\NoDXT\Detail\...`).
    pub model: String,
    pub position: [f32; 3],
    pub yaw: f32,
    pub scale: f32,
}

/// Données monde d'une tuile ADT produites par un backend [`WorldDataSource`].
///
/// `terrain_mesh` est `None` quand la source n'a pas de sol pour cette tuile
/// (tuile hors monde, fichier absent ou invalide) alors que des placements
/// peuvent quand même exister -- les deux cas existent dans le comportement
/// historique et sont préservés tels quels.
pub struct WorldTile {
    pub source: SourceKind,
    pub terrain_mesh: Option<Mesh>,
    /// Toujours `Some` côté backend natif (collider extrait de l'ADT) ;
    /// dérivé du mesh côté bake (`trimesh_from_mesh`, potentiellement `None`).
    pub terrain_collider: Option<Collider>,
    /// `Some` uniquement côté bake quand le manifest de layers existe.
    pub ground_layers: Option<GroundLayers>,
    /// `Some` uniquement côté natif MPQ (TSK-316) : pendant en mémoire de
    /// `ground_layers`, assemblé directement depuis MTEX/MCLY/MCAL au lieu
    /// de pointer vers des fichiers `atlas_`/`alpha_*.png` bakés.
    pub native_ground_layers: Option<crate::terrain::NativeGroundLayers>,
    pub placements: Vec<Placement>,
    /// TSK-731 : végétation du sol semée par couche de terrain (backend natif
    /// seulement ; vide côté bake, qui n'a pas les couches de terrain).
    pub ground_clutter: Vec<GroundClutterInstance>,
}

/// Point de bascule unique entre les pipelines de données monde (DEC-012).
///
/// Implémenté par `BakeDataSource` (fichiers JSON/PNG pré-calculés, crate
/// `quest3d-bake`) et par `MpqDataSource` (lecture native ADT/MPQ, côté client Quest3D
/// car il encapsule `adt_loader`, couplé à Bevy).
pub trait WorldDataSource {
    /// Nom court du backend, pour les logs ("bake" / "mpq").
    fn name(&self) -> &'static str;

    /// La source déclare-t-elle des données pour cette tuile ? Utilisé par le
    /// mode `auto` pour décider de la bascule (bake si présent, sinon natif).
    fn has_tile(&self, continent: &str, tx: i32, ty: i32) -> bool;

    /// Charge terrain + placements de la tuile. `None` = la source n'a rien
    /// pour cette tuile (l'appelant décide alors du fallback selon le mode).
    fn load_tile(&self, continent: &str, tx: i32, ty: i32, origin_x: f32, origin_y: f32) -> Option<WorldTile>;
}
