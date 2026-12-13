//! DEC-027: select a complete dataset, never files from different profiles.
#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::{collections::HashMap, path::{Component, Path, PathBuf}};
use quest3d_plateforme::time::Instant;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use crate::hanabi_from_m2::{
    SpellVfxCatalogData, SpellVfxFullTable, M2ModelGeometryData,
    build_spell_vfx_catalog_from_parts, parse_vfx_texture_pack,
};

#[derive(Debug, Deserialize)]
struct FileEntry { path: String, size: u64, sha256: String }

#[derive(Debug, Deserialize)]
struct Manifest {
    schema_version: u32,
    profile: String,
    source: String,
    generation: String,
    compatible_with: Vec<String>,
    #[serde(default)]
    capabilities: Vec<String>,
    files: HashMap<String, FileEntry>,
}

impl Manifest {
    /// Un pack est pleinement conforme au runtime moderne s'il ne s'agit pas d'un import legacy
    /// et s'il fournit les métadonnées requises par le moteur (material_flags, key_times).
    pub fn is_fully_compliant(&self) -> bool {
        if self.capabilities.iter().any(|c| c == "legacy-import") {
            return false;
        }
        self.capabilities.iter().any(|c| c == "m2-material-flags")
            && self.capabilities.iter().any(|c| c == "key-times")
    }
}

pub struct VfxDataset {
    pub profile: String,
    pub generation: String,
    pub table: SpellVfxFullTable,
    pub geometry: HashMap<String, M2ModelGeometryData>,
    pub textures: HashMap<String, Vec<u8>>,
    pub capabilities: Vec<String>,
    pub is_compliant: bool,
}

/// TSK-570 : chronomètre une phase du chargement et la journalise. Le chargement
/// se fait sur un fil de fond et ne rend la main qu'à la toute fin ; sans ces
/// jalons, une phase trop lente est indiscernable d'un blocage, ce qui est
/// exactement ce qui avait fait conclure à tort à l'absence de VFX.
fn timed<T>(label: &str, f: impl FnOnce() -> T) -> T {
    let started = Instant::now();
    let out = f();
    bevy::log::info!("VFX chargement: {label} en {:.1}s", started.elapsed().as_secs_f32());
    out
}

fn read_file(root: &Path, entry: &FileEntry, generation: &str, verify: bool) -> Result<Vec<u8>, String> {
    let path = Path::new(&entry.path);
    if !path.components().all(|c| matches!(c, Component::Normal(_)))
        || !path.starts_with(Path::new("generations").join(generation)) {
        return Err(format!("file outside generation: {}", entry.path));
    }
    let bytes = quest3d_plateforme::fs::read(root.join(path)).map_err(|e| format!("{}: {e}", entry.path))?;
    if bytes.len() as u64 != entry.size {
        return Err(format!("integrity mismatch: {}", entry.path));
    }
    // La taille est vérifiée à chaque lecture ; l'empreinte seulement quand la
    // génération n'a pas encore été attestée -- cf. `integrity_marker`.
    if verify {
        let digest = timed(&format!("empreinte {} ({} Mo)", entry.path, bytes.len() / 1_048_576),
            || format!("{:x}", Sha256::digest(&bytes)));
        if digest != entry.sha256 {
            return Err(format!("integrity mismatch: {}", entry.path));
        }
    }
    Ok(bytes)
}

/// TSK-570 : témoin d'intégrité d'une génération.
///
/// Vérifier les empreintes SHA-256 coûtait 16,9s des 21,4s de chargement du
/// profil `ascension` (350 Mo à hacher, en build debug), soit l'essentiel du
/// temps pendant lequel les sorts n'ont aucun effet visuel. Or une génération
/// est immuable par construction : son nom *est* un condensat, et le producteur
/// n'écrit jamais dans une génération existante. Le contrôle protège donc contre
/// une copie corrompue ou tronquée, pas contre une modification légitime -- il
/// suffit de le passer une fois.
///
/// Ce témoin n'est écrit qu'après vérification complète des trois fichiers, et
/// porte les tailles attestées : un fichier remplacé par un autre de taille
/// différente est toujours rejeté, la taille restant contrôlée à chaque lecture.
/// Un remplacement de même taille échapperait au contrôle après attestation ;
/// c'est le prix assumé ici, ces fichiers étant des données locales et non une
/// frontière de sécurité. Supprimer le témoin force une revérification complète.
fn integrity_marker(root: &Path, generation: &str) -> PathBuf {
    root.join("generations").join(generation).join(".integrity-ok")
}

#[allow(clippy::too_many_arguments)] // TSK-1417 : signature conservee, la regrouper serait un refactor hors perimetre
fn parse_dataset(profile: String, generation: String, expected_source: &str,
                 table: &[u8], geometry: &[u8], textures: &[u8],
                 capabilities: Vec<String>, is_compliant: bool) -> Result<VfxDataset, String> {
    let table: SpellVfxFullTable = timed(&format!("table {profile}"),
        || serde_json::from_slice(table)).map_err(|e| format!("catalogue: {e}"))?;
    if table.manifest.source != expected_source || table.manifest.schema_version != 2 || table.spells.is_empty() {
        return Err("catalogue source/schema/coverage mismatch".into());
    }
    let geometry: HashMap<String, M2ModelGeometryData> = timed(&format!("géométrie {profile}"),
        || serde_json::from_slice(geometry)).map_err(|e| format!("geometry: {e}"))?;
    if geometry.is_empty() { return Err("empty geometry".into()); }
    let textures = timed(&format!("textures {profile}"), || parse_vfx_texture_pack(textures))?;
    if textures.is_empty() { return Err("empty texture pack".into()); }

    let mut actual_compliant = is_compliant;
    if actual_compliant && capabilities.iter().any(|c| c == "m2-material-flags") {
        let has_flags = geometry.values().any(|m| m.submeshes.iter().any(|sm| sm.material_flags.is_some()));
        if !has_flags {
            actual_compliant = false;
        }
    }
    if actual_compliant && capabilities.iter().any(|c| c == "key-times") {
        let has_times = table.models.values().any(|m| {
            m.particle_emitters.iter().any(|pe| !pe.color_times.is_empty() || !pe.alpha_times.is_empty() || !pe.scale_times.is_empty())
                || m.ribbon_emitters.iter().any(|re| !re.color_times.is_empty() || !re.alpha_times.is_empty())
        });
        if !has_times {
            actual_compliant = false;
        }
    }

    Ok(VfxDataset { profile, generation, table, geometry, textures, capabilities, is_compliant: actual_compliant })
}

/// Reads one manifest snapshot, then its immutable files. Does not consult client MPQs.
fn load_profile(root: &Path, profile: &str, compatible: &str) -> Result<VfxDataset, String> {
    // New extension profiles require validated adapters, not just matching filenames.
    let source = match profile {
        "ascension" => "ascension",
        "wotlk-hd" => "wotlk",
        _ => return Err(format!("unsupported VFX profile: {profile}")),
    };
    let root = root.join(profile);
    let manifest: Manifest = serde_json::from_slice(&quest3d_plateforme::fs::read(root.join("manifest.json"))
        .map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    if manifest.schema_version != 1 || manifest.profile != profile || manifest.source != source
        || compatible != "wotlk-3.3.5a" || !manifest.compatible_with.iter().any(|c| c == compatible)
        || manifest.generation.is_empty() || !manifest.generation.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("incompatible manifest for {profile}/{compatible}"));
    }
    let marker = integrity_marker(&root, &manifest.generation);
    let attested = quest3d_plateforme::fs::read_to_string(&marker).ok()
        .is_some_and(|body| body.trim() == expected_marker_body(&manifest));
    if attested {
        bevy::log::info!("VFX chargement: génération {profile} déjà attestée, empreintes non recalculées");
    }
    let read = |role: &str| -> Result<Vec<u8>, String> {
        read_file(&root, manifest.files.get(role).ok_or_else(|| format!("missing role: {role}"))?,
                  &manifest.generation, !attested)
    };
    let is_compliant = manifest.is_fully_compliant();
    let capabilities = manifest.capabilities.clone();
    // Each data file is read once. Hash verification and decoding use the in-memory buffer.
    let dataset = parse_dataset(profile.into(), manifest.generation.clone(), source,
                  &read("table")?, &read("geometry")?, &read("textures")?,
                  capabilities, is_compliant)?;
    // Attester seulement maintenant : les trois fichiers ont passé l'empreinte
    // *et* se sont révélés lisibles. Un échec d'écriture du témoin n'est pas une
    // erreur de chargement -- on repaiera la vérification au prochain lancement.
    if !attested {
        if let Err(e) = quest3d_plateforme::fs::write(&marker, expected_marker_body(&manifest)) {
            bevy::log::warn!("VFX: témoin d'intégrité non écrit ({e}) -- les empreintes seront recalculées");
        }
    }
    Ok(dataset)
}

/// Contenu attendu du témoin : la génération et la taille attestée de chaque
/// fichier, triées pour être reproductibles. Un manifeste modifié ne reconnaît
/// donc pas un témoin écrit pour l'ancien.
fn expected_marker_body(manifest: &Manifest) -> String {
    let mut roles: Vec<_> = manifest.files.iter().map(|(r, e)| format!("{r}:{}", e.size)).collect();
    roles.sort();
    format!("{} {}", manifest.generation, roles.join(" "))
}

/// Auto prefers a usable compliant Ascension dataset, falling back to WotLK HD if Ascension is legacy/incomplete.
/// Explicit choices are strict and never switch to a different extension/profile.
pub fn select_vfx_dataset(root: &Path, requested: &str, compatible: &str) -> Result<VfxDataset, String> {
    if requested == "auto" {
        // TSK-713 : les données du client HD d'abord (cible 3.3.5a, StateKit
        // lu, cf. TSK-707) ; Ascension ne sert plus que de repli. Un profil
        // conforme l'emporte sur un profil dégradé ; le suivant n'est lu que
        // si le précédent ne suffit pas (TSK-570).
        const ORDRE: [&str; 2] = ["wotlk-hd", "ascension"];
        let mut degrade: Option<VfxDataset> = None;
        let mut erreurs = Vec::new();
        for profil in ORDRE {
            match load_profile(root, profil, compatible) {
                Ok(data) if data.is_compliant => {
                    if profil != ORDRE[0] {
                        bevy::log::warn!("VFX auto : repli sur '{profil}' ({})", erreurs.join("; "));
                    }
                    bevy::log::info!(
                        "VFX dataset={profil} (auto, compliant) generation={} spells={} geometry_models={} textures={}",
                        data.generation, data.table.spells.len(), data.geometry.len(), data.textures.len()
                    );
                    return Ok(data);
                }
                Ok(data) => {
                    erreurs.push(format!("{profil}: dégradé {:?}", data.capabilities));
                    degrade.get_or_insert(data);
                }
                Err(e) => erreurs.push(format!("{profil}: {e}")),
            }
        }
        match degrade {
            Some(data) => {
                bevy::log::warn!("VFX auto : mode DÉGRADÉ avec '{}' ({})", data.profile, erreurs.join("; "));
                Ok(data)
            }
            None => Err(format!("no usable VFX dataset ({})", erreurs.join("; "))),
        }
    } else {
        let data = load_profile(root, requested, compatible)?;
        if !data.is_compliant {
            bevy::log::warn!(
                "VFX explicit dataset '{requested}' loaded in DEGRADED mode (capabilities: {:?})",
                data.capabilities
            );
        } else {
            bevy::log::info!(
                "VFX dataset={} (explicit, compliant) generation={} spells={} geometry_models={} textures={}",
                data.profile, data.generation, data.table.spells.len(), data.geometry.len(), data.textures.len()
            );
        }
        Ok(data)
    }
}

/// Jeu d'effets produit en memoire : table, geometrie, paquet de textures et capacites.
pub type JeuEnMemoire = (Vec<u8>, Vec<u8>, Vec<u8>, Vec<String>);

/// TSK-1188 C03 : producteur du jeu d'effets depuis les MPQ du client, en memoire, pose par le client
/// au demarrage. Il passe avant tout dossier `assets/vfx` : rien d'extrait n'est lu sur disque.
pub static PRODUCTEUR_EN_MEMOIRE: std::sync::OnceLock<Box<dyn Fn() -> Result<JeuEnMemoire, String> + Send + Sync>> = std::sync::OnceLock::new();

/// Lit un jeu produit en memoire (profil wotlk-hd).
pub fn dataset_en_memoire(jeu: JeuEnMemoire) -> Result<VfxDataset, String> {
    let (table, geometrie, textures, capacites) = jeu;
    parse_dataset("wotlk-hd".into(), "memoire".into(), "wotlk", &table, &geometrie, &textures, capacites, true)
}

/// Common entry point for the game and preview. Runs in the game's background task.
pub fn load_configured_vfx_catalog_data() -> SpellVfxCatalogData {
    if let Some(produire) = PRODUCTEUR_EN_MEMOIRE.get() {
        match produire().and_then(dataset_en_memoire) {
            Ok(data) => {
                bevy::log::info!(
                    "VFX dataset=wotlk-hd (MPQ du client, en memoire) spells={} geometry_models={} textures={} compliant={}",
                    data.table.spells.len(), data.geometry.len(), data.textures.len(), data.is_compliant
                );
                return timed("décodage des textures et construction des effets",
                    || build_spell_vfx_catalog_from_parts(data.table, Ok(data.geometry), data.textures));
            }
            Err(e) => bevy::log::warn!("VFX en memoire impossible ({e}) : repli sur assets/vfx"),
        }
    }
    let root = PathBuf::from(quest3d_plateforme::env::var("VFX_ASSET_ROOT").unwrap_or_else(|_| "assets/vfx".into()));
    let requested = quest3d_plateforme::env::var("VFX_PROFILE").unwrap_or_else(|_| "auto".into());
    let compatible = quest3d_plateforme::env::var("VFX_SERVER_PROFILE").unwrap_or_else(|_| "wotlk-3.3.5a".into());
    let overrides: Vec<Option<String>> = ["VFX_SPELL_TABLE", "VFX_SPELL_GEOMETRY_TABLE", "VFX_TEXTURES_PACK"]
        .iter().map(|name| quest3d_plateforme::env::var(name).ok()).collect();
    let result = if overrides.iter().any(Option::is_some) {
        // Legacy debugging controls must specify the entire set, never mix an override
        // with files selected from another profile. New deployments should use VFX_PROFILE.
        (|| {
            if !overrides.iter().all(Option::is_some) || requested != "auto" || compatible != "wotlk-3.3.5a" {
                return Err("explicit VFX paths require all three files, VFX_PROFILE=auto and a WotLK server profile".into());
            }
            let read = |i: usize| quest3d_plateforme::fs::read(overrides[i].as_ref().unwrap()).map_err(|e| e.to_string());
            let table_bytes = read(0)?;
            let table: SpellVfxFullTable = serde_json::from_slice(&table_bytes).map_err(|e| e.to_string())?;
            if !matches!(table.manifest.source.as_str(), "ascension" | "wotlk") {
                return Err("unsupported source in explicit VFX paths".into());
            }
            bevy::log::warn!("Explicit VFX file override: provenance of geometry/textures is caller responsibility");
            parse_dataset("explicit".into(), "legacy".into(), &table.manifest.source,
                          &table_bytes, &read(1)?, &read(2)?,
                          vec!["explicit-override".into()], false)
        })()
    } else {
        select_vfx_dataset(&root, &requested, &compatible)
    };
    match result {
        Ok(data) => timed("décodage des textures et construction des effets",
            || build_spell_vfx_catalog_from_parts(data.table, Ok(data.geometry), data.textures)),
        Err(e) => {
            bevy::log::warn!("No usable VFX dataset: {e}. Using procedural effects; generate/import a profile with wow_vfx_profiles.py.");
            SpellVfxCatalogData::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    struct Root(PathBuf);
    impl Root {
        fn new() -> Self {
            let path = quest3d_plateforme::env::temp_dir().join(format!("quest-vfx-datasets-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
            quest3d_plateforme::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn dataset(&self, name: &str, source: &str) {
            let folder = self.0.join(name).join("generations/abc");
            quest3d_plateforme::fs::create_dir_all(&folder).unwrap();
            let table = serde_json::json!({"manifest":{"source":source,"schema_version":2},
                "spells":{"8921":{"name":"Moonfire","school_mask":64,"precast":[],"cast":[],"impact":[]}},
                "models":{"model":{"particle_emitters":[{"color_times":[0,100]}],"ribbon_emitters":[]}}});
            let mut png = std::io::Cursor::new(Vec::new());
            image::RgbaImage::new(1, 1).write_to(&mut png, image::ImageFormat::Png).unwrap();
            let mut pack = Vec::new();
            for bytes in [b"test.png".as_slice(), png.get_ref().as_slice()] {
                pack.extend((bytes.len() as u32).to_le_bytes());
                pack.extend(bytes);
            }
            let mut entries = serde_json::Map::new();
            for (role, bytes) in [("table", serde_json::to_vec(&table).unwrap()),
                                   ("geometry", br#"{"model":{"submeshes":[{"blend":3,"material_flags":7}]}}"#.to_vec()), ("textures", pack)] {
                quest3d_plateforme::fs::write(folder.join(role), &bytes).unwrap();
                entries.insert(role.into(), serde_json::json!({"path":format!("generations/abc/{role}"),
                    "size":bytes.len(), "sha256":format!("{:x}",Sha256::digest(&bytes))}));
            }
            let manifest = serde_json::json!({
                "schema_version": 1,
                "profile": name,
                "source": source,
                "generation": "abc",
                "compatible_with": ["wotlk-3.3.5a"],
                "capabilities": ["m2-material-flags", "key-times", "particles", "ribbons"],
                "files": entries,
            });
            quest3d_plateforme::fs::write(self.0.join(name).join("manifest.json"), serde_json::to_vec(&manifest).unwrap()).unwrap();
        }
        fn edit_manifest(&self, name: &str, edit: impl FnOnce(&mut serde_json::Value)) {
            let path = self.0.join(name).join("manifest.json");
            let mut value = serde_json::from_slice(&quest3d_plateforme::fs::read(&path).unwrap()).unwrap();
            edit(&mut value);
            quest3d_plateforme::fs::write(path, serde_json::to_vec(&value).unwrap()).unwrap();
        }
    }
    impl Drop for Root { fn drop(&mut self) { let _ = quest3d_plateforme::fs::remove_dir_all(&self.0); } }

    /// TSK-512 : en mode auto, un import legacy (sans material-flags/key-times)
    /// ne l'emporte pas sur un pack conforme.
    #[test]
    fn auto_selects_compliant_wotlk_hd_over_legacy_ascension() {
        let root = Root::new();
        root.dataset("ascension", "ascension");
        root.dataset("wotlk-hd", "wotlk");

        // Marque Ascension comme import legacy
        root.edit_manifest("ascension", |m| {
            m["capabilities"] = serde_json::json!(["legacy-import", "m2-geometry", "particles", "ribbons"]);
        });

        let selected = select_vfx_dataset(&root.0, "auto", "wotlk-3.3.5a").unwrap();
        assert_eq!(selected.profile, "wotlk-hd", "mode auto doit basculer sur wotlk-hd conforme");
        assert!(selected.is_compliant);

        // Si l'utilisateur demande explicitement ascension, il l'obtient en mode dégradé
        let explicit = select_vfx_dataset(&root.0, "ascension", "wotlk-3.3.5a").unwrap();
        assert_eq!(explicit.profile, "ascension");
        assert!(!explicit.is_compliant, "mode dégradé bien diagnostiqué");
    }

    #[test]
    fn nominal_is_independent_of_client_source_mounts() {
        let root = Root::new();
        root.dataset("ascension", "ascension"); root.dataset("wotlk-hd", "wotlk");
        // TSK-713 : le profil HD est le nominal ; Ascension reste accessible explicitement.
        assert_eq!(select_vfx_dataset(&root.0, "auto", "wotlk-3.3.5a").unwrap().profile, "wotlk-hd");
        assert_eq!(select_vfx_dataset(&root.0, "ascension", "wotlk-3.3.5a").unwrap().profile, "ascension");
    }
    #[test]
    fn missing_and_incomplete_nominal_select_entire_backup() {
        let root = Root::new(); root.dataset("ascension", "ascension");
        assert_eq!(select_vfx_dataset(&root.0, "auto", "wotlk-3.3.5a").unwrap().profile, "ascension");
        root.dataset("wotlk-hd", "wotlk");
        quest3d_plateforme::fs::remove_file(root.0.join("wotlk-hd/generations/abc/geometry")).unwrap();
        let selected = select_vfx_dataset(&root.0, "auto", "wotlk-3.3.5a").unwrap();
        assert_eq!(selected.table.manifest.source, "ascension");
        assert_eq!(selected.profile, "ascension");
        assert!(select_vfx_dataset(&root.0, "wotlk-hd", "wotlk-3.3.5a").is_err());
    }
    #[test]
    fn same_size_corruption_is_detected_before_selection() {
        let root = Root::new(); root.dataset("ascension", "ascension"); root.dataset("wotlk-hd", "wotlk");
        let path = root.0.join("wotlk-hd/generations/abc/textures");
        let mut bytes = quest3d_plateforme::fs::read(&path).unwrap(); let last = bytes.len()-1; bytes[last] ^= 1;
        quest3d_plateforme::fs::write(path, bytes).unwrap();
        assert_eq!(select_vfx_dataset(&root.0, "auto", "wotlk-3.3.5a").unwrap().profile, "ascension");
    }
    #[test]
    fn unsupported_server_and_source_mismatch_are_rejected() {
        let root = Root::new(); root.dataset("ascension", "wotlk");
        assert!(select_vfx_dataset(&root.0, "auto", "wotlk-3.3.5a").is_err());
        root.dataset("wotlk-hd", "wotlk");
        assert!(select_vfx_dataset(&root.0, "auto", "mop").is_err());
        assert!(select_vfx_dataset(&root.0, "mop", "wotlk-3.3.5a").is_err());
    }
    #[test]
    fn manifest_cannot_mix_generations_or_escape_profile() {
        let root = Root::new(); root.dataset("ascension", "ascension");
        root.edit_manifest("ascension", |m| m["files"]["table"]["path"] = "../wotlk-hd/table".into());
        assert!(select_vfx_dataset(&root.0, "ascension", "wotlk-3.3.5a").is_err());
        root.dataset("ascension", "ascension");
        root.edit_manifest("ascension", |m| m["generation"] = "def".into());
        assert!(select_vfx_dataset(&root.0, "ascension", "wotlk-3.3.5a").is_err());
    }
    #[test]
    fn malformed_catalogue_with_matching_checksum_falls_back() {
        let root = Root::new(); root.dataset("ascension", "ascension"); root.dataset("wotlk-hd", "wotlk");
        quest3d_plateforme::fs::write(root.0.join("ascension/generations/abc/table"), b"{}").unwrap();
        root.edit_manifest("ascension", |m| {
            m["files"]["table"]["size"] = 2.into();
            m["files"]["table"]["sha256"] = format!("{:x}",Sha256::digest(b"{}")).into();
        });
        assert_eq!(select_vfx_dataset(&root.0, "auto", "wotlk-3.3.5a").unwrap().profile, "wotlk-hd");
    }
    #[test]
    fn truncated_pack_is_not_silently_accepted() {
        assert!(parse_vfx_texture_pack(&[1, 0, 0]).is_err());
        assert!(parse_vfx_texture_pack(&[2, 0, 0, 0, b'a']).is_err());
    }

    /// TSK-512 (contre-audit) : un pack intègre mais dont les données ne contiennent pas
    /// les capabilities déclarées (m2-material-flags / key-times) est rétrogradé non-conforme.
    #[test]
    fn falsely_declared_capabilities_demotes_compliance() {
        let root = Root::new();
        root.dataset("ascension", "ascension");
        root.dataset("wotlk-hd", "wotlk");

        // Écrase la géométrie d'Ascension avec un modèle sans material_flags
        let bad_geom = br#"{"model":{"submeshes":[{"blend":3}]}}"#;
        quest3d_plateforme::fs::write(root.0.join("ascension/generations/abc/geometry"), bad_geom).unwrap();
        root.edit_manifest("ascension", |m| {
            m["files"]["geometry"]["size"] = (bad_geom.len() as u64).into();
            m["files"]["geometry"]["sha256"] = format!("{:x}", Sha256::digest(bad_geom)).into();
        });

        // En mode auto, Ascension doit être rétrogradé et WotLK HD conforme sélectionné
        let selected = select_vfx_dataset(&root.0, "auto", "wotlk-3.3.5a").unwrap();
        assert_eq!(selected.profile, "wotlk-hd", "Ascension faussement conforme doit céder la place à WotLK HD");
    }

    /// TSK-570 : la première lecture atteste la génération, la suivante n'a plus
    /// à recalculer les empreintes. C'est tout l'intérêt du témoin : 16,9s des
    /// 21,4s du profil `ascension` partaient dans ce calcul.
    #[test]
    fn a_verified_generation_is_attested_once_and_reused() {
        let root = Root::new();
        root.dataset("ascension", "ascension");
        let marker = integrity_marker(&root.0.join("ascension"), "abc");

        assert!(!marker.existe(), "rien ne doit être attesté avant la première lecture");
        load_profile(&root.0, "ascension", "wotlk-3.3.5a").unwrap();
        assert!(marker.existe(), "une génération lue intégralement doit être attestée");

        // Deuxième lecture : le témoin est accepté et le chargement aboutit.
        load_profile(&root.0, "ascension", "wotlk-3.3.5a").unwrap();
    }

    /// Le témoin ne doit pas devenir un blanc-seing : un fichier remplacé par un
    /// autre de taille différente reste refusé, la taille étant contrôlée à
    /// chaque lecture même sur une génération attestée.
    #[test]
    fn an_attested_generation_still_rejects_a_resized_file() {
        let root = Root::new();
        root.dataset("ascension", "ascension");
        load_profile(&root.0, "ascension", "wotlk-3.3.5a").unwrap();

        quest3d_plateforme::fs::write(root.0.join("ascension/generations/abc/geometry"),
                       br#"{"model":{"submeshes":[{"blend":3,"material_flags":7}]}} "#).unwrap();
        assert!(load_profile(&root.0, "ascension", "wotlk-3.3.5a").is_err(),
                "un fichier de taille inattendue doit être refusé malgré l'attestation");
    }

    /// Un manifeste régénéré ne doit pas hériter du témoin de l'ancien : le
    /// témoin porte les tailles attestées, pas seulement le nom de génération.
    #[test]
    fn a_changed_manifest_invalidates_the_attestation() {
        let root = Root::new();
        root.dataset("ascension", "ascension");
        load_profile(&root.0, "ascension", "wotlk-3.3.5a").unwrap();
        let marker = integrity_marker(&root.0.join("ascension"), "abc");
        let attested = quest3d_plateforme::fs::read_to_string(&marker).unwrap();

        root.edit_manifest("ascension", |m| { m["files"]["geometry"]["size"] = 1u64.into(); });
        let path = root.0.join("ascension/manifest.json");
        let manifest: Manifest = serde_json::from_slice(&quest3d_plateforme::fs::read(&path).unwrap()).unwrap();
        assert_ne!(expected_marker_body(&manifest), attested,
                   "un manifeste modifié ne doit pas reconnaître le témoin de l'ancien");
    }

    /// TSK-570 : mesure le coût réel de chaque profil sur les vrais fichiers.
    /// Ignoré par défaut -- il lit des centaines de mégaoctets et n'a rien à
    /// faire dans la suite courante. C'est l'outil qui tranche S04 :
    /// `cargo test -p quest3d-vfx -- --ignored --nocapture profile_load_cost`.
    /// TSK-805 : le jeu `wotlk-hd` installe porte les champs ajoutes (slots, vitesse, canalisation) et le
    /// decodeur Rust les lit tels que l'extracteur les ecrit.
    #[test]
    #[ignore = "lit la table reelle (~15 Mo) ; a lancer a la demande"]
    fn le_jeu_installe_porte_slots_vitesse_et_canalisation() {
        let manifest: serde_json::Value =
            serde_json::from_slice(&quest3d_plateforme::fs::read("../assets/vfx/wotlk-hd/manifest.json").unwrap()).unwrap();
        let chemin = format!("../assets/vfx/wotlk-hd/{}", manifest["files"]["table"]["path"].as_str().unwrap());
        let table = crate::hanabi_from_m2::load_spell_vfx_table(&chemin).unwrap();
        let boule = &table.spells["133"];
        assert_eq!(boule.speed, Some(24.0));
        let precast = boule.couches_de_kit(crate::VfxPhase::Precast);
        assert_eq!(precast.len(), 2);
        assert_eq!(precast[0].1, Some(crate::hanabi_from_m2::SlotDeKit::MainGauche));
        assert_eq!(precast[1].1, Some(crate::hanabi_from_m2::SlotDeKit::MainDroite));
        assert_eq!(precast[0].0, precast[1].0, "meme modele sur deux mains");
        assert!(table.spells.values().filter(|e| e.speed.is_some()).count() > 4000);
    }

    #[test]
    #[ignore = "lit ~350 Mo de données réelles ; à lancer à la demande"]
    fn profile_load_cost() {
        let root = PathBuf::from("../assets/vfx");
        for profile in ["wotlk-hd", "ascension"] {
            let started = Instant::now();
            match load_profile(&root, profile, "wotlk-3.3.5a") {
                Ok(d) => println!("profil {profile}: {:.1}s ({} sorts, {} modèles, {} textures)",
                    started.elapsed().as_secs_f32(), d.table.spells.len(), d.geometry.len(), d.textures.len()),
                Err(e) => println!("profil {profile}: indisponible ({e})"),
            }
        }
    }
}
