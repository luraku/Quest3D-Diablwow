//! Câblage moteur du décodeur WMO natif MPQ pour Quest3D (World Map Objects).
//! TSK-248 : Chargement direct Root + Groupes WMO, découpage par batch de matériau,
//! injection de textures BLP et extraction de colliders trimesh physiques Avian 3D.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::collections::{HashMap, HashSet};
use std::io::{self, Error, ErrorKind};
use std::sync::Arc;

use avian3d::prelude::*;
use bevy::asset::RenderAssetUsages;
use bevy::image::Image;
use bevy::prelude::*;
use bevy::render::mesh::{Indices, Mesh, PrimitiveTopology};
use bevy::render::render_resource::Face;
use bevy::camera::visibility::RenderLayers;
use bevy::light::NotShadowReceiver;

use quest3d_formats::blp::BlpImage;
use quest3d_formats::wmo::{WmoBatchGeometry, WmoGroup, WmoMaterial, WmoRoot};
use quest3d_mpq::MpqSet;

use crate::coords::{placement_rotation, to_scene};

// ============================================================================
// Composants ECS
// ============================================================================

/// Composant marqueur pour la racine d'une instance WMO dans le monde
#[derive(Component, Debug, Clone)]
pub struct WmoInstance {
    pub model_path: String,
}

/// Composant marqueur pour un groupe spécifique appartenant à une instance WMO
#[derive(Component, Debug, Clone)]
pub struct WmoGroupEntity {
    pub group_index: usize,
    pub name: String,
    pub is_indoor: bool,
    pub is_outdoor: bool,
    /// TSK-319 (portage Quest3Debug, ex-TSK-010/DEC-013) : boîte englobante
    /// LOCALE (espace du groupe, avant application du `Transform` du WMO
    /// parent) -- utilisée par `wmo_indoor_culling_system` pour ne montrer
    /// les groupes intérieurs QUE quand la caméra s'y trouve réellement
    /// (voir DEC-014).
    pub bounding_box_min: Vec3,
    pub bounding_box_max: Vec3,
    /// `WMOID` du MOHD et `WMOGroupID` du MOGP : clé de `WMOAreaTable.dbc` (aire de ville, ex. Dalaran).
    pub wmo_id: u32,
    pub wmo_group_id: u32,
    /// MODF `nameSet` du placement (0 pour un transport ou un objet de jeu).
    pub name_set: u32,
    /// TSK-1140 : chemin du WMO (`World\wmo\...\X.wmo`), cle de ses tuiles de minicarte.
    pub modele: String,
}

// ============================================================================
// Structures de données chargées en mémoire
// ============================================================================

/// Représente un groupe WMO chargé avec ses maillages Bevy et son collider physique
#[derive(Clone)]
pub struct LoadedWmoGroup {
    pub group_index: usize,
    pub name: String,
    pub is_indoor: bool,
    pub is_outdoor: bool,
    pub batches: Vec<(Handle<Mesh>, Handle<StandardMaterial>)>,
    pub collider: Option<Collider>,
    pub bounding_box_min: [f32; 3],
    pub bounding_box_max: [f32; 3],
    pub wmo_group_id: u32,
}

/// Représente un bâtiment / modèle WMO complet (Root + ensemble des Groupes)
#[derive(Clone)]
pub struct LoadedWmoModel {
    pub model_path: String,
    pub root: WmoRoot,
    pub groups: Vec<LoadedWmoGroup>,
}

// ============================================================================
// Cache des modèles WMO et gestionnaire MPQ
// ============================================================================

/// Ressource globale de mise en cache et d'instanciation des structures WMO natives
#[derive(Resource)]
pub struct WmoModelCache {
    mpq_set: Option<Arc<MpqSet>>,
    models: HashMap<String, Arc<LoadedWmoModel>>,
    textures: HashMap<String, Handle<Image>>,
    materials: HashMap<String, Handle<StandardMaterial>>,
    failed_models: HashSet<String>,
    /// Produits purs prepares hors du thread principal (`prechauffer_wmo`), cle = `clean_wmo_path` ;
    /// `None` = preparation echouee. Consommes par `get_or_load_wmo` a la premiere instanciation.
    prechauffes: HashMap<String, Option<WmoPrechauffe>>,
    /// Textures BLP deja decodees (cle = celle de `textures`), en attente de leur `images.add`.
    images_decodees: HashMap<String, Image>,
    /// TSK-907 : tuiles posees referencant chaque WMO (cle = `clean_wmo_path`).
    references_de_tuiles: HashMap<String, u32>,
    /// TSK-907 : WMO sans tuile referente, du plus ancien au plus recent.
    dormants: std::collections::VecDeque<String>,
}

/// Produits purs d'un WMO prepares hors du thread principal : lecture MPQ du root et des groupes,
/// parse, geometries par batch, colliders trimesh et textures decodees.
pub struct WmoPrechauffe {
    root: WmoRoot,
    groupes: Vec<GroupePrechauffe>,
    images: Vec<(String, Image)>,
}

struct GroupePrechauffe {
    group_idx: usize,
    group: WmoGroup,
    batch_geos: Vec<WmoBatchGeometry>,
    collider: Option<Collider>,
}

/// Lit un fichier des MPQ en tolerant les deux separateurs.
fn lire_fichier_mpq(mpq: &MpqSet, filename: &str) -> Option<Vec<u8>> {
    let clean = filename.trim();
    if clean.is_empty() {
        return None;
    }
    let normalized_backslash = clean.replace('/', "\\");
    let normalized_slash = clean.replace('\\', "/");
    mpq.read(&normalized_backslash)
        .or_else(|| mpq.read(&normalized_slash))
        .or_else(|| mpq.read(clean))
}

/// Decode une texture BLP des MPQ : (cle de `WmoModelCache::textures`, image). Sampler tuile :
/// UV WMO frequemment hors [0,1] (TSK-319, ex-TSK-010/DEC-013).
fn decoder_blp(mpq: &MpqSet, texture_path: &str) -> Option<(String, Image)> {
    let clean = texture_path.trim();
    if clean.is_empty() {
        return None;
    }
    let key = clean.to_ascii_lowercase().replace('/', "\\");
    let candidates = [
        clean.to_string(),
        format!("{clean}.blp"),
        clean.replace('/', "\\"),
        clean.replace('\\', "/"),
        format!("Textures\\{clean}"),
        format!("textures/{clean}"),
    ];
    let bytes = candidates.iter().find_map(|c| lire_fichier_mpq(mpq, c))?;
    let blp = BlpImage::parse(&bytes).ok()?;
    // TSK-924 : chaine de mipmaps, BC quand le GPU le permet.
    let image = crate::texture_sampler::image_depuis_blp_de(&blp, &key, crate::texture_sampler::tiled_image_sampler());
    Some((key, image))
}

/// Prepare un WMO sans toucher au `World` : appelable depuis une `Task`. `root_path` est deja
/// passe par `clean_wmo_path`.
pub fn prechauffer_wmo(mpq: &MpqSet, root_path: &str) -> Option<WmoPrechauffe> {
    let root_bytes = lire_fichier_mpq(mpq, root_path)?;
    let root = WmoRoot::parse(&root_bytes).ok()?;
    let mut groupes = Vec::with_capacity(root.header.n_groups as usize);
    let mut images: Vec<(String, Image)> = Vec::new();
    for group_idx in 0..root.header.n_groups as usize {
        let Some(group_bytes) = lire_fichier_mpq(mpq, &root.chemin_du_groupe(root_path, group_idx)) else {
            continue; // `load_wmo_from_mpq` loggue le groupe manquant.
        };
        let group = WmoGroup::parse(&group_bytes).ok()?;
        let batch_geos = group.build_batch_geometries(&root);
        for batch in &batch_geos {
            if batch.texture_path.is_empty() {
                continue;
            }
            let key = batch.texture_path.trim().to_ascii_lowercase().replace('/', "\\");
            if images.iter().any(|(k, _)| *k == key) {
                continue;
            }
            if let Some(decodee) = decoder_blp(mpq, &batch.texture_path) {
                images.push(decodee);
            }
        }
        let collider = extract_group_collider(&group);
        groupes.push(GroupePrechauffe { group_idx, group, batch_geos, collider });
    }
    Some(WmoPrechauffe { root, groupes, images })
}

impl Default for WmoModelCache {
    fn default() -> Self {
        Self::new()
    }
}

impl WmoModelCache {
    /// Initialise le cache WMO et tente de monter automatiquement les archives MPQ disponibles
    pub fn new() -> Self {
        let mpq_set = Self::open_default_mpq_set();
        Self {
            mpq_set,
            models: HashMap::new(),
            textures: HashMap::new(),
            materials: HashMap::new(),
            failed_models: HashSet::new(),
            prechauffes: HashMap::new(),
            images_decodees: HashMap::new(),
            references_de_tuiles: HashMap::new(),
            dormants: std::collections::VecDeque::new(),
        }
    }

    /// Initialise le cache avec un jeu d'archives MPQ spécifique
    pub fn with_mpq_set(mpq_set: Arc<MpqSet>) -> Self {
        Self {
            mpq_set: Some(mpq_set),
            models: HashMap::new(),
            textures: HashMap::new(),
            materials: HashMap::new(),
            failed_models: HashSet::new(),
            prechauffes: HashMap::new(),
            images_decodees: HashMap::new(),
            references_de_tuiles: HashMap::new(),
            dormants: std::collections::VecDeque::new(),
        }
    }

    #[cfg(test)]
    /// Configure l'instance MPQ active
    #[allow(dead_code)] // TSK-1417 : API du cache conservee, sans appelant aujourd'hui
    pub fn set_mpq_set(&mut self, mpq_set: Arc<MpqSet>) {
        self.mpq_set = Some(mpq_set);
    }

    /// Retourne l'archive MPQ active
    pub fn mpq_set(&self) -> Option<&Arc<MpqSet>> {
        self.mpq_set.as_ref()
    }

    /// Recherche les répertoires de données WoW standards et ouvre les MPQs
    pub fn open_default_mpq_set() -> Option<Arc<MpqSet>> {
        // TSK-319 (portage Quest3Debug, ex-TSK-009) : résolution centralisée
        // (Capybara/Turtle aligné sur le bake, fallback WotLK) -- voir
        // `world_source::mpq_client_candidates`.
        let main_dir = crate::world_source::resolve_mpq_client_dir()?;

        let mut extra_dirs = Vec::new();
        for loc in &["enUS", "frFR", "deDE", "esES", "ruRU"] {
            let loc_dir = main_dir.join(loc);
            if loc_dir.existe() && loc_dir.est_dossier() {
                extra_dirs.push(loc_dir);
            }
        }

        match MpqSet::open(&main_dir, &extra_dirs) {
            Ok(mpq) => {
                info!("WmoModelCache: {} archives MPQ montées", mpq.archive_count());
                Some(Arc::new(mpq))
            }
            Err(e) => {
                warn!("WmoModelCache: Erreur lors de l'ouverture du MpqSet : {}", e);
                None
            }
        }
    }

    /// Lit un fichier brut depuis les archives MPQ en essayant les variations de séparateurs de chemin
    pub fn read_mpq_file(&self, filename: &str) -> Option<Vec<u8>> {
        lire_fichier_mpq(self.mpq_set.as_ref()?, filename)
    }

    /// Le modele s'instancie-t-il sans lecture MPQ (deja charge, echec connu, ou prechauffe) ?
    /// TSK-907 : une tuile posee reference ces WMO.
    pub fn referencer<'a>(&mut self, chemins: impl IntoIterator<Item = &'a str>) {
        for c in chemins {
            let cle = clean_wmo_path(c);
            *self.references_de_tuiles.entry(cle.clone()).or_insert(0) += 1;
            self.dormants.retain(|d| *d != cle);
        }
    }

    /// TSK-907 : une tuile dechargee libere ces WMO.
    pub fn liberer<'a>(&mut self, chemins: impl IntoIterator<Item = &'a str>) {
        for c in chemins {
            let cle = clean_wmo_path(c);
            let Some(n) = self.references_de_tuiles.get_mut(&cle) else { continue };
            *n = n.saturating_sub(1);
            if *n == 0 {
                self.references_de_tuiles.remove(&cle);
                if !self.dormants.contains(&cle) {
                    self.dormants.push_back(cle);
                }
            }
        }
    }

    /// TSK-907 : libere les WMO dormants les plus anciens au-dela de `max` (modele et groupes,
    /// donc leurs maillages ; textures et materiaux partages restent). Rend le nombre evince.
    pub fn evincer_les_dormants(&mut self, max: usize) -> usize {
        let mut evinces = 0;
        while self.dormants.len() > max {
            let Some(cle) = self.dormants.pop_front() else { break };
            if self.references_de_tuiles.contains_key(&cle) {
                continue;
            }
            if self.models.remove(&cle).is_some() {
                evinces += 1;
            }
            self.prechauffes.remove(&cle);
        }
        evinces
    }

    pub fn nombre_de_modeles(&self) -> usize {
        self.models.len()
    }

    pub fn est_pret(&self, path: &str) -> bool {
        let key = clean_wmo_path(path);
        self.models.contains_key(&key) || self.failed_models.contains(&key) || self.prechauffes.contains_key(&key)
    }

    /// Depose le resultat d'un `prechauffer_wmo` execute hors du thread principal.
    pub fn deposer_prechauffe(&mut self, path: &str, prechauffe: Option<WmoPrechauffe>) {
        self.prechauffes.insert(clean_wmo_path(path), prechauffe);
    }

    /// Partie « thread principal » d'un WMO prechauffe : `Assets::add` des maillages, textures et
    /// materiaux ; meme resultat que `load_wmo_from_mpq`.
    fn charger_depuis_prechauffe(
        &mut self,
        root_path: &str,
        prechauffe: WmoPrechauffe,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> LoadedWmoModel {
        for (cle, image) in prechauffe.images {
            self.images_decodees.entry(cle).or_insert(image);
        }
        let root = prechauffe.root;
        let mut loaded_groups = Vec::with_capacity(prechauffe.groupes.len());
        for g in prechauffe.groupes {
            let group_info = root.group_infos.get(g.group_idx);
            let name = group_info.map(|i| i.name.clone()).unwrap_or_default();
            let is_indoor = group_info.map(|i| i.is_indoor()).unwrap_or_else(|| g.group.header.is_indoor());
            let is_outdoor = group_info.map(|i| i.is_outdoor()).unwrap_or_else(|| g.group.header.is_outdoor());
            let mut batches = Vec::with_capacity(g.batch_geos.len());
            let interieur = ambiance_si_interieur(&root, is_indoor, is_outdoor);
            for batch_geo in &g.batch_geos {
                let mesh_handle = meshes.add(build_bevy_mesh_eclaire(batch_geo, interieur));
                let mat_handle = self.get_or_create_material_eclaire(batch_geo, interieur.is_some(), materials, images);
                batches.push((mesh_handle, mat_handle));
            }
            loaded_groups.push(LoadedWmoGroup {
                group_index: g.group_idx,
                name,
                is_indoor,
                is_outdoor,
                batches,
                collider: g.collider,
                bounding_box_min: g.group.header.bounding_box_min,
                bounding_box_max: g.group.header.bounding_box_max,
                wmo_group_id: g.group.header.wmo_group_id,
            });
        }
        LoadedWmoModel { model_path: root_path.to_string(), root, groups: loaded_groups }
    }

    /// Récupère ou charge un modèle WMO complet depuis les MPQs
    pub fn get_or_load_wmo(
        &mut self,
        path: &str,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> Option<Arc<LoadedWmoModel>> {
        let key = clean_wmo_path(path);
        if key.is_empty() {
            return None;
        }

        if let Some(model) = self.models.get(&key) {
            return Some(model.clone());
        }

        if self.failed_models.contains(&key) {
            return None;
        }

        // Prechauffe hors thread principal : plus que les `Assets::add`. Une preparation echouee
        // (`None`) retombe sur le chargement synchrone, qui echoue vite et journalise.
        if let Some(prechauffe) = self.prechauffes.remove(&key).flatten() {
            let arc_model = Arc::new(self.charger_depuis_prechauffe(&key, prechauffe, meshes, materials, images));
            self.models.insert(key, arc_model.clone());
            return Some(arc_model);
        }

        match self.load_wmo_from_mpq(&key, meshes, materials, images) {
            Ok(model) => {
                let arc_model = Arc::new(model);
                self.models.insert(key, arc_model.clone());
                Some(arc_model)
            }
            Err(err) => {
                warn!("WmoModelCache: Échec du chargement WMO '{}' : {}", key, err);
                self.failed_models.insert(key);
                None
            }
        }
    }

    /// Charge le WMO Root et l'ensemble de ses groupes depuis le système de fichiers MPQ
    pub fn load_wmo_from_mpq(
        &mut self,
        root_path: &str,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> io::Result<LoadedWmoModel> {
        let root_bytes = self.read_mpq_file(root_path).ok_or_else(|| {
            Error::new(
                ErrorKind::NotFound,
                format!("Fichier WMO Root '{}' introuvable dans les MPQ", root_path),
            )
        })?;

        let root = WmoRoot::parse(&root_bytes)?;
        let num_groups = root.header.n_groups as usize;
        let mut loaded_groups = Vec::with_capacity(num_groups);

        for group_idx in 0..num_groups {
            let group_filename = root.chemin_du_groupe(root_path, group_idx);
            let group_bytes = match self.read_mpq_file(&group_filename) {
                Some(b) => b,
                None => {
                    warn!(
                        "WmoModelCache: Fichier de groupe WMO '{}' manquant pour le modèle '{}'",
                        group_filename, root_path
                    );
                    continue;
                }
            };

            let group = WmoGroup::parse(&group_bytes)?;
            let group_info = root.group_infos.get(group_idx);
            let name = group_info.map(|g| g.name.clone()).unwrap_or_default();
            let is_indoor = group_info.map(|g| g.is_indoor()).unwrap_or_else(|| group.header.is_indoor());
            let is_outdoor = group_info.map(|g| g.is_outdoor()).unwrap_or_else(|| group.header.is_outdoor());

            // 1. Construction des géométries par batch de matériau
            let batch_geos = group.build_batch_geometries(&root);
            let mut batches = Vec::with_capacity(batch_geos.len());
            let interieur = ambiance_si_interieur(&root, is_indoor, is_outdoor);

            for batch_geo in &batch_geos {
                let mesh = build_bevy_mesh_eclaire(batch_geo, interieur);
                let mesh_handle = meshes.add(mesh);
                let mat_handle = self.get_or_create_material_eclaire(batch_geo, interieur.is_some(), materials, images);
                batches.push((mesh_handle, mat_handle));
            }

            // 2. Extraction du trimesh de collision exact
            let collider = extract_group_collider(&group);

            loaded_groups.push(LoadedWmoGroup {
                group_index: group_idx,
                name,
                is_indoor,
                is_outdoor,
                batches,
                collider,
                bounding_box_min: group.header.bounding_box_min,
                bounding_box_max: group.header.bounding_box_max,
                wmo_group_id: group.header.wmo_group_id,
            });
        }

        Ok(LoadedWmoModel {
            model_path: root_path.to_string(),
            root,
            groups: loaded_groups,
        })
    }

    #[cfg(test)]
    /// Charge un WMO complet à partir de buffers d'octets bruts (utile pour les tests et la mémoire synthétique)
    pub fn load_wmo_from_bytes(
        &mut self,
        root_bytes: &[u8],
        group_bytes_list: &[&[u8]],
        model_name: &str,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> io::Result<LoadedWmoModel> {
        let root = WmoRoot::parse(root_bytes)?;
        let mut loaded_groups = Vec::with_capacity(group_bytes_list.len());

        for (group_idx, group_bytes) in group_bytes_list.iter().enumerate() {
            let group = WmoGroup::parse(group_bytes)?;
            let group_info = root.group_infos.get(group_idx);
            let name = group_info.map(|g| g.name.clone()).unwrap_or_default();
            let is_indoor = group_info.map(|g| g.is_indoor()).unwrap_or_else(|| group.header.is_indoor());
            let is_outdoor = group_info.map(|g| g.is_outdoor()).unwrap_or_else(|| group.header.is_outdoor());

            let batch_geos = group.build_batch_geometries(&root);
            let mut batches = Vec::with_capacity(batch_geos.len());
            let interieur = ambiance_si_interieur(&root, is_indoor, is_outdoor);

            for batch_geo in &batch_geos {
                let mesh = build_bevy_mesh_eclaire(batch_geo, interieur);
                let mesh_handle = meshes.add(mesh);
                let mat_handle = self.get_or_create_material_eclaire(batch_geo, interieur.is_some(), materials, images);
                batches.push((mesh_handle, mat_handle));
            }

            let collider = extract_group_collider(&group);

            loaded_groups.push(LoadedWmoGroup {
                group_index: group_idx,
                name,
                is_indoor,
                is_outdoor,
                batches,
                collider,
                bounding_box_min: group.header.bounding_box_min,
                bounding_box_max: group.header.bounding_box_max,
                wmo_group_id: group.header.wmo_group_id,
            });
        }

        Ok(LoadedWmoModel {
            model_path: model_name.to_string(),
            root,
            groups: loaded_groups,
        })
    }

    /// Décode et charge une texture BLP GPU Bevy depuis les archives MPQ
    pub fn decode_blp_image(
        &mut self,
        texture_path: &str,
        images: &mut Assets<Image>,
    ) -> Option<Handle<Image>> {
        let clean = texture_path.trim();
        if clean.is_empty() {
            return None;
        }

        let key = clean.to_ascii_lowercase().replace('/', "\\");
        if let Some(handle) = self.textures.get(&key) {
            return Some(handle.clone());
        }

        let image = match self.images_decodees.remove(&key) {
            Some(image) => image,
            None => decoder_blp(self.mpq_set.as_ref()?, clean)?.1,
        };
        let handle = images.add(image);
        self.textures.insert(key, handle.clone());
        Some(handle)
    }

    #[cfg(test)]
    /// Récupère ou instancie un matériau `StandardMaterial` Bevy pour un batch WMO
    #[allow(dead_code)] // TSK-1417 : API du cache conservee, sans appelant aujourd'hui
    pub fn get_or_create_material(
        &mut self,
        batch: &WmoBatchGeometry,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> Handle<StandardMaterial> {
        self.get_or_create_material_eclaire(batch, false, materials, images)
    }

    /// TSK-926 : `interieur` = couleurs de sommet pre-calculees, materiau `unlit` (cle distincte).
    pub fn get_or_create_material_eclaire(
        &mut self,
        batch: &WmoBatchGeometry,
        interieur: bool,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> Handle<StandardMaterial> {
        let mat_key = format!(
            "{}:{}:{}:{}:{}",
            batch.texture_path.to_ascii_lowercase(),
            batch.blend_mode,
            batch.is_two_sided,
            batch.is_unlit,
            interieur
        );

        if let Some(handle) = self.materials.get(&mat_key) {
            return handle.clone();
        }

        let texture_handle = if !batch.texture_path.is_empty() {
            self.decode_blp_image(&batch.texture_path, images)
        } else {
            None
        };

        let alpha_mode = match batch.blend_mode {
            WmoMaterial::BLEND_ALPHA_TEST => AlphaMode::Mask(0.5),
            WmoMaterial::BLEND_ALPHA_BLEND => AlphaMode::Blend,
            WmoMaterial::BLEND_ADDITIVE | WmoMaterial::BLEND_MODULATE_ADD => AlphaMode::Add,
            // TSK-925 : multiplicatif (dst * src), pas une transparence.
            WmoMaterial::BLEND_MODULATE | WmoMaterial::BLEND_MODULATE2X => AlphaMode::Multiply,
            _ => AlphaMode::Opaque,
        };
        let modulant = matches!(batch.blend_mode, WmoMaterial::BLEND_MODULATE | WmoMaterial::BLEND_MODULATE2X);

        let cull_mode = if batch.is_two_sided {
            None
        } else {
            Some(Face::Back)
        };

        let is_unlit = batch.is_unlit
            || interieur
            || modulant
            || batch.blend_mode == WmoMaterial::BLEND_ADDITIVE
            || batch.blend_mode == WmoMaterial::BLEND_MODULATE_ADD;

        let depth_bias = match alpha_mode {
            AlphaMode::Add | AlphaMode::Blend | AlphaMode::Multiply => 1.0,
            _ => 0.0,
        };
        let base_color = if batch.blend_mode == WmoMaterial::BLEND_MODULATE2X { Color::linear_rgb(2.0, 2.0, 2.0) } else { Color::WHITE };

        let material = StandardMaterial {
            base_color,
            base_color_texture: texture_handle,
            perceptual_roughness: 0.85,
            metallic: 0.0,
            reflectance: 0.2,
            cull_mode,
            unlit: is_unlit,
            alpha_mode,
            depth_bias,
            ..default()
        };

        let handle = materials.add(material);
        self.materials.insert(mat_key, handle.clone());
        handle
    }
}

// ============================================================================
// Utilitaires de conversion Bevy Mesh & Physics Colliders
// ============================================================================

#[cfg(test)]
/// Construit un maillage `Mesh` Bevy à partir d'un sous-maillage de batch géométrique WMO
pub fn build_bevy_mesh(batch: &WmoBatchGeometry) -> Mesh {
    build_bevy_mesh_eclaire(batch, None)
}

/// TSK-926 : eclairage pre-calcule d'un groupe interieur. `Some(ambiance)` = les couleurs de
/// sommet MOCV (plus l'ambiance MOHD, en lineaire, gain `QUEST3D_MOCV_GAIN`) deviennent
/// l'`ATTRIBUTE_COLOR` du maillage ; le materiau est alors `unlit` et le soleil n'y entre plus.
/// `None` (groupe exterieur) = PBR par le soleil, comme avant : MOCV y ferait double emploi.
pub fn build_bevy_mesh_eclaire(batch: &WmoBatchGeometry, interieur: Option<[u8; 4]>) -> Mesh {
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());

    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, batch.vertices.clone());
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, batch.normals.clone());
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, batch.uvs.clone());
    if let (Some(ambiance), Some(mocv)) = (interieur, batch.colors.as_ref()) {
        let gain = gain_mocv();
        // MOHD `ambColor` est en BGRA comme MOCV.
        let amb = [ambiance[2] as f32 / 255.0, ambiance[1] as f32 / 255.0, ambiance[0] as f32 / 255.0];
        let couleurs: Vec<[f32; 4]> = mocv
            .iter()
            .map(|c| {
                let lin = |v: f32| v * v; // sRGB approche -> lineaire (gamma 2)
                [
                    (lin(c[0] + amb[0]) * gain).min(1.0),
                    (lin(c[1] + amb[1]) * gain).min(1.0),
                    (lin(c[2] + amb[2]) * gain).min(1.0),
                    1.0,
                ]
            })
            .collect();
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, couleurs);
    }

    mesh.insert_indices(Indices::U32(batch.indices.clone()));
    mesh
}

/// TSK-926 : gain applique aux couleurs MOCV + ambiance (`QUEST3D_MOCV_GAIN`, 1,0 par defaut) ;
/// a regler en jeu sur une taverne et une cathedrale.
fn gain_mocv() -> f32 {
    static CACHE: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *CACHE.get_or_init(|| {
        quest3d_plateforme::env::var("QUEST3D_MOCV_GAIN").ok().and_then(|v| v.parse::<f32>().ok()).filter(|v| v.is_finite() && *v > 0.0).unwrap_or(1.0)
    })
}

/// TSK-926 : un groupe est « interieur » (eclairage pre-calcule, pas de soleil) quand il est
/// `is_indoor` sans etre aussi `is_outdoor` -- meme garde-fou que le masquage des interieurs.
fn ambiance_si_interieur(root: &WmoRoot, is_indoor: bool, is_outdoor: bool) -> Option<[u8; 4]> {
    (is_indoor && !is_outdoor).then_some(root.header.ambient_color)
}

/// Extrait et assemble le `Collider::trimesh` de collision physique pour un groupe WMO
pub fn extract_group_collider(group: &WmoGroup) -> Option<Collider> {
    let trimesh = group.extract_collision_trimesh();
    if trimesh.is_empty() {
        return None;
    }

    let verts: Vec<Vec3> = trimesh
        .vertices
        .iter()
        .map(|v| Vec3::new(v[0], v[1], v[2]))
        .collect();

    let tris: Vec<[u32; 3]> = trimesh.indices;

    if verts.is_empty() || tris.is_empty() {
        return None;
    }

    Some(Collider::trimesh(verts, tris))
}

/// Attache les groupes (et leurs lots) d'un WMO sous `parent`. `avec_collider` : un bâtiment
/// placé est solide ; un transport (objet de jeu mobile) ne l'est pas encore (TSK-756 C03).
pub fn attacher_groupes_wmo(
    commands: &mut Commands,
    model: &LoadedWmoModel,
    parent: Entity,
    render_layers: &RenderLayers,
    avec_collider: bool,
    name_set: u32,
) {
    // TSK-945 : les lumieres MOLT, enfants du meme parent que les groupes.
    crate::lumieres_de_decor::attacher_lumieres_wmo(commands, &model.root.lights, parent);
    for group in &model.groups {
        let mut group_cmd = commands.spawn((
            Transform::IDENTITY,
            Visibility::default(),
            InheritedVisibility::default(),
            WmoGroupEntity {
                group_index: group.group_index,
                name: group.name.clone(),
                is_indoor: group.is_indoor,
                is_outdoor: group.is_outdoor,
                bounding_box_min: Vec3::from_array(group.bounding_box_min),
                bounding_box_max: Vec3::from_array(group.bounding_box_max),
                wmo_id: model.root.header.wmo_id,
                wmo_group_id: group.wmo_group_id,
                name_set,
                modele: model.model_path.clone(),
            },
            render_layers.clone(),
        ));

        if let (true, Some(collider)) = (avec_collider, group.collider.as_ref()) {
            group_cmd.insert((
                RigidBody::Static,
                collider.clone(),
            ));
        }

        let group_entity = group_cmd.id();

        let interieur = group.is_indoor && !group.is_outdoor;
        for (mesh_handle, mat_handle) in &group.batches {
            let mut batch_cmd = commands.spawn((
                Mesh3d(mesh_handle.clone()),
                MeshMaterial3d(mat_handle.clone()),
                Transform::IDENTITY,
                Visibility::default(),
                InheritedVisibility::default(),
                render_layers.clone(),
            ));
            // TSK-926 : un interieur est eclaire par ses MOCV ; l'ombre du soleil n'y a rien a faire.
            if interieur {
                batch_cmd.insert(NotShadowReceiver);
            }
            let batch_entity = batch_cmd.id();
            commands.entity(group_entity).add_child(batch_entity);
        }

        commands.entity(parent).add_child(group_entity);
    }
}

/// Spawne l'arbre d'entités hiérarchique d'une instance de bâtiment WMO dans la scène Bevy
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn spawn_wmo_instance(
    commands: &mut Commands,
    model: &LoadedWmoModel,
    pos: [f32; 3],
    rot: [f32; 3],
    scale: f32,
    center_x: f32,
    center_y: f32,
    render_layers: RenderLayers,
    name_set: u32,
) -> Entity {
    let translation = to_scene(pos[0], pos[1], pos[2], center_x, center_y);
    let rotation = placement_rotation(rot, "wmo");
    let scale_factor = if scale > 0.0 { scale } else { 1.0 };

    let root_entity = commands
        .spawn((
            Transform {
                translation,
                rotation,
                scale: Vec3::splat(scale_factor),
            },
            Visibility::default(),
            InheritedVisibility::default(),
            WmoInstance {
                model_path: model.model_path.clone(),
            },
            // TSK-320 (DEC-015) : tagué directement sur les TROIS niveaux
            // (root/group/batch) -- toute la hiérarchie WMO est créée de
            // façon SYNCHRONE ici, aucune raison de dépendre de la
            // propagation pour ce chemin.
            render_layers.clone(),
        ))
        .id();

    attacher_groupes_wmo(commands, model, root_entity, &render_layers, true, name_set);

    root_entity
}

/// TSK-319 (portage Quest3Debug, ex-TSK-010/DEC-013 et DEC-014) : culling
/// indoor/outdoor des groupes WMO -- un groupe intérieur (`is_indoor`) n'est
/// visible que lorsque la caméra se trouve réellement DANS sa boîte
/// englobante monde. Sans ça, un donjon complet (couloirs souterrains
/// creusés dans la montagne, ex. Gnomeregan) reste rendu en permanence même
/// vu de l'extérieur, et apparaît comme un bloc rocheux déchiqueté flottant
/// en l'air. Option retenue : containment AABB (bon marché, cf. DEC-014)
/// plutôt qu'un vrai graphe de portails MOPT/MOPR (précision maximale mais
/// coûteux à implémenter -- objectif futur, voir DEC-014). Hystérésis
/// (marge de sortie > marge d'entrée) pour éviter le scintillement pile à
/// la frontière. Les groupes non-indoor (façade extérieure/toit) restent
/// toujours visibles.
///
/// TSK-320 (mode Dual) devra adapter la requête caméra ci-dessous (une
/// seule `Camera3d` aujourd'hui -- pipeline unique) pour cibler la bonne
/// caméra une fois le split-screen introduit.
pub fn wmo_indoor_culling_system(
    camera_q: Query<&GlobalTransform, (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    mut groups_q: Query<(&GlobalTransform, &WmoGroupEntity, &mut Visibility)>,
) {
    let Ok(cam_gt) = camera_q.single() else {
        return;
    };
    let cam_pos = cam_gt.translation();

    const MARGIN_ENTER: f32 = 0.0;
    const MARGIN_EXIT: f32 = 1.5;
    let distance_apparition = distance_d_apparition_des_interieurs();

    for (group_gt, group, mut vis) in groups_q.iter_mut() {
        // TSK-764 (essai) : `QUEST3D_MASQUER_GROUPE=133,135` cache ces groupes WMO (indices), pour isoler les formes parasites.
        // TSK-917 : lue une fois (elle l'etait pour chaque groupe a chaque trame).
        if groupes_masques().contains(&group.group_index) {
            if *vis != Visibility::Hidden { *vis = Visibility::Hidden; }
            continue;
        }
        // Garde-fou WoWee n°2 : un groupe à la fois `is_indoor` ET
        // `is_outdoor` (passage couvert, hall d'un tronc d'arbre géant,
        // auvent...) doit rester TOUJOURS visible -- il ne s'agit pas d'une
        // véritable pièce fermée, et le containment AABB (trop grossier pour
        // ces formes hybrides) le ferait disparaître à tort. Philosophie
        // WoWee : en cas de doute, toujours montrer plus plutôt que cacher à
        // tort.
        if !group.is_indoor || group.is_outdoor {
            if *vis != Visibility::Inherited {
                *vis = Visibility::Inherited;
            }
            continue;
        }

        // Le containment AABB n'est une bonne approximation d'une « pièce »
        // que pour des volumes de taille raisonnable. Pour un WMO géant
        // multi-groupe couvrant toute une ville (ex. Darnassus/l'Arbre-Monde,
        // 104 groupes, certains tronçons de tronc/branche larges de
        // dizaines de mètres), la boîte d'un seul groupe peut englober une
        // zone bien plus grande qu'une vraie pièce fermée -- garde-fou peu
        // coûteux : au-delà de ce seuil, ne pas risquer de masquer à tort.
        const MAX_CULLABLE_EXTENT: f32 = 40.0;
        let local_extent = group.bounding_box_max - group.bounding_box_min;
        if local_extent.x > MAX_CULLABLE_EXTENT || local_extent.y > MAX_CULLABLE_EXTENT || local_extent.z > MAX_CULLABLE_EXTENT {
            if *vis != Visibility::Inherited {
                *vis = Visibility::Inherited;
            }
            continue;
        }

        let (world_min, world_max) = wmo_group_world_aabb(group_gt, group.bounding_box_min, group.bounding_box_max);

        // TSK-351 / DEC-014 : Philosophie Blizzard / WoWee : Toujours afficher plus plutôt que moins.
        // À proximité d'un bâtiment, les portes et fenêtres ouvertes doivent laisser voir
        // l'intérieur de la pièce sans coupure visuelle abrupte.
        // TSK-917 : la distance se mesure au bord de la boite, pas a son centre -- devant l'entree
        // d'une grande caverne ou d'une maison profonde, le centre est a plus de 60 m et l'interieur
        // n'apparaissait qu'une fois dedans. Seuil `QUEST3D_INTERIEUR_DISTANCE` (150 m), avec une
        // hysteresis de 20 % pour ne pas scintiller a la limite.
        let currently_visible = *vis != Visibility::Hidden;
        let margin = if currently_visible { MARGIN_EXIT } else { MARGIN_ENTER };
        let inside = point_in_aabb_with_margin(cam_pos, world_min, world_max, margin);
        let seuil = if currently_visible { distance_apparition * 1.2 } else { distance_apparition };
        let nearby = distance_au_pave(cam_pos, world_min, world_max) < seuil;

        let new_vis = if inside || nearby { Visibility::Inherited } else { Visibility::Hidden };
        if *vis != new_vis {
            *vis = new_vis;
        }
    }
}

/// Transforme les 8 coins d'une boîte englobante locale (espace du groupe,
/// avant `Transform`) en une boîte englobante monde (AABB alignée sur les
/// axes, conservatrice si le WMO est tourné).
fn wmo_group_world_aabb(gt: &GlobalTransform, local_min: Vec3, local_max: Vec3) -> (Vec3, Vec3) {
    let corners = [
        Vec3::new(local_min.x, local_min.y, local_min.z),
        Vec3::new(local_min.x, local_min.y, local_max.z),
        Vec3::new(local_min.x, local_max.y, local_min.z),
        Vec3::new(local_min.x, local_max.y, local_max.z),
        Vec3::new(local_max.x, local_min.y, local_min.z),
        Vec3::new(local_max.x, local_min.y, local_max.z),
        Vec3::new(local_max.x, local_max.y, local_min.z),
        Vec3::new(local_max.x, local_max.y, local_max.z),
    ];

    let mut world_min = Vec3::splat(f32::MAX);
    let mut world_max = Vec3::splat(f32::MIN);
    for corner in corners {
        let p = gt.transform_point(corner);
        world_min = world_min.min(p);
        world_max = world_max.max(p);
    }
    (world_min, world_max)
}

/// TSK-917 : distance (yards de scene) au bord de la boite d'un groupe interieur en deca de
/// laquelle il est affiche ; `QUEST3D_INTERIEUR_DISTANCE`, 150 par defaut.
fn distance_d_apparition_des_interieurs() -> f32 {
    static CACHE: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *CACHE.get_or_init(|| {
        quest3d_plateforme::env::var("QUEST3D_INTERIEUR_DISTANCE")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v >= 0.0)
            .unwrap_or(150.0)
    })
}

/// TSK-764 : indices des groupes masques par `QUEST3D_MASQUER_GROUPE`, lus une fois.
fn groupes_masques() -> &'static [usize] {
    static CACHE: std::sync::OnceLock<Vec<usize>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        quest3d_plateforme::env::var("QUEST3D_MASQUER_GROUPE")
            .map(|l| l.split(',').filter_map(|g| g.trim().parse::<usize>().ok()).collect())
            .unwrap_or_default()
    })
}

/// Distance d'un point au pave `[min, max]` (0 a l'interieur).
fn distance_au_pave(point: Vec3, min: Vec3, max: Vec3) -> f32 {
    (point.clamp(min, max) - point).length()
}

fn point_in_aabb_with_margin(point: Vec3, min: Vec3, max: Vec3, margin: f32) -> bool {
    point.x >= min.x - margin
        && point.x <= max.x + margin
        && point.y >= min.y - margin
        && point.y <= max.y + margin
        && point.z >= min.z - margin
        && point.z <= max.z + margin
}

/// Nettoie et normalise le chemin d'accès d'un modèle WMO
pub fn clean_wmo_path(raw: &str) -> String {
    raw.trim().replace('/', "\\")
}

// ============================================================================
// Tests unitaires
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[cfg(feature = "cata")]
    /// TSK-1222 E4 : les WMO 4.4 (groupes `GFID`, textures `MOMT` et doodads `MODI` par FileDataID) de la
    /// tuile du Comte-de-l'Or se preparent en entier depuis le CASC seul. Saute sans `QUEST3D_CASC_CLIENT`.
    #[test]
    fn tsk1222_wmo_cata_depuis_le_casc() {
        let Some(casc) = quest3d_donnees_cata::client_cata_de_test() else { return };
        let set = quest3d_donnees_cata::ouvrir(Path::new(&casc)).expect("CASC");
        let tuile = crate::adt_loader::load_adt_tile_from_set(&set, "Azeroth", 32, 48, 0.0, 0.0).expect("Azeroth_32_48");
        assert!(!tuile.modf_placements.is_empty());
        let mut noms: Vec<_> = tuile.modf_placements.iter().map(|w| clean_wmo_path(&w.name)).collect();
        noms.dedup();
        for nom in noms {
            let p = prechauffer_wmo(&set, &nom).unwrap_or_else(|| panic!("{nom} : WMO illisible"));
            let doodads_sans_fichier = p.root.doodad_placements.iter().filter(|d| !set.has_file(&d.model_path)).count();
            // Seules les textures des batches sont decodees (un materiau inutilise ne compte pas).
            let textures: std::collections::BTreeSet<_> = p.groupes.iter().flat_map(|g| g.batch_geos.iter()).map(|b| b.texture_path.trim().to_ascii_lowercase().replace('/', "\\")).filter(|t| !t.is_empty()).collect();
            println!(
                "{nom} : {}/{} groupes, {} textures distinctes ({} decodees), {} doodads internes ({doodads_sans_fichier} sans fichier)",
                p.groupes.len(), p.root.header.n_groups, textures.len(), p.images.len(), p.root.doodad_placements.len()
            );
            assert_eq!(p.groupes.len(), p.root.header.n_groups as usize, "{nom} : groupes manquants");
            let non_decodees: Vec<_> = textures.iter().filter(|t| !p.images.iter().any(|(k, _)| k == *t)).collect();
            assert!(non_decodees.is_empty(), "{nom} : textures de batch non decodees {non_decodees:?}");
            assert_eq!(doodads_sans_fichier, 0, "{nom} : doodads internes non resolus");
        }
    }

    /// TSK-917 : la distance au pave est nulle dedans et mesuree au bord dehors.
    #[test]
    fn la_distance_au_pave_se_mesure_au_bord() {
        let (min, max) = (Vec3::new(-10.0, 0.0, -10.0), Vec3::new(10.0, 5.0, 10.0));
        assert_eq!(distance_au_pave(Vec3::new(0.0, 2.0, 0.0), min, max), 0.0);
        assert_eq!(distance_au_pave(Vec3::new(40.0, 2.0, 0.0), min, max), 30.0);
        assert!((distance_au_pave(Vec3::new(13.0, 2.0, 14.0), min, max) - 5.0).abs() < 1e-5);
    }

    #[test]
    fn test_clean_wmo_path() {
        assert_eq!(
            clean_wmo_path("World/wmo/Azeroth/Buildings/Stormwind/Stormwind.wmo"),
            "World\\wmo\\Azeroth\\Buildings\\Stormwind\\Stormwind.wmo"
        );
        assert_eq!(
            clean_wmo_path("  world\\wmo\\dungeon\\subway\\subway.wmo  "),
            "world\\wmo\\dungeon\\subway\\subway.wmo"
        );
    }

    #[test]
    fn test_build_bevy_mesh_from_batch_geometry() {
        let batch_geo = WmoBatchGeometry {
            material_id: 0,
            blend_mode: 0,
            texture_path: "Textures\\Brick.blp".to_string(),
            is_two_sided: false,
            is_unlit: false,
            indices: vec![0, 1, 2],
            vertices: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0]],
            uvs: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
            colors: Some(vec![
                [1.0, 1.0, 1.0, 1.0],
                [1.0, 0.0, 0.0, 1.0],
                [0.0, 1.0, 0.0, 1.0],
            ]),
        };

        let mesh = build_bevy_mesh(&batch_geo);
        assert_eq!(mesh.primitive_topology(), PrimitiveTopology::TriangleList);
        assert!(mesh.attribute(Mesh::ATTRIBUTE_POSITION).is_some());
        assert!(mesh.attribute(Mesh::ATTRIBUTE_NORMAL).is_some());
        assert!(mesh.attribute(Mesh::ATTRIBUTE_UV_0).is_some());
        assert_eq!(mesh.indices().unwrap().len(), 3);
    }

    #[test]
    fn test_extract_group_collider_and_avian_trimesh() {
        let mut buffer = Vec::new();

        // 1. MVER
        buffer.extend_from_slice(b"MVER");
        buffer.extend_from_slice(&4u32.to_le_bytes());
        buffer.extend_from_slice(&17u32.to_le_bytes());

        // Contenu du sous-chunk MOGP
        let mut mogp_body = Vec::new();

        // MOGP Header (68 bytes)
        let header = [0u8; 68];
        mogp_body.extend_from_slice(&header);

        // MOPY (2 triangles : 1 collision, 1 détail sans collision)
        mogp_body.extend_from_slice(b"MOPY");
        mogp_body.extend_from_slice(&4u32.to_le_bytes());
        mogp_body.push(quest3d_formats::wmo::WmoPolygonFlags::FLAG_COLLISION | quest3d_formats::wmo::WmoPolygonFlags::FLAG_RENDER);
        mogp_body.push(0);
        mogp_body.push(quest3d_formats::wmo::WmoPolygonFlags::FLAG_DETAIL);
        mogp_body.push(0);

        // MOVI (6 indices = 2 triangles)
        mogp_body.extend_from_slice(b"MOVI");
        mogp_body.extend_from_slice(&12u32.to_le_bytes());
        mogp_body.extend_from_slice(&0u16.to_le_bytes());
        mogp_body.extend_from_slice(&1u16.to_le_bytes());
        mogp_body.extend_from_slice(&2u16.to_le_bytes());
        mogp_body.extend_from_slice(&2u16.to_le_bytes());
        mogp_body.extend_from_slice(&3u16.to_le_bytes());
        mogp_body.extend_from_slice(&0u16.to_le_bytes());

        // MOVT (4 sommets)
        mogp_body.extend_from_slice(b"MOVT");
        mogp_body.extend_from_slice(&48u32.to_le_bytes());
        for pos in &[[0.0f32, 0.0, 0.0], [5.0, 0.0, 0.0], [5.0, 5.0, 0.0], [0.0, 5.0, 0.0]] {
            mogp_body.extend_from_slice(&pos[0].to_le_bytes());
            mogp_body.extend_from_slice(&pos[1].to_le_bytes());
            mogp_body.extend_from_slice(&pos[2].to_le_bytes());
        }

        // MOGP Chunk englobant
        buffer.extend_from_slice(b"MOGP");
        buffer.extend_from_slice(&(mogp_body.len() as u32).to_le_bytes());
        buffer.extend_from_slice(&mogp_body);

        let group = WmoGroup::parse(&buffer).expect("Parsing WMO Group synthétique");
        let collider_opt = extract_group_collider(&group);
        assert!(collider_opt.is_some(), "Le groupe doit produire un collider Avian 3D");
    }

    #[test]
    fn test_wmo_cache_synthetic_load_from_bytes() {
        // 1. Construction d'un Root WMO synthétique
        let mut root_buf = Vec::new();
        root_buf.extend_from_slice(b"MVER");
        root_buf.extend_from_slice(&4u32.to_le_bytes());
        root_buf.extend_from_slice(&17u32.to_le_bytes());

        root_buf.extend_from_slice(b"MOHD");
        root_buf.extend_from_slice(&64u32.to_le_bytes());
        let mut mohd = [0u8; 64];
        mohd[0..4].copy_from_slice(&1u32.to_le_bytes()); // 1 matériau
        mohd[4..8].copy_from_slice(&1u32.to_le_bytes()); // 1 groupe
        root_buf.extend_from_slice(&mohd);

        let tex_str = b"Textures\\Wood.blp\0";
        root_buf.extend_from_slice(b"MOTX");
        root_buf.extend_from_slice(&(tex_str.len() as u32).to_le_bytes());
        root_buf.extend_from_slice(tex_str);

        root_buf.extend_from_slice(b"MOMT");
        root_buf.extend_from_slice(&64u32.to_le_bytes());
        let mut momt = [0u8; 64];
        momt[12..16].copy_from_slice(&0u32.to_le_bytes()); // texture 0
        root_buf.extend_from_slice(&momt);

        root_buf.extend_from_slice(b"MOGN");
        root_buf.extend_from_slice(&6u32.to_le_bytes());
        root_buf.extend_from_slice(b"Room\0\0");

        root_buf.extend_from_slice(b"MOGI");
        root_buf.extend_from_slice(&32u32.to_le_bytes());
        let mogi = [0u8; 32];
        root_buf.extend_from_slice(&mogi);

        // 2. Construction d'un Group WMO synthétique
        let mut grp_buf = Vec::new();
        grp_buf.extend_from_slice(b"MVER");
        grp_buf.extend_from_slice(&4u32.to_le_bytes());
        grp_buf.extend_from_slice(&17u32.to_le_bytes());

        let mut mogp_body = Vec::new();
        let header = [0u8; 68];
        mogp_body.extend_from_slice(&header);

        mogp_body.extend_from_slice(b"MOPY");
        mogp_body.extend_from_slice(&2u32.to_le_bytes());
        mogp_body.push(quest3d_formats::wmo::WmoPolygonFlags::FLAG_COLLISION | quest3d_formats::wmo::WmoPolygonFlags::FLAG_RENDER);
        mogp_body.push(0);

        mogp_body.extend_from_slice(b"MOVI");
        mogp_body.extend_from_slice(&6u32.to_le_bytes());
        mogp_body.extend_from_slice(&0u16.to_le_bytes());
        mogp_body.extend_from_slice(&1u16.to_le_bytes());
        mogp_body.extend_from_slice(&2u16.to_le_bytes());

        mogp_body.extend_from_slice(b"MOVT");
        mogp_body.extend_from_slice(&36u32.to_le_bytes());
        for pos in &[[0.0f32, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 2.0, 0.0]] {
            mogp_body.extend_from_slice(&pos[0].to_le_bytes());
            mogp_body.extend_from_slice(&pos[1].to_le_bytes());
            mogp_body.extend_from_slice(&pos[2].to_le_bytes());
        }

        mogp_body.extend_from_slice(b"MOBA");
        mogp_body.extend_from_slice(&24u32.to_le_bytes());
        let mut moba = [0u8; 24];
        moba[12..16].copy_from_slice(&0u32.to_le_bytes()); // start_index = 0
        moba[16..18].copy_from_slice(&3u16.to_le_bytes()); // index_count = 3
        moba[23] = 0; // material_id = 0
        mogp_body.extend_from_slice(&moba);

        grp_buf.extend_from_slice(b"MOGP");
        grp_buf.extend_from_slice(&(mogp_body.len() as u32).to_le_bytes());
        grp_buf.extend_from_slice(&mogp_body);

        let mut cache = WmoModelCache::default();
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();

        let model = cache
            .load_wmo_from_bytes(
                &root_buf,
                &[&grp_buf],
                "Buildings\\TestBuilding.wmo",
                &mut meshes,
                &mut materials,
                &mut images,
            )
            .expect("Chargement WMO synthétique depuis buffers");

        assert_eq!(model.groups.len(), 1);
        assert_eq!(model.groups[0].batches.len(), 1);
        assert!(model.groups[0].collider.is_some());
    }

    #[test]
    fn test_nightelfabbey_wmo_texture_loading() {
        let wotlk_data = quest3d_mpq::chemin_du_client_de_test();
        let wotlk_enus = quest3d_mpq::chemin_enus_du_client_de_test();
        if !Path::new(wotlk_data).existe() {
            return;
        }
        let mpq_set = MpqSet::open(wotlk_data, &[wotlk_enus]).expect("Ouverture MpqSet WotLK");
        let mut cache = WmoModelCache::with_mpq_set(Arc::new(mpq_set));
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();

        let wmo_path = r"WORLD\WMO\KALIMDOR\BUILDINGS\NIGHTELFABBEY\NIGHTELFABBEY.WMO";
        if let Some(wmo_model) = cache.get_or_load_wmo(wmo_path, &mut meshes, &mut materials, &mut images) {
            assert!(!wmo_model.groups.is_empty(), "NIGHTELFABBEY doit avoir des groupes");
            for group in &wmo_model.groups {
                for batch in &group.batches {
                    let mesh = meshes.get(&batch.0).expect("mesh");
                    // TSK-926 : seuls les groupes interieurs portent leurs MOCV ; dehors, le PBR seul.
                    if !(group.is_indoor && !group.is_outdoor) {
                        assert!(mesh.attribute(Mesh::ATTRIBUTE_COLOR).is_none(), "Pas d'attribut de couleur écrasant le PBR");
                    }
                    let mat = materials.get(&batch.1).expect("mat");
                    assert!(mat.base_color_texture.is_some(), "Le matériau du batch WMO doit avoir une texture");
                }
            }
        }
    }

    #[test]
    fn test_real_wotlk_wmo_cache_loading() {
        let wotlk_data = quest3d_mpq::chemin_du_client_de_test();
        let wotlk_enus = quest3d_mpq::chemin_enus_du_client_de_test();

        if !Path::new(wotlk_data).existe() {
            eprintln!("Dossier WotLK non trouvé sur ce poste, test réel ignoré");
            return;
        }

        let mpq_set = MpqSet::open(wotlk_data, &[wotlk_enus]).expect("Ouverture MpqSet WotLK");
        let mut cache = WmoModelCache::with_mpq_set(Arc::new(mpq_set));

        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();

        let test_wmos = [
            r"World\wmo\Azeroth\Buildings\Stormwind\Stormwind.wmo",
            r"World\wmo\Azeroth\Buildings\Goldshire_Inn\Goldshire_Inn.wmo",
        ];

        let mut loaded_any = false;
        for wmo_path in &test_wmos {
            if let Some(model) = cache.get_or_load_wmo(wmo_path, &mut meshes, &mut materials, &mut images) {
                loaded_any = true;
                println!(
                    "WMO '{}' chargé avec succès : {} groupes, {} matériaux",
                    model.model_path,
                    model.groups.len(),
                    model.root.materials.len()
                );
                assert!(!model.groups.is_empty());
                let total_batches: usize = model.groups.iter().map(|g| g.batches.len()).sum();
                println!("  -> Total des sous-maillages créés : {}", total_batches);
                assert!(total_batches > 0);
            }
        }

        assert!(loaded_any, "Au moins un WMO réel WotLK doit être chargé");
    }

    /// TSK-319 (portage Quest3Debug, ex-TSK-010/DEC-013/DEC-014) : logique
    /// pure de containment AABB + hystérésis utilisée par
    /// `wmo_indoor_culling_system`.
    #[test]
    fn test_point_in_aabb_with_margin() {
        let min = Vec3::new(-5.0, 0.0, -5.0);
        let max = Vec3::new(5.0, 3.0, 5.0);

        assert!(point_in_aabb_with_margin(Vec3::ZERO, min, max, 0.0), "le centre doit être dedans");
        assert!(!point_in_aabb_with_margin(Vec3::new(10.0, 1.0, 0.0), min, max, 0.0), "loin dehors doit être exclu");

        let just_outside = Vec3::new(5.8, 1.0, 0.0);
        assert!(!point_in_aabb_with_margin(just_outside, min, max, 0.0), "entrée stricte : pas de marge");
        assert!(point_in_aabb_with_margin(just_outside, min, max, 1.5), "sortie avec hystérésis : marge de 1.5");
    }

    /// TSK-319 (ex-TSK-010) : la boîte englobante monde doit suivre une
    /// rotation du WMO (translation + rotation 90° autour de Y) sans se
    /// rétrécir de façon incorrecte.
    #[test]
    fn test_wmo_group_world_aabb_follows_transform() {
        let gt = GlobalTransform::from(
            Transform::from_translation(Vec3::new(100.0, 0.0, 50.0)).with_rotation(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2)),
        );
        let local_min = Vec3::new(-2.0, 0.0, -2.0);
        let local_max = Vec3::new(2.0, 4.0, 2.0);

        let (world_min, world_max) = wmo_group_world_aabb(&gt, local_min, local_max);

        let center = (world_min + world_max) / 2.0;
        assert!((center - Vec3::new(100.0, 2.0, 50.0)).length() < 0.01, "centre attendu proche de (100,2,50), obtenu {center:?}");
        assert!(world_max.x - world_min.x > 3.9);
        assert!(world_max.z - world_min.z > 3.9);
    }
}
