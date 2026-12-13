//! TSK-313 (DEC-012) : sélection au lancement de la source de données monde
//! (bake vs MPQ natif) -- point de bascule unique, global à la session.
//!
//! - CLI `--data-source bake|mpq|auto` (ou `--data-source=<v>`), qui prime sur
//! - la variable d'env `QUEST3D_DATA_SOURCE`, qui prime sur
//! - le défaut `auto` : comportement historique TSK-295 (bake si les fichiers
//!   de la tuile sont présents, sinon fallback MPQ natif **par tuile**).
//!
//! En mode forcé (`bake` / `mpq`), plus aucun mix tuile par tuile :
//! `bake` = 100 % fichiers pré-calculés, `mpq` = 100 % lecture native ADT
//! (archives `backup-*.MPQ` exclues du montage, recommandation annexe
//! TSK-311).
//!
//! Hors périmètre du switch (décision actée) : les services MPQ partagés
//! (`icon_cache.rs` -- DBC/BLP des icônes, `SoundEntries.dbc`), l'eau
//! (`water.rs` lit MH2O/MCLQ et MLIQ en natif depuis TSK-756, le JSON baké
//! n'est qu'un repli), la minimap et les entités réseau
//! (créatures GLB/M2 de `net_entities.rs`).

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::path::PathBuf;
use std::sync::Arc;

use bevy::prelude::*;
use quest3d_bake::BakeDataSource;
use quest3d_monde::{SourceKind, WorldDataSource, WorldTile};
use quest3d_mpq::MpqSet;

/// TSK-1308 : client moderne monte avec les tables 4.4 quand Cata est compile, sinon le socle CASC seul (pas de DBC
/// fabrique : en WotLK les DBC viennent des MPQ).
#[cfg(feature = "cata")]
use quest3d_donnees_cata as donnees_casc;
#[cfg(not(feature = "cata"))]
mod donnees_casc {
    pub fn ouvrir(d: &std::path::Path) -> std::io::Result<quest3d_mpq::MpqSet> {
        quest3d_donnees_modernes::ouvrir(d, None)
    }
    pub fn monter(set: &mut quest3d_mpq::MpqSet, d: &std::path::Path) -> std::io::Result<()> {
        quest3d_donnees_modernes::monter(set, d, None)
    }
}

/// Mode de source de données monde, fixé au lancement et constant pour toute
/// la session.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DataSource {
    /// Fichiers pré-calculés uniquement (JSON/GLB/PNG) -- aucun chargement
    /// monde MPQ (les services partagés DBC/icônes/son exceptés, loggués).
    Bake,
    /// Lecture native MPQ uniquement (sol ADT + placements MDDF/MODF +
    /// modèles M2/WMO natifs), `backup-*.MPQ` exclus du montage.
    Mpq,
    /// Comportement historique TSK-295 : bake si présent, sinon MPQ natif,
    /// décidé tuile par tuile.
    Auto,
    /// TSK-320 (DEC-015) : les DEUX pipelines tournent simultanément,
    /// affichés côte à côte (split-screen, `split_screen.rs`) -- mécanisme
    /// de comparaison différentielle rapatrié depuis le POC Quest3Debug
    /// (DEC-013/DEC-014). Terrain + placements spawnés DEUX fois par tuile
    /// (une fois par côté, `RenderLayers` exclusif), seul le côté bake
    /// porte un collider physique (décision DEC-013, non-régression : pas
    /// de double collision).
    Dual,
    /// TSK-337 (Axe B) : Streaming CDN distant (NGDP / TACT) via `quest3d-casc`.
    /// Télécharge et met en cache les assets à la volée directement depuis
    /// les serveurs de contenu de Blizzard sans nécessiter d'installation locale.
    Cdn,
}

impl DataSource {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "bake" => Some(Self::Bake),
            "mpq" => Some(Self::Mpq),
            "auto" => Some(Self::Auto),
            "dual" => Some(Self::Dual),
            "cdn" | "casc" | "casc-cdn" | "streaming" | "ngdp" => Some(Self::Cdn),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Bake => "bake",
            Self::Mpq => "mpq",
            Self::Auto => "auto",
            Self::Dual => "dual",
            Self::Cdn => "cdn",
        }
    }
}

/// Ressource session : mode retenu + backend bake (le backend MPQ est
/// reconstruit à la demande depuis le `MpqSet` partagé des caches modèles,
/// comme le faisait historiquement `stream_tiles_system`).
#[derive(Resource)]
pub struct WorldDataSources {
    pub mode: DataSource,
    /// Origine du choix ("CLI --data-source", "env QUEST3D_DATA_SOURCE",
    /// "défaut ..."), pour le log de démarrage.
    pub origin: String,
    pub bake: BakeDataSource,
}

/// Résultat de la résolution CLI/env du mode de source de données.
pub struct ResolvedDataSource {
    pub mode: DataSource,
    pub origin: String,
}

/// Résolution effective : CLI > env > défaut `auto`.
pub fn resolve_data_source() -> ResolvedDataSource {
    let cli = parse_cli_data_source(crate::arguments::args().skip(1));
    let env = quest3d_plateforme::env::var("QUEST3D_DATA_SOURCE").ok();
    resolve_from(cli.as_deref(), env.as_deref())
}

/// Extrait la valeur de `--data-source <v>` ou `--data-source=<v>`.
fn parse_cli_data_source(args: impl Iterator<Item = String>) -> Option<String> {
    let mut args = args.peekable();
    while let Some(arg) = args.next() {
        if arg == "--data-source" {
            return args.next();
        }
        if let Some(v) = arg.strip_prefix("--data-source=") {
            return Some(v.to_string());
        }
    }
    None
}

/// Extrait le produit CDN choisi (ex: `--cdn-product wow_classic`)
pub fn cdn_product() -> String {
    let mut args = crate::arguments::args().skip(1).peekable();
    while let Some(arg) = args.next() {
        if arg == "--cdn-product" {
            if let Some(val) = args.next() {
                return val;
            }
        }
        if let Some(v) = arg.strip_prefix("--cdn-product=") {
            return v.to_string();
        }
    }
    quest3d_plateforme::env::var("QUEST3D_CDN_PRODUCT").unwrap_or_else(|_| "wow_classic".to_string())
}

/// Extrait la région CDN choisie (ex: `--cdn-region eu`)
pub fn cdn_region() -> String {
    let mut args = crate::arguments::args().skip(1).peekable();
    while let Some(arg) = args.next() {
        if arg == "--cdn-region" {
            if let Some(val) = args.next() {
                return val;
            }
        }
        if let Some(v) = arg.strip_prefix("--cdn-region=") {
            return v.to_string();
        }
    }
    quest3d_plateforme::env::var("QUEST3D_CDN_REGION").unwrap_or_else(|_| "eu".to_string())
}

fn resolve_from(cli: Option<&str>, env: Option<&str>) -> ResolvedDataSource {
    for (value, origin) in [(cli, "CLI --data-source"), (env, "env QUEST3D_DATA_SOURCE")] {
        if let Some(v) = value {
            match DataSource::parse(v) {
                Some(mode) => {
                    return ResolvedDataSource {
                        mode,
                        origin: origin.to_string(),
                    }
                }
                None => eprintln!("[quest3d] valeur data-source inconnue : '{v}' (attendu : bake|mpq|auto) -- ignorée ({origin})"),
            }
        }
    }
    ResolvedDataSource {
        mode: DataSource::Mpq,
        origin: "défaut (MPQ 100% natif)".to_string(),
    }
}

/// TSK-319 (portage Quest3Debug, ex-TSK-009/DEC-013 -- décision utilisateur
/// explicite) : le bake (`womc-extract`) est généré par défaut depuis un
/// client DIFFérent ("Capybara WoW v1181", Turtle WoW 1.18.1 --
/// `quest-manager/backend/scripts/wow_mpq.py::default_data_dir`) de celui
/// historiquement monté ici ("Wotlk - 3", WotLK 3.3.5a). Pour comparer à
/// contenu égal tout en restant compatible avec WotLK (les deux formats
/// ADT/WMO/M2 restent lisibles -- stable entre vanilla et WotLK pour
/// ADT/WMO ; M2 v256/v264 déjà géré par `quest3d-mpq`, cf. TSK-053/TSK-056
/// côté `quest-manager`), la résolution du répertoire client est
/// centralisée ici et partagée par TOUS les points de montage MPQ natifs
/// (`world_source`, `wmo_loader`, `m2_loader`, `icon_cache`) au lieu de 4
/// listes de candidats dupliquées et potentiellement divergentes.
///
/// Priorité : `QUEST3D_MPQ_CLIENT` (override explicite, un seul chemin ;
/// aussi posé depuis `mpq_dir` de `connection.json`) > emplacements
/// d'installation standard.
pub fn mpq_client_candidates() -> Vec<PathBuf> {
    // TSK-1271 : separation stricte, en Cata aucun dossier WotLK n'est resolu (caches M2, WMO, icones, films...).
    if crate::mode_cata::actif() {
        return Vec::new();
    }
    if let Ok(v) = quest3d_plateforme::env::var("QUEST3D_MPQ_CLIENT") {
        return vec![PathBuf::from(v)];
    }
    // TSK-708 : aucun emplacement propre a une machine ; `connection.json`
    // (`mpq_dir`) pose `QUEST3D_MPQ_CLIENT` au demarrage (voir `main`).
    [
        "./Data",
        "/Applications/World of Warcraft/Data",
        "C:\\Program Files (x86)\\World of Warcraft\\Data",
    ]
    .into_iter()
    .map(PathBuf::from)
    .collect()
}

/// Résout le premier répertoire client existant parmi `mpq_client_candidates`.
pub fn resolve_mpq_client_dir() -> Option<PathBuf> {
    mpq_client_candidates()
        .into_iter()
        .find(|p| p.existe() && p.est_dossier())
}

/// Monte les archives MPQ du client WoW pour le pipeline monde.
/// `exclude_backups` : en mode `mpq` forcé, les `backup-*.MPQ` sont exclues
/// (TSK-313, recommandation annexe TSK-311).
///
/// Répertoires candidats partagés avec `wmo_loader` / `m2_loader` /
/// `icon_cache` via `mpq_client_candidates` (TSK-319/TSK-009).
/// TSK-969 : le dossier du pack de textures, `QUEST3D_TEXTURE_PACK` sinon `<racine>/Textures`.
pub fn dossier_du_pack_de_textures() -> std::path::PathBuf {
    quest3d_plateforme::env::var("QUEST3D_TEXTURE_PACK")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .map(std::path::PathBuf::from)
        .or_else(crate::pack_de_textures::dossier_memorise)
        .unwrap_or_else(|| crate::chemins::racine().join("Textures"))
}

/// TSK-1222 : place du CASC (`QUEST3D_CASC_MODE`) quand `QUEST3D_CASC_CLIENT` est defini.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModeCasc {
    /// Derriere les archives MPQ (defaut, TSK-982 : complement d'un client 3.3.5).
    Derriere,
    /// Devant : les fichiers du client CASC masquent ceux du client 3.3.5, qui sert de repli.
    Devant,
    /// Seul : aucune archive MPQ montee.
    Seul,
}

impl ModeCasc {
    pub fn depuis(valeur: Option<&str>) -> Self {
        match valeur.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
            Some("devant") => Self::Devant,
            Some("seul") => Self::Seul,
            _ => Self::Derriere,
        }
    }
}

/// TSK-1386 : un client Retail se monte avec ses tables (DB2 de 12.1.5), un client Cata avec les tables 4.4.
fn monter_le_casc(set: &mut MpqSet, casc: &std::path::Path, protocole: &str) -> std::io::Result<()> {
    #[cfg(feature = "retail")]
    if protocole == crate::connection::PROTOCOLE_RETAIL {
        return quest3d_donnees_retail::monter(set, casc);
    }
    let _ = protocole;
    donnees_casc::monter(set, casc)
}

pub fn open_world_mpq_set(exclude_backups: bool) -> Option<Arc<MpqSet>> {
    // TSK-982 : `QUEST3D_CASC_CLIENT` (dossier d'une installation 5.x+ avec `.build.info`).
    let mode_explicite = quest3d_plateforme::env::var("QUEST3D_CASC_MODE").ok();
    // TSK-1266 : en WotLK (protocole 3.3.5, sans mode CASC explicite), le dossier CASC est ignore.
    let protocole = crate::connection::ConnectionParams::default().protocole;
    let casc = quest3d_plateforme::env::var("QUEST3D_CASC_CLIENT")
        .ok()
        .filter(|v| !v.trim().is_empty() && crate::mode_cata::casc_utilise(&protocole, mode_explicite.as_deref()))
        .map(PathBuf::from);
    // TSK-1233 : un client 4.4.x detecte est monte seul, sauf `QUEST3D_CASC_MODE` explicite.
    // TSK-1271 : en Cata, le CASC est toujours seul (pas de mode mixte) ; `devant`/`derriere` restent pour WotLK + Forever.
    // TSK-1386 : en Retail, le CASC 12.x passe devant les MPQ WotLK (premiere tranche : interface WotLK derriere).
    let mode = if crate::mode_cata::actif() {
        ModeCasc::Seul
    } else if protocole == crate::connection::PROTOCOLE_RETAIL && mode_explicite.as_deref().is_none_or(|v| v.trim().is_empty()) {
        ModeCasc::Devant
    } else {
        crate::mode_cata::mode_casc(mode_explicite.as_deref(), casc.as_deref())
    };
    // TSK-1222 : sans dossier MPQ (ou en mode `seul`), le CASC est monte seul.
    let main_dir = if casc.is_some() && mode == ModeCasc::Seul { None } else { resolve_mpq_client_dir() };
    if main_dir.is_none() && casc.is_none() {
        return None;
    }

    let mut result = match &main_dir {
        Some(main_dir) => {
            let mut extra_dirs = Vec::new();
            for loc in &["enUS", "frFR", "deDE", "esES", "ruRU"] {
                let loc_dir = main_dir.join(loc);
                if loc_dir.existe() && loc_dir.est_dossier() {
                    extra_dirs.push(loc_dir);
                }
            }
            if exclude_backups {
                MpqSet::open_without_backups(main_dir, &extra_dirs)
            } else {
                MpqSet::open(main_dir, &extra_dirs)
            }
        }
        None => Err(std::io::Error::new(std::io::ErrorKind::NotFound, "pas d'archive MPQ (CASC seul)")),
    };
    if let Some(casc) = &casc {
        result = match result {
            // TSK-1266 : un CASC illisible (mauvais dossier) ne fait plus perdre les archives MPQ : sans elles,
            // l'interface (icones, cadres, sacs, chat) restait vide alors que le monde s'affichait.
            Ok(mut set) => match monter_le_casc(&mut set, casc, &protocole) {
                Ok(()) => {
                    println!("[quest3d] world_source: installation CASC locale montee ({mode:?}) : {}", casc.display());
                    Ok(if mode == ModeCasc::Devant { set.casc_devant() } else { set })
                }
                Err(e) => {
                    eprintln!("[quest3d] world_source: CASC local ignore, archives MPQ seules : {e}");
                    Ok(set)
                }
            },
            Err(_) => donnees_casc::ouvrir(casc).inspect_err(|e| eprintln!("[quest3d] world_source: CASC local {} : {e}", casc.display())),
        };
    }
    match result {
        Ok(mpq) => {
            println!(
                "[quest3d] world_source: {} archives MPQ montées (backup-*.MPQ exclues : {exclude_backups})",
                mpq.archive_count()
            );
            // TSK-969 : pack de textures (`QUEST3D_TEXTURE_PACK`, sinon `<racine>/Textures`).
            let pack = dossier_du_pack_de_textures();
            let mpq = mpq.avec_remplacements(&pack);
            if mpq.nombre_de_remplacements() > 0 {
                println!("[textures] {} remplacements depuis {}", mpq.nombre_de_remplacements(), pack.display());
            }
            Some(Arc::new(mpq))
        }
        Err(e) => {
            eprintln!("[quest3d] world_source: échec d'ouverture du MpqSet : {e}");
            None
        }
    }
}

/// Backend « mpq » : lecture native des tuiles ADT via `adt_loader`
/// (TSK-249/TSK-312).
///
/// Vit dans le crate principal (et non dans un `quest3d-world-mpq` dédié) par
/// choix de simplicité, conformément à l'amendement WASM de DEC-012 :
/// `quest3d-mpq` reste le parseur portable ; `adt_loader`/`m2_loader`/
/// `wmo_loader` produisent directement des `Mesh`/`Collider` Bevy/Avian et ne
/// sont réutilisés par personne d'autre -- les déplacer dans un crate dédié
/// n'ajouterait qu'une frontière sans consommateur.
pub struct MpqDataSource {
    mpq_set: Arc<MpqSet>,
}

impl MpqDataSource {
    pub fn new(mpq_set: Arc<MpqSet>) -> Self {
        Self { mpq_set }
    }

    /// Variantes de chemin ADT historiques (séparateurs/casse), identiques à
    /// celles d'`adt_loader::load_adt_tile_from_set`.
    ///
    /// `tx`/`ty` doivent être dans l'ordre du nom de fichier réel Blizzard
    /// (`Continent_{depuis_wy}_{depuis_wx}.adt`), pas l'ordre interne
    /// `world_to_tile` -- les appelants doivent inverser les deux composantes
    /// avant d'appeler cette fonction (cf. `has_tile`/`load_tile` ci-dessous).
    fn adt_filenames(continent: &str, tx: u32, ty: u32) -> [String; 4] {
        let continent = crate::adt_loader::nom_wdt_mpq(continent);
        [
            format!(r"World\Maps\{continent}\{continent}_{tx}_{ty}.adt"),
            format!("World/Maps/{continent}/{continent}_{tx}_{ty}.adt"),
            format!(r"world\maps\{continent}\{continent}_{tx}_{ty}.adt"),
            format!("world/maps/{continent}/{continent}_{tx}_{ty}.adt"),
        ]
    }
}

impl MpqDataSource {
    /// Terrain, placements ET eau du terrain (MH2O) de la tuile, en une seule lecture et un seul
    /// parse de l'ADT -- `load_tile` puis une relecture pour l'eau lisaient le fichier deux fois
    /// et le parsaient trois fois. L'eau est `None` si l'ADT n'a pas de MH2O lisible.
    #[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
    pub fn load_tile_et_eau(
        &self,
        continent: &str,
        tx: i32,
        ty: i32,
        origin_x: f32,
        origin_y: f32,
        grossier: bool,
    ) -> Option<(WorldTile, Option<(Vec<crate::water::WaterSurface>, Vec<crate::water::WaterBox>)>)> {
        // Même inversion que `has_tile` : le fichier est `<continent>_<ty>_<tx>.adt`.
        let Some(adt_bytes) = crate::adt_loader::read_adt_bytes(&self.mpq_set, continent, ty as u32, tx as u32) else {
            // TSK-823 : carte d'instance a WMO global (pas d'ADT) : tuile sans terrain portant le donjon, sans eau d'ADT.
            return crate::wdt_instance::tuile_de_wmo_global(&self.mpq_set, crate::adt_loader::nom_wdt_mpq(continent))
                .map(|t| (t, Some((Vec::new(), Vec::new()))));
        };
        let (data, adt) = crate::adt_loader::load_adt_tile_from_bytes(
            &self.mpq_set,
            &adt_bytes,
            continent,
            ty as u32,
            tx as u32,
            origin_x,
            origin_y,
            grossier,
        )?;
        let eau = crate::water::load_water_surfaces_from_adt_tile(&adt_bytes, Some(&adt), tx, ty, origin_x, origin_y);
        Some((Self::tuile_depuis(data, tx, ty), eau))
    }

    fn tuile_depuis(data: crate::adt_loader::AdtLoadedData, tx: i32, ty: i32) -> WorldTile {
        info!("tile ({tx}, {ty}): chargée nativement depuis l'archive MPQ (.adt)");

        // Alimentation directe des placements d'objets (MDDF / MODF)
        let mut placements = Vec::with_capacity(data.mddf_placements.len() + data.modf_placements.len());
        for mddf in &data.mddf_placements {
            placements.push(mddf.to_placement());
        }
        for modf in &data.modf_placements {
            placements.push(modf.to_placement());
        }

        WorldTile {
            source: SourceKind::Native,
            terrain_mesh: Some(data.terrain_mesh),
            terrain_collider: data.terrain_collider,
            ground_layers: None,
            native_ground_layers: data.ground_layers,
            placements,
            ground_clutter: data.ground_clutter,
        }
    }
}

impl WorldDataSource for MpqDataSource {
    fn name(&self) -> &'static str {
        "mpq"
    }

    fn has_tile(&self, continent: &str, tx: i32, ty: i32) -> bool {
        // Inversion tx/ty : le nom de fichier ADT réel de Blizzard place la
        // composante dérivée de wy en premier, celle dérivée de wx en second
        // -- inverse de la convention interne `world_to_tile`/
        // `tile_center_world` utilisée pour `tx`/`ty` ici.
        Self::adt_filenames(continent, ty as u32, tx as u32)
            .iter()
            .any(|f| self.mpq_set.has_file(f))
    }

    fn load_tile(&self, continent: &str, tx: i32, ty: i32, origin_x: f32, origin_y: f32) -> Option<WorldTile> {
        // Même inversion que `has_tile` ci-dessus, appliquée à la résolution
        // du fichier réel dans `load_adt_tile_from_set` (qui ré-inverse en
        // interne pour le positionnement du mesh, cohérent avec `origin_x`/
        // `origin_y` calculés en convention `world_to_tile`).
        let Some(data) =
            crate::adt_loader::load_adt_tile_from_set(&self.mpq_set, continent, ty as u32, tx as u32, origin_x, origin_y)
        else {
            // TSK-823 : meme repli que `load_tile_et_eau` (carte a WMO global).
            return crate::wdt_instance::tuile_de_wmo_global(&self.mpq_set, crate::adt_loader::nom_wdt_mpq(continent));
        };
        Some(Self::tuile_depuis(data, tx, ty))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_data_source() {
        assert_eq!(DataSource::parse("bake"), Some(DataSource::Bake));
        assert_eq!(DataSource::parse("MPQ"), Some(DataSource::Mpq));
        assert_eq!(DataSource::parse(" auto "), Some(DataSource::Auto));
        assert_eq!(DataSource::parse("native"), None);
        assert_eq!(DataSource::parse(""), None);
    }

    #[test]
    fn test_parse_cli_data_source() {
        let args = vec!["--data-source".to_string(), "mpq".to_string()];
        assert_eq!(parse_cli_data_source(args.into_iter()), Some("mpq".to_string()));

        let args = vec!["--data-source=bake".to_string()];
        assert_eq!(parse_cli_data_source(args.into_iter()), Some("bake".to_string()));

        let args = vec!["--other-flag".to_string()];
        assert_eq!(parse_cli_data_source(args.into_iter()), None);

        // Flag sans valeur -> None (tombe sur l'env/défaut plutôt que de paniquer).
        let args = vec!["--data-source".to_string()];
        assert_eq!(parse_cli_data_source(args.into_iter()), None);
    }

    #[test]
    fn test_resolve_priority() {
        // Le CLI prime sur l'env.
        let r = resolve_from(Some("mpq"), Some("bake"));
        assert_eq!(r.mode, DataSource::Mpq);
        assert_eq!(r.origin, "CLI --data-source");

        // L'env prime sur le défaut.
        let r = resolve_from(None, Some("bake"));
        assert_eq!(r.mode, DataSource::Bake);
        assert_eq!(r.origin, "env QUEST3D_DATA_SOURCE");

        // Défaut : MPQ natif (TSK-341, mode natif prioritaire).
        let r = resolve_from(None, None);
        assert_eq!(r.mode, DataSource::Mpq);
        assert_eq!(r.origin, "défaut (MPQ 100% natif)");

        // CLI invalide -> on tombe sur l'env.
        let r = resolve_from(Some("nimportequoi"), Some("mpq"));
        assert_eq!(r.mode, DataSource::Mpq);
    }
}

#[cfg(test)]
mod tests_tsk1222 {
    use super::ModeCasc;

    /// TSK-1266 : profil du lanceur de l'utilisateur (WotLK + `QUEST3D_CASC_CLIENT` sur un dossier sans
    /// `.build.info`) : les archives MPQ restent montees et l'interface trouve ses textures. Avant : `None`.
    #[test]
    fn un_casc_illisible_ne_fait_pas_perdre_les_mpq() {
        if std::env::var("QUEST3D_MPQ_CLIENT").is_err() {
            return;
        }
        let tmp = std::env::temp_dir().join(format!("quest3d-casc-faux-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        // SAFETY : test seul a lire ces variables. Mode explicite : le CASC est tente (sinon, en WotLK, ignore).
        unsafe {
            std::env::set_var("QUEST3D_CASC_CLIENT", &tmp);
            std::env::set_var("QUEST3D_CASC_MODE", "derriere");
        }
        let set = super::open_world_mpq_set(true);
        unsafe {
            std::env::remove_var("QUEST3D_CASC_CLIENT");
            std::env::remove_var("QUEST3D_CASC_MODE");
        }
        let set = set.expect("archives MPQ perdues");
        assert!(set.archive_count() > 0 && !set.a_un_casc());
        assert!(set.read(r"Interface\Glues\Common\Glues-WoW-WotLKLogo.blp").is_some(), "texture d'interface");
        // Meme test (variables partagees) : WotLK impose et vrai client Cata, sans mode explicite -> CASC ignore.
        if let Ok(cata) = std::env::var("QUEST3D_CASC_CLIENT_TEST") {
            unsafe {
                std::env::set_var("QUEST3D_PROTOCOLE", "3.3.5");
                std::env::set_var("QUEST3D_CASC_CLIENT", &cata);
            }
            let set = super::open_world_mpq_set(true);
            unsafe {
                std::env::remove_var("QUEST3D_PROTOCOLE");
                std::env::remove_var("QUEST3D_CASC_CLIENT");
            }
            let set = set.expect("archives MPQ");
            assert!(set.archive_count() > 0 && !set.a_un_casc(), "WotLK : le CASC ne doit pas etre monte");
            println!("WotLK + vrai client Cata : {} archives, CASC monte : {}", set.archive_count(), set.a_un_casc());
        }
    }

    /// TSK-1271 : en Cata (`QUEST3D_PROTOCOLE=4.4.2` pose avant le lancement, test lance seul), aucun dossier WotLK
    /// n'est resolu meme si `QUEST3D_MPQ_CLIENT` en designe un, et le jeu de fichiers n'a que le CASC.
    /// `QUEST3D_PROTOCOLE=4.4.2 QUEST3D_MPQ_CLIENT=<wotlk> QUEST3D_CASC_CLIENT=<cata> cargo test --bin quest3d tsk1271 -- --test-threads=1`
    #[test]
    fn tsk1271_en_cata_aucun_fichier_wotlk() {
        if std::env::var("QUEST3D_PROTOCOLE").as_deref() != Ok("4.4.2") {
            return;
        }
        assert!(crate::mode_cata::actif());
        assert!(std::env::var("QUEST3D_MPQ_CLIENT").is_ok(), "le test doit fournir un client WotLK a ignorer");
        assert!(super::resolve_mpq_client_dir().is_none(), "dossier WotLK resolu en Cata");
        if std::env::var("QUEST3D_CASC_CLIENT").is_ok() {
            let set = super::open_world_mpq_set(true).expect("CASC");
            println!("Cata : {} archives MPQ, CASC {}", set.archive_count(), set.a_un_casc());
            assert_eq!((set.archive_count(), set.a_un_casc()), (0, true));
        }
    }

    #[test]
    fn le_mode_casc_se_lit_et_vaut_derriere_par_defaut() {
        assert_eq!(ModeCasc::depuis(None), ModeCasc::Derriere);
        assert_eq!(ModeCasc::depuis(Some("")), ModeCasc::Derriere);
        assert_eq!(ModeCasc::depuis(Some(" Devant ")), ModeCasc::Devant);
        assert_eq!(ModeCasc::depuis(Some("seul")), ModeCasc::Seul);
        assert_eq!(ModeCasc::depuis(Some("n'importe")), ModeCasc::Derriere);
    }
}
