//! Module de chargement natif des modèles M2 et Skin depuis les archives MPQ pour Quest3D.
//! TSK-247 : Résolution DBC, extraction de géométrie complète Bevy Mesh, décodage des textures BLP
//! et génération de colliders trimesh natifs Avian3D.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::collections::HashMap;
use std::sync::Arc;

use avian3d::prelude::Collider;
use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::mesh::{Indices, PrimitiveTopology};

use quest3d_formats::blp::BlpImage;
use quest3d_formats::dbc::DbcTable;
use quest3d_formats::m2::{BlendingMode, FullMeshGeometry, M2BoundingBox, M2CollisionMesh, M2Model, M2Skin};
use quest3d_mpq::MpqSet;

/// Modèle M2 chargé et instancié pour le moteur de rendu Bevy et le moteur physique Avian3D.
#[derive(Clone, Debug)]
#[allow(dead_code)]
#[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
pub struct LoadedM2Model {
    pub mesh: Handle<Mesh>,
    pub material: Handle<StandardMaterial>,
    pub collider: Option<Collider>,
    pub bounding_box: M2BoundingBox,
    pub bounding_sphere_radius: f32,
    #[allow(dead_code)]
    /// TSK-290 : hiérarchie d'os (vide si le mesh n'a pas d'attributs de
    /// squelettage) -- indispensable pour attacher un `SkinnedMesh` même
    /// sur ce chemin "statique", faute de quoi Bevy spécialise le pipeline
    /// PBR en mode skinned (basé sur le layout du mesh, cf.
    /// `bevy_pbr::render::mesh::is_skinned`) alors qu'aucun composant
    /// `SkinnedMesh` n'est jamais attaché sur ce chemin -- panic wgpu
    /// garanti ("skinned_mesh_layout ... Expected entry with binding 1 not
    /// found") dès la première frame de rendu.
    pub joints: Vec<crate::m2_anim_loader::M2JointNode>,
    /// TSK-1153 : personnage HD de Forever (peau composee par le chargeur, pas par l'atlas CharSections).
    pub hd: bool,
    /// TSK-945 : lumieres du modele, posees sur le decor place.
    pub lights: Vec<quest3d_formats::m2::M2Light>,
    /// TSK-319 (portage Quest3Debug, ex-TSK-009/DEC-013) : découpage
    /// multi-matériaux du modèle -- un couple (mesh, matériau) par batch de
    /// skin (`M2SkinBatch`), chacun résolvant SA PROPRE texture via
    /// `texture_lookup_table`. Sans ça, un modèle avec plusieurs textures
    /// (tronc + branches + feuillage, ex. les arbres génériques vanilla)
    /// affichait la texture du PREMIER batch appliquée à tout le mesh
    /// combiné (`mesh`/`material` ci-dessus, conservés pour la géométrie de
    /// collision et en repli si `parts` est vide). Vide si le modèle n'a
    /// qu'un seul batch/texture (cas WotLK+ le plus courant).
    pub parts: Vec<(Handle<Mesh>, Handle<StandardMaterial>)>,
    /// TSK-426 : type de texture M2 (`texture_type`) pour chaque partie de `parts` (ex: 1=Body, 6=Hair, 8=SkinExtra, 2=Cape)
    pub part_texture_types: Vec<Option<u32>>,
    /// TSK-1066 : par partie, le maillage sans ses halos et les halos des os panneaux (maillage,
    /// pivot dans le repere du M2) ; `None` sans panneau. Aligne sur `parts`.
    pub panneaux: Vec<Option<(Handle<Mesh>, Vec<(Handle<Mesh>, [f32; 3], [f32; 3], u32)>)>>,
}

/// Informations détaillées d'apparence et d'équipement d'un PNJ humanoïde depuis `CreatureDisplayInfoExtra.dbc`.
#[derive(Clone, Debug, Default)]
pub struct HumanoidExtraInfo {
    pub race_id: u8,
    pub sex_id: u8,
    pub skin_id: u8,
    pub face_id: u8,
    pub hair_style_id: u8,
    pub hair_color_id: u8,
    pub facial_hair_id: u8,
    pub equipped_display_ids: [Option<u32>; 19],
    pub cape_display_id: Option<u32>,
    /// TSK-1261 : texture precomposee du PNJ (`BakeName`, colonne 20 ; `fdid:<n>` pour un client 4.4).
    /// Repli quand l'atlas composite est impossible (client 4.4 sans `CharSections`).
    pub bake: String,
}

impl HumanoidExtraInfo {
    /// TSK-1418 : colonnes 1 à 7 de `CreatureDisplayInfoExtra.dbc`, nommées.
    pub fn personnalisation(&self) -> quest3d_char::Personnalisation {
        quest3d_char::Personnalisation {
            race: self.race_id,
            sexe: self.sex_id,
            peau: self.skin_id,
            visage: self.face_id,
            coiffure: self.hair_style_id,
            couleur_cheveux: self.hair_color_id,
            pilosite: self.facial_hair_id,
        }
    }
}

/// TSK-1040 : une ligne d'`Item.dbc` 3.3.5a (ID, Class, Subclass, SoundOverride, Material,
/// DisplayInfoID, InventoryType, SheatheType).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ObjetDbc {
    pub display_id: u32,
    pub classe: u32,
    pub sous_classe: u32,
    pub emplacement: u32,
}

/// Lit `Item.dbc` ; une table a moins de 7 champs (autre version) ne donne rien plutot que des
/// affichages lus a la mauvaise colonne.
pub fn lire_objets_dbc(table: &DbcTable) -> HashMap<u32, ObjetDbc> {
    let mut objets = HashMap::new();
    if table.field_count < 7 {
        return objets;
    }
    for i in 0..table.record_count {
        if let Some(row) = table.get_row_by_index(i) {
            objets.insert(
                row.get_u32(0),
                ObjetDbc { display_id: row.get_u32(5), classe: row.get_u32(1), sous_classe: row.get_u32(2), emplacement: row.get_u32(6) },
            );
        }
    }
    objets
}

/// Cache global et chargeur de modèles M2 / Skin natifs MPQ.
#[derive(Resource)]
#[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
pub struct M2ModelCache {
    pub mpq_set: Option<Arc<MpqSet>>,
    pub display_info_table: Option<DbcTable>,
    pub model_data_table: Option<DbcTable>,
    pub display_id_to_model: HashMap<u32, (String, Option<String>)>,
    /// TSK-1179 : peaux 2 et 3 (`Skin2`/`Skin3` de `CreatureDisplayInfo`, lots de type 12 et 13),
    /// par (modele, peau 1) : la peau 1 reste `tex_override` dans tout le chargeur.
    pub peaux_2_et_3: HashMap<(String, String), [String; 2]>,
    pub display_id_to_extra_id: HashMap<u32, u32>,
    pub humanoid_extra_info: HashMap<u32, HumanoidExtraInfo>,
    /// TSK-1040 : `Item.dbc` du client, entree d'objet -> affichage et nature. Les armes des creatures
    /// (`UNIT_VIRTUAL_ITEM_SLOT_ID`) sont des entrees ; le client d'origine les resout par cette table,
    /// sans requete au serveur (WoWee `tryAttachCreatureVirtualWeapons`).
    pub objets_dbc: HashMap<u32, ObjetDbc>,
    pub char_sections_index: Option<crate::char_composite::CharSectionsIndex>,
    pub item_display_index: Option<crate::char_composite::ItemDisplayInfoIndex>,
    /// TSK-366 : sélection du geoset actif de cheveux/pilosité faciale (filtrage des
    /// variantes M2 superposées).
    pub char_geoset_index: Option<crate::char_composite::CharGeosetIndex>,
    pub gameobject_display_to_model: HashMap<u32, String>,
    /// TSK-756 C03 : display_id -> chemin d'un `.wmo` (bateaux et zeppelins de transport). Ces
    /// objets ne sont pas des M2 : les ranger dans `gameobject_display_to_model` leur ajoutait
    /// un `.m2` et le chargement echouait.
    pub gameobject_display_to_wmo: HashMap<u32, String>,
    pub models: HashMap<String, LoadedM2Model>,
    pub meshes: HashMap<String, Handle<Mesh>>,
    /// TSK-1061 : M2 animes deja lus, analyses et leur squelette (doigts marques), par chemin
    /// normalise : chaque creature relisait et decompressait son M2 dans les MPQ (30 a 70 ms).
    pub animes_lus: HashMap<String, (M2Model, Vec<u8>, Vec<crate::m2_anim_loader::M2JointNode>)>,
    /// TSK-1066 : decoupe des halos par partie (meme cle que `meshes`).
    pub panneaux_des_parties: HashMap<String, Option<(Handle<Mesh>, Vec<(Handle<Mesh>, [f32; 3], [f32; 3], u32)>)>>,
    pub textures: HashMap<String, Handle<Image>>,
    pub materials: HashMap<String, Handle<StandardMaterial>>,
    pub colliders: HashMap<String, Option<Collider>>,
    /// TSK-293 (perf) : variante "dé-skinnée" (sans `ATTRIBUTE_JOINT_INDEX`/`WEIGHT`)
    /// d'un mesh skinné, pour les usages purement décoratifs/statiques
    /// (`placements.rs`) qui ne joueront jamais d'animation -- construite une
    /// seule fois par mesh source (clé = `AssetId<Mesh>` du mesh skinné
    /// original) plutôt que de reconstruire un squelette complet
    /// (`build_m2_skeleton`, plusieurs entités ECS) à CHAQUE instance placée
    /// dans le monde (des centaines pour un modèle d'arbre commun).
    pub static_variant_cache: HashMap<bevy::asset::AssetId<Mesh>, Handle<Mesh>>,
    /// TSK-840 : matériaux dont les UV défilent ou tournent (cascades, fontaines, portails) -> leur animation.
    pub animations_uv: HashMap<bevy::asset::AssetId<StandardMaterial>, quest3d_formats::m2::M2UvAnimation>,
    /// TSK-1188 : materiaux dont l'opacite est animee (alpha de couleur, poids de transparence) :
    /// fondus des effets de sorts, joues par instance (`effets_animes`).
    pub opacites_animees: HashMap<bevy::asset::AssetId<StandardMaterial>, OpaciteDuLot>,
    /// Produits purs prepares hors du thread principal (`prechauffer_m2`), cle = chemin normalise ;
    /// `None` = la preparation a echoue (le chargement synchrone echouera de meme, vite).
    /// Consommes par `load_m2_model_with_extra` a la premiere instanciation.
    pub prechauffes: HashMap<String, Option<M2Prechauffe>>,
    /// Textures BLP deja decodees (cle = celle de `textures`), en attente de leur `images.add`.
    pub images_decodees: HashMap<String, Image>,
    /// TSK-907 : nombre de tuiles posees qui referencent chaque modele (chemin normalise).
    pub references_de_tuiles: HashMap<String, u32>,
    /// TSK-907 : modeles que plus aucune tuile ne reference, du plus ancien au plus recent ;
    /// `evincer_les_dormants` libere les plus anciens au-dela d'un seuil.
    pub dormants: std::collections::VecDeque<String>,
}

/// Produits purs d'un modele M2 prepares hors du thread principal : lecture MPQ, parse, maillage,
/// collider trimesh et textures decodees. Il ne reste au thread principal que les `Assets::add`.
pub struct M2Prechauffe {
    pub m2: M2Model,
    pub skin: M2Skin,
    pub mesh: Mesh,
    pub collider: Option<Collider>,
    /// (cle de `M2ModelCache::textures`, image decodee)
    pub images: Vec<(String, Image)>,
}

/// TSK-1029 : images-cles des sequences externes (`<modele><id:04>-<variante:02>.anim`) dans les octets du `.m2`.
/// TSK-1222 : un `MD21` (Cataclysm 4.4 et suivants) est d'abord reduit a son bloc `MD20` : les decalages
/// des pistes y sont relatifs ; lus dans le fichier entier, ils tombaient 8 octets trop tot (corps tordus).
fn integrer_les_anims(m2: &M2Model, octets: &mut Vec<u8>, mpq: &MpqSet, norm_path: &str) {
    // shortcut: un MD21 qui aurait des `.anim` externes (chunk AFID) ne les lit pas ici (noms derives de
    // `fdid:<n>` introuvables) ; aucun des 219 M2 de creatures sondes du client 4.4.2 n'en a. A faire via
    // `personnage_hd::animations_afid` (comme le chemin Forever) si un client en a.
    if octets.starts_with(b"MD21") {
        *octets = quest3d_donnees_modernes::personnage_hd::bloc_md20(octets).to_vec();
    }
    let racine = if norm_path.to_ascii_lowercase().ends_with(".m2") { &norm_path[..norm_path.len() - 3] } else { norm_path };
    m2.integrer_les_anims_externes(octets, |id, variante| mpq.read(&format!("{racine}{id:04}-{variante:02}.anim")));
}

/// Prepare un modele M2 sans toucher au `World` : appelable depuis une `Task`. `tex_override` est
/// la texture forcee d'une creature (`tex_variation`), decodee en premier comme dans `load_m2_texture`.
pub fn prechauffer_m2(mpq: &MpqSet, model_path: &str, tex_override: Option<&str>) -> Option<M2Prechauffe> {
    let norm_path = normalize_m2_path(model_path);
    let m2_bytes = mpq.read(&norm_path)?;
    let m2 = M2Model::parse(&m2_bytes).ok()?;
    let skin = match m2.embedded_skin {
        Some(ref embedded) => embedded.clone(),
        None => M2Skin::parse(&mpq.read(&chemin_du_skin(&m2, &norm_path))?).ok()?,
    };
    let mesh = build_bevy_mesh(&m2.extract_full_geometry(&skin), !m2.bones.is_empty());
    let collider = m2.get_collision_mesh().and_then(|col_mesh| build_trimesh_collider(&col_mesh));

    // Memes candidats, dans le meme ordre, que `load_m2_texture` : le chargeur retrouve l'image
    // sous la premiere cle qui existe dans les MPQ, exactement celle qu'il aurait lue.
    let mut images: Vec<(String, Image)> = Vec::new();
    let mut listes: Vec<Vec<String>> = Vec::new();
    let effective_override = tex_override.or_else(|| default_character_skin_for_path(&norm_path));
    if let Some(ov) = effective_override.filter(|ov| !ov.is_empty()) {
        let mut candidates = vec![
            ov.to_string(),
            format!("{ov}.blp"),
            format!(r"Textures\BakedNpcTextures\{ov}"),
            format!(r"Textures\BakedNpcTextures\{ov}.blp"),
        ];
        if let Some(dir) = get_directory(&norm_path) {
            candidates.push(format!(r"{dir}\{ov}.blp"));
            candidates.push(format!(r"{dir}\{ov}"));
        }
        candidates.push(format!(r"Textures\{ov}.blp"));
        candidates.push(format!(r"Interface\Icons\{ov}.blp"));
        listes.push(candidates);
    }
    for tex in &m2.textures {
        if tex.filename.is_empty() {
            continue;
        }
        let mut candidates = vec![tex.filename.clone(), format!("{}.blp", tex.filename)];
        if let Some(dir) = get_directory(&norm_path) {
            candidates.push(format!(r"{dir}\{}", tex.filename));
            candidates.push(format!(r"{dir}\{}.blp", tex.filename));
        }
        listes.push(candidates);
    }
    for candidates in listes {
        for cand in candidates {
            let norm_cand = cand.replace('/', "\\");
            if images.iter().any(|(k, _)| *k == norm_cand) {
                break;
            }
            if let Some(blp_bytes) = mpq.read(&norm_cand) {
                if let Ok(blp) = BlpImage::parse(&blp_bytes) {
                    let image = image_m2(&blp, &norm_cand);
                    images.push((norm_cand, image));
                }
                break;
            }
        }
    }
    Some(M2Prechauffe { m2, skin, mesh, collider, images })
}

/// TSK-916 : de quoi composer hors du thread principal l'atlas de corps d'un humanoide et decoder
/// ses textures annexes (cheveux, `SkinExtra`, cape), exactement comme `build_m2_parts` le ferait.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ParamsAtlas {
    /// Chemin normalise du modele (dossier des candidats de textures, race deduite du chemin).
    pub norm_path: String,
    pub race: u8,
    pub sex: u8,
    pub skin: u8,
    pub face: u8,
    pub hair_style: u8,
    pub hair_color: u8,
    pub facial: u8,
    pub equipped: [Option<u32>; 19],
    pub cape: Option<u32>,
    /// Atlas par defaut d'un humanoide sans `CreatureDisplayInfoExtra` (TSK-366).
    pub defaut: bool,
}

impl ParamsAtlas {
    /// TSK-1418 : les sept choix de personnalisation, race telle que lue dans le DBC.
    pub fn personnalisation(&self) -> quest3d_char::Personnalisation {
        quest3d_char::Personnalisation {
            race: self.race,
            sexe: self.sex,
            peau: self.skin,
            visage: self.face,
            coiffure: self.hair_style,
            couleur_cheveux: self.hair_color,
            pilosite: self.facial,
        }
    }

    /// Cle de `M2ModelCache::textures` de l'atlas, identique a celle de `build_m2_parts`.
    pub fn cle(&self) -> String {
        if self.defaut {
            format!("npc_atlas_default_{}_{}", self.race, self.sex)
        } else {
            format!(
                "npc_atlas_{}_{}_{}_{}_{}_{}_{}_{:?}",
                self.race, self.sex, self.skin, self.face, self.hair_style, self.hair_color, self.facial, self.equipped
            )
        }
    }
}

/// TSK-916 : compose l'atlas et decode les textures annexes sans toucher au `World` ; chaque image
/// est rendue sous la cle que `build_m2_parts` / `load_m2_texture_named` consulteront.
pub fn prechauffer_atlas(
    mpq: &MpqSet,
    cs: &quest3d_char::CharSectionsIndex,
    id: &quest3d_char::ItemDisplayInfoIndex,
    p: &ParamsAtlas,
) -> Vec<(String, Image)> {
    let mut images = Vec::new();
    // TSK-1261 : sans CharSections (client 4.4), pas d'atlas noir : le chargement prend la texture precomposee.
    if mpq.est_un_client_moderne() {
        return images;
    }
    let deduite = deduce_race_and_gender_from_path(&p.norm_path);
    let atlas = if p.defaut {
        crate::char_composite::build_npc_composite_atlas(mpq, cs, id, quest3d_char::Personnalisation::par_defaut(p.race, p.sex), &[])
    } else {
        let race_effective = deduite.map(|(r, _)| r).unwrap_or(p.race);
        let personnalisation = quest3d_char::Personnalisation { race: race_effective, ..p.personnalisation() };
        crate::char_composite::build_npc_composite_atlas(mpq, cs, id, personnalisation, &p.equipped)
    };
    if let Some(mut img) = atlas {
        img.sampler = crate::texture_sampler::tiled_image_sampler();
        images.push((p.cle(), img));
    }
    if !p.defaut {
        let resolved = cs.resolve(p.personnalisation());
        for nom in [&resolved.hair, &texture_extra(&resolved)] {
            if !nom.is_empty() {
                images.extend(decoder_texture_nommee(mpq, nom, &p.norm_path));
            }
        }
        if let Some(cape) = p.cape.and_then(|d| id.get_cape_texture(d)).filter(|t| !t.is_empty()) {
            images.extend(decoder_texture_nommee(mpq, &quest3d_mpq::chemins_d_objet(cape, |n| vec![format!(r"Item\ObjectComponents\Cape\{n}.blp")])[0], &p.norm_path));
        }
    }
    images
}

/// TSK-1449 : texture « extra » de la peau (lots de type 8 : oreilles, machoire, sourcils...). `CharSections` ne la
/// nomme que pour les taurens ; les archives en ont une pour chaque peau des autres races, nommee comme elle
/// (`TrollFemaleSkin00_05.blp` -> `TrollFemaleSkin00_05_Extra.blp`), dont les UV collent a ces lots. Absente, le lot
/// reste saute (`build_m2_parts`).
fn texture_extra(r: &quest3d_char::ResolvedCharSections) -> String {
    match r.body_skin.len().checked_sub(4) {
        Some(n) if r.skin_extra.is_empty() && r.body_skin.get(n..).is_some_and(|e| e.eq_ignore_ascii_case(".blp")) => format!("{}_Extra.blp", &r.body_skin[..n]),
        _ => r.skin_extra.clone(),
    }
}

/// Memes candidats, dans le meme ordre, que `load_m2_texture_named` : la premiere cle existante.
fn decoder_texture_nommee(mpq: &MpqSet, tex_filename: &str, model_path: &str) -> Option<(String, Image)> {
    let mut candidates = vec![
        tex_filename.to_string(),
        format!("{tex_filename}.blp"),
        format!(r"Textures\BakedNpcTextures\{tex_filename}"),
        format!(r"Textures\BakedNpcTextures\{tex_filename}.blp"),
        format!(r"Textures\{tex_filename}"),
        format!(r"Textures\{tex_filename}.blp"),
    ];
    if let Some(dir) = get_directory(model_path) {
        candidates.push(format!(r"{dir}\{tex_filename}"));
        candidates.push(format!(r"{dir}\{tex_filename}.blp"));
    }
    for cand in candidates {
        let norm_cand = cand.replace('/', "\\");
        if let Some(blp_bytes) = mpq.read(&norm_cand) {
            return BlpImage::parse(&blp_bytes).ok().map(|blp| {
                let image = image_m2(&blp, &norm_cand);
                (norm_cand, image)
            });
        }
    }
    None
}

/// Image Bevy d'une texture M2 (sampler tuile : UV frequemment hors [0,1], TSK-319 ; chaine de
/// mipmaps et BC quand possible, TSK-924).
fn image_m2(blp: &BlpImage, chemin: &str) -> Image {
    crate::texture_sampler::image_depuis_blp_de(blp, chemin, crate::texture_sampler::tiled_image_sampler())
}

impl Default for M2ModelCache {
    fn default() -> Self {
        Self::new()
    }
}

/// TSK-932 : un seul test « modele de personnage » (`Character\...`, chemin deja normalise).
fn est_un_modele_de_personnage(norm_path: &str) -> bool {
    norm_path.len() >= 10 && norm_path[..10].eq_ignore_ascii_case("Character\\")
}

impl M2ModelCache {
    fn empty(mpq_set: Option<Arc<MpqSet>>) -> Self {
        Self {
            mpq_set,
            display_info_table: None,
            model_data_table: None,
            display_id_to_model: HashMap::new(),
            peaux_2_et_3: HashMap::new(),
            display_id_to_extra_id: HashMap::new(),
            humanoid_extra_info: HashMap::new(),
            objets_dbc: HashMap::new(),
            char_sections_index: None,
            item_display_index: None,
            char_geoset_index: None,
            gameobject_display_to_model: HashMap::new(),
            gameobject_display_to_wmo: HashMap::new(),
            models: HashMap::new(),
            meshes: HashMap::new(),
            panneaux_des_parties: HashMap::new(),
            animes_lus: HashMap::new(),
            textures: HashMap::new(),
            materials: HashMap::new(),
            colliders: HashMap::new(),
            static_variant_cache: HashMap::new(),
            animations_uv: HashMap::new(),
            opacites_animees: HashMap::new(),
            prechauffes: HashMap::new(),
            images_decodees: HashMap::new(),
            references_de_tuiles: HashMap::new(),
            dormants: std::collections::VecDeque::new(),
        }
    }

    /// Le modele s'instancie-t-il sans lecture MPQ (deja charge avec cette texture forcee, ou prechauffe) ?
    /// TSK-907 : une tuile posee reference ces modeles (chemins bruts, normalises ici).
    pub fn referencer<'a>(&mut self, chemins: impl IntoIterator<Item = &'a str>) {
        for c in chemins {
            let cle = normalize_m2_path(c);
            *self.references_de_tuiles.entry(cle.clone()).or_insert(0) += 1;
            self.dormants.retain(|d| *d != cle);
        }
    }

    /// TSK-907 : une tuile dechargee libere ces modeles ; a zero reference, le modele devient
    /// dormant (il reste charge tant que `evincer_les_dormants` ne le prend pas).
    pub fn liberer<'a>(&mut self, chemins: impl IntoIterator<Item = &'a str>) {
        for c in chemins {
            let cle = normalize_m2_path(c);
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

    /// TSK-907 : libere les modeles dormants les plus anciens au-dela de `max`, en retirant leurs
    /// maillage, collider, variante statique et entrees `models` ; les textures et materiaux,
    /// partages entre modeles, restent (Bevy les libere quand plus rien ne les tient). Rend le
    /// nombre de modeles evinces.
    pub fn evincer_les_dormants(&mut self, max: usize) -> usize {
        let mut evinces = 0;
        while self.dormants.len() > max {
            let Some(cle) = self.dormants.pop_front() else { break };
            if self.references_de_tuiles.contains_key(&cle) {
                continue;
            }
            let prefixe = format!("{cle}::");
            self.models.retain(|k, _| !k.starts_with(&prefixe));
            if let Some(mesh) = self.meshes.remove(&cle) {
                let id = mesh.id();
                self.static_variant_cache.retain(|k, v| *k != id && v.id() != id);
            }
            self.colliders.remove(&cle);
            self.prechauffes.remove(&cle);
            evinces += 1;
        }
        evinces
    }

    pub fn est_pret(&self, model_path: &str, tex_override: Option<&str>) -> bool {
        let norm_path = normalize_m2_path(model_path);
        self.models.contains_key(&format!("{norm_path}::{tex_override:?}")) || self.prechauffes.contains_key(&norm_path)
    }

    /// Depose le resultat d'un `prechauffer_m2` execute hors du thread principal.
    pub fn deposer_prechauffe(&mut self, model_path: &str, prechauffe: Option<M2Prechauffe>) {
        self.prechauffes.insert(normalize_m2_path(model_path), prechauffe);
    }

    /// TSK-916 : depose des textures decodees hors du thread principal (atlas et annexes).
    pub fn deposer_images(&mut self, images: Vec<(String, Image)>) {
        for (cle, image) in images {
            if !self.textures.contains_key(&cle) {
                self.images_decodees.entry(cle).or_insert(image);
            }
        }
    }

    /// TSK-916 : l'atlas est-il deja televerse ou decode ?
    pub fn atlas_pret(&self, cle: &str) -> bool {
        self.textures.contains_key(cle) || self.images_decodees.contains_key(cle)
    }

    /// TSK-916 : parametres de l'atlas que `build_m2_parts` composera pour ce modele et cette
    /// apparence ; `None` si le modele n'est pas un humanoide ou si les index DBC manquent.
    pub fn params_atlas(&self, model_path: &str, extra: Option<&HumanoidExtraInfo>) -> Option<ParamsAtlas> {
        if self.char_sections_index.is_none() || self.item_display_index.is_none() {
            return None;
        }
        let norm_path = normalize_m2_path(model_path);
        let is_humanoid_model = est_un_modele_de_personnage(&norm_path);
        match extra {
            Some(e) => Some(ParamsAtlas {
                norm_path,
                race: e.race_id,
                sex: e.sex_id,
                skin: e.skin_id,
                face: e.face_id,
                hair_style: e.hair_style_id,
                hair_color: e.hair_color_id,
                facial: e.facial_hair_id,
                equipped: e.equipped_display_ids,
                cape: e.cape_display_id,
                defaut: false,
            }),
            None if is_humanoid_model => {
                let (race, sex) = deduce_race_and_gender_from_path(&norm_path).unwrap_or((1, 0));
                Some(ParamsAtlas {
                    norm_path,
                    race,
                    sex,
                    skin: 0,
                    face: 0,
                    hair_style: 0,
                    hair_color: 0,
                    facial: 0,
                    equipped: [None; 19],
                    cape: None,
                    defaut: true,
                })
            }
            None => None,
        }
    }

    pub fn new() -> Self {
        let mut cache = Self::empty(None);
        cache.initialize_mpq_and_dbcs();
        cache
    }

    /// TSK-313 : cache alimenté par un `MpqSet` externe (montage filtré du mode
    /// `--data-source mpq` -- `backup-*.MPQ` exclues) au lieu du montage
    /// interne historique. Les DBCs créatures sont parsés depuis ce set, comme
    /// dans `initialize_mpq_and_dbcs`.
    pub fn with_mpq_set(mpq_set: Arc<MpqSet>) -> Self {
        let mut cache = Self::empty(Some(mpq_set));
        cache.load_dbcs();
        cache
    }

    /// TSK-293 (perf) : retourne un `Handle<Mesh>` sans attributs de
    /// squelettage pour un usage purement décoratif/statique -- évite
    /// d'avoir à attacher un `SkinnedMesh`/`AnimationPlayer` (coûteux en
    /// entités ECS) sur des placements qui ne joueront jamais d'animation
    /// (le balancement du vent est géré par un shader de matériau,
    /// `foliage.rs::apply_foliage_wind_material`, pas par les os). Mis en
    /// cache par mesh source : construit une seule fois par modèle, réutilisé
    /// pour toutes les instances placées ensuite.
    pub fn static_variant_of(&mut self, mesh: &Handle<Mesh>, meshes: &mut Assets<Mesh>) -> Handle<Mesh> {
        let Some(source) = meshes.get(mesh) else {
            return mesh.clone();
        };
        if source.attribute(Mesh::ATTRIBUTE_JOINT_INDEX).is_none() {
            // Déjà sans squelettage -- rien à faire.
            return mesh.clone();
        }
        if let Some(cached) = self.static_variant_cache.get(&mesh.id()) {
            return cached.clone();
        }
        let mut stripped = source.clone();
        stripped.remove_attribute(Mesh::ATTRIBUTE_JOINT_INDEX);
        stripped.remove_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT);
        let handle = meshes.add(stripped);
        self.static_variant_cache.insert(mesh.id(), handle.clone());
        handle
    }

    /// Recherche et monte les archives MPQ du client WoW WotLK, puis parse les DBCs nécessaires.
    fn initialize_mpq_and_dbcs(&mut self) {
        // TSK-319 (portage Quest3Debug, ex-TSK-009/DEC-013) : résolution
        // centralisée (Capybara/Turtle aligné sur le bake, fallback WotLK) --
        // voir `world_source::mpq_client_candidates`.
        let Some(main_dir) = crate::world_source::resolve_mpq_client_dir() else {
            warn!("M2ModelCache: Aucun répertoire de données MPQ trouvé.");
            return;
        };

        let mut extra_dirs = Vec::new();
        for loc in &["enUS", "frFR", "deDE", "esES", "ruRU"] {
            let loc_dir = main_dir.join(loc);
            if loc_dir.existe() && loc_dir.est_dossier() {
                extra_dirs.push(loc_dir);
            }
        }

        match MpqSet::open(&main_dir, &extra_dirs) {
            Ok(mpq) => {
                info!("M2ModelCache: {} archives MPQ montées avec succès", mpq.archive_count());
                self.mpq_set = Some(Arc::new(mpq));
                self.load_dbcs();
            }
            Err(e) => {
                warn!("M2ModelCache: Échec de l'ouverture du MpqSet : {}", e);
            }
        }
    }

    /// Parse les DBCs créatures depuis le `MpqSet` courant (extrait de
    /// `initialize_mpq_and_dbcs` pour TSK-313, afin d'être réutilisable avec
    /// un set monté de l'extérieur par `with_mpq_set`).
    fn load_dbcs(&mut self) {
        let Some(mpq) = self.mpq_set.clone() else {
            return;
        };

        // 0. Chargement des tables d'apparence pour la composition d'atlas humanoïde (TSK-361)
        self.char_sections_index = Some(crate::char_composite::CharSectionsIndex::load(&mpq));
        self.item_display_index = Some(crate::char_composite::ItemDisplayInfoIndex::load(&mpq));
        self.char_geoset_index = Some(crate::char_composite::CharGeosetIndex::load(&mpq));

        // 1. Chargement de CreatureModelData.dbc
        if let Some(data) = mpq.read(r"DBFilesClient\CreatureModelData.dbc") {
            if let Ok(table) = DbcTable::parse(&data) {
                info!("M2ModelCache: CreatureModelData.dbc parsé ({} entrées)", table.record_count);
                self.model_data_table = Some(table);
            }
        }

        // 2. Chargement de CreatureDisplayInfoExtra.dbc (apparence détaillée et textures des PNJs humanoïdes)
        if let Some(data) = mpq.read(r"DBFilesClient\CreatureDisplayInfoExtra.dbc") {
            if let Ok(table) = DbcTable::parse(&data) {
                for i in 0..table.record_count {
                    if let Some(row) = table.get_row_by_index(i) {
                        let extra_id = row.get_u32(0);
                        let race_id = row.get_u32(1) as u8;
                        let sex_id = row.get_u32(2) as u8;
                        let skin_id = row.get_u32(3) as u8;
                        let face_id = row.get_u32(4) as u8;
                        let hair_style_id = row.get_u32(5) as u8;
                        let hair_color_id = row.get_u32(6) as u8;
                        let facial_hair_id = row.get_u32(7) as u8;

                        let mut equipped = [None; 19];
                        for slot in 0..11 {
                            let disp = row.get_u32(8 + slot);
                            if disp > 0 {
                                let mapped_slot = match slot {
                                    0 => 0, 1 => 2, 2 => 3, 3 => 4, 4 => 5, 5 => 6,
                                    6 => 7, 7 => 8, 8 => 9, 9 => 18, 10 => 14, _ => 0,
                                };
                                if mapped_slot < 19 {
                                    equipped[mapped_slot] = Some(disp);
                                }
                            }
                        }

                        let cape_display_id = equipped[14];

                        self.humanoid_extra_info.insert(extra_id, HumanoidExtraInfo {
                            race_id,
                            sex_id,
                            skin_id,
                            face_id,
                            hair_style_id,
                            hair_color_id,
                            facial_hair_id,
                            equipped_display_ids: equipped,
                            cape_display_id,
                            bake: if table.field_count > 20 { row.get_string(20).to_string() } else { String::new() },
                        });
                    }
                }
                info!("M2ModelCache: CreatureDisplayInfoExtra.dbc parsé ({} humanoïdes)", self.humanoid_extra_info.len());
            }
        }

        // 2 bis. TSK-1040 : Item.dbc (armes des creatures).
        if let Some(data) = mpq.read(r"DBFilesClient\Item.dbc") {
            match DbcTable::parse(&data) {
                Ok(table) => {
                    self.objets_dbc = lire_objets_dbc(&table);
                    info!("M2ModelCache: Item.dbc parsé ({} objets, {} champs)", self.objets_dbc.len(), table.field_count);
                }
                Err(e) => warn!("M2ModelCache: Item.dbc illisible ({e})"),
            }
        }

        // 3. Chargement de CreatureDisplayInfo.dbc
        if let Some(data) = mpq.read(r"DBFilesClient\CreatureDisplayInfo.dbc") {
            if let Ok(table) = DbcTable::parse(&data) {
                info!("M2ModelCache: CreatureDisplayInfo.dbc parsé ({} entrées)", table.record_count);
                self.display_info_table = Some(table);
            }
        }

        // 4. Indexation des correspondances display_id -> (model_path, texture_variation)
        self.index_creature_displays();

        // 5. Chargement et indexation de GameObjectDisplayInfo.dbc
        if let Some(data) = mpq.read(r"DBFilesClient\GameObjectDisplayInfo.dbc") {
            if let Ok(table) = DbcTable::parse(&data) {
                for i in 0..table.record_count {
                    if let Some(row) = table.get_row_by_index(i) {
                        let id = row.get_u32(0);
                        let raw_path = row.get_string(1);
                        match classer_chemin_gameobject(raw_path) {
                            Some(CheminGameObject::M2(chemin)) => {
                                self.gameobject_display_to_model.insert(id, chemin);
                            }
                            Some(CheminGameObject::Wmo(chemin)) => {
                                self.gameobject_display_to_wmo.insert(id, chemin);
                            }
                            None => {}
                        }
                    }
                }
                info!(
                    "M2ModelCache: {} display_ids de GameObjects indexés ({} WMO)",
                    self.gameobject_display_to_model.len(),
                    self.gameobject_display_to_wmo.len()
                );
            }
        }
    }

    /// Indexe les associations CreatureDisplayInfo -> CreatureModelData
    fn index_creature_displays(&mut self) {
        let Some(ref display_table) = self.display_info_table else { return };
        let Some(ref model_table) = self.model_data_table else { return };

        for i in 0..display_table.record_count {
            let Some(row) = display_table.get_row_by_index(i) else { continue };
            let display_id = row.get_u32(0);
            let model_data_id = row.get_u32(1);
            let extra_id = row.get_u32(3);
            let tex_variation_1 = row.get_string(6);

            let Some(model_row) = model_table.get_row(model_data_id) else { continue };
            let raw_path = model_row.get_string(2);
            if raw_path.is_empty() {
                continue;
            }

            let normalized_model_path = normalize_m2_path(raw_path);
            if extra_id > 0 {
                self.display_id_to_extra_id.insert(display_id, extra_id);
            }
            let tex_override = if !tex_variation_1.is_empty() {
                Some(tex_variation_1.to_string())
            } else {
                None
            };
            let (peau2, peau3) = (row.get_string(7), row.get_string(8));
            if !tex_variation_1.is_empty() && !(peau2.is_empty() && peau3.is_empty()) {
                self.peaux_2_et_3.insert(
                    (normalized_model_path.clone(), tex_variation_1.to_string()),
                    [peau2.to_string(), peau3.to_string()],
                );
            }

            self.display_id_to_model.insert(display_id, (normalized_model_path, tex_override));
        }

        info!("M2ModelCache: {} display_ids de créatures indexés", self.display_id_to_model.len());
    }

    /// Résout le chemin de modèle M2 et la texture pour un display_id de créature
    pub fn resolve_creature_display(&self, display_id: u32) -> Option<(&str, Option<&str>)> {
        if let Some((p, t)) = self.display_id_to_model.get(&display_id) {
            return Some((p.as_str(), t.as_deref()));
        }
        // Fallback TSK-411 : Modèles M2 des 4 familles de Totems Chaman
        match display_id {
            4587 => Some((r"Spells\Totem_Earth.m2", None)),
            4588 => Some((r"Spells\Totem_Fire.m2", None)),
            4589 => Some((r"Spells\Totem_Water.m2", None)),
            4590 => Some((r"Spells\Totem_Air.m2", None)),
            _ => None,
        }
    }

    /// Charge un modèle de créature par son `display_id` (statique ; TSK-944 : monture du serveur).
    #[allow(dead_code)] // TSK-1417 : servi seulement par les tests
    pub fn load_creature_model(
        &mut self,
        display_id: u32,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> Option<LoadedM2Model> {
        let (model_path, tex_override) = {
            let (p, t) = self.resolve_creature_display(display_id)?;
            (p.to_string(), t.map(|s| s.to_string()))
        };
        let extra_id = self.display_id_to_extra_id.get(&display_id).copied().unwrap_or(0);
        let extra_info = self.humanoid_extra_info.get(&extra_id).cloned();

        self.load_m2_model_with_extra(&model_path, tex_override.as_deref(), extra_info.as_ref(), meshes, materials, images)
    }

    /// Charge un modèle de GameObject par son `display_id` depuis les archives MPQ
    /// TSK-756 C03 : chemin du `.wmo` d'un objet de jeu (transport), si son modele en est un.
    pub fn gameobject_wmo_path(&self, display_id: u32) -> Option<&str> {
        self.gameobject_display_to_wmo.get(&display_id).map(String::as_str)
    }

    pub fn load_gameobject_model(
        &mut self,
        display_id: u32,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> Option<LoadedM2Model> {
        let path = self.gameobject_display_to_model.get(&display_id)?.clone();
        self.load_m2_model(&path, None, meshes, materials, images)
    }

    /// Charge un modèle M2 de personnage joueur avec ses articulations / joints pour l'animation squelettique (TSK-286)
    ///
    /// Retourne le `LoadedM2Model` complet (dont `.parts`, un mesh+matériau par batch de skin
    /// avec AlphaMode forcé en Opaque pour les batches corps/cheveux) au lieu du seul mesh/matériau
    /// combiné -- ce dernier choisit un AlphaMode "dominant" sur tout le modèle (`build_standard_material`)
    /// qui peut retomber en Blend à cause d'un batch sans rapport (cape/cheveux), rendant invisibles les
    /// texels du skin corps encodés en DXT1 1-bit-alpha (alpha=0 pour le code 3, ignoré en Opaque mais pas
    /// en Blend) -- cause racine du "mesh M2 totalement invisible" de TSK-286/290/291.
    pub fn load_animated_character(
        &mut self,
        race: u8,
        gender: u8,
        extra_info: Option<&HumanoidExtraInfo>,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> Option<(LoadedM2Model, Vec<crate::m2_anim_loader::M2JointNode>, M2Model, Vec<u8>)> {
        // TSK-1269 : sans `CharSections` (client 4.4 monte seul), le joueur se compose depuis les tables 4.4.
        let cata = self.mpq_set.as_ref().is_some_and(|m| m.est_un_client_moderne()) && crate::personnages_hd::source_cata().is_some();
        // TSK-1153 lot C : modele HD de Forever quand le reglage est pris et que la race l'a.
        let retail = crate::personnages_hd::retail_actif();
        if crate::personnages_hd::actif() || cata || retail {
            if let Some(hd) = self.charger_personnage_hd(race, gender, extra_info, cata, meshes, materials, images) {
                return Some(hd);
            }
        }
        let model_path = character_m2_path(race, gender);
        let norm_path = normalize_m2_path(&model_path);
        let (m2, m2_bytes, joints) = self.m2_anime_lu(&norm_path)?;
        let loaded = self.load_m2_model_with_extra(&model_path, None, extra_info, meshes, materials, images)?;
        Some((loaded, joints, m2, m2_bytes))
    }

    /// TSK-1153 lots C et D : personnage HD de Forever (voir `personnages_hd`). `None` sans source
    /// Forever ou sans modele HD pour cette race et ce sexe : le modele 3.3.5a prend le relais.
    #[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
    fn charger_personnage_hd(
        &mut self,
        race: u8,
        gender: u8,
        extra_info: Option<&HumanoidExtraInfo>,
        cata: bool,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> Option<(LoadedM2Model, Vec<crate::m2_anim_loader::M2JointNode>, M2Model, Vec<u8>)> {
        use quest3d_donnees_modernes::personnage_hd as hd;
        let src = if cata {
            crate::personnages_hd::source_cata()?
        } else if crate::personnages_hd::retail_actif() {
            crate::personnages_hd::source_retail()?
        } else {
            crate::personnages_hd::source()?
        };
        let d = &src.donnees;
        let modele = d.modele(race as u32, gender as u32)?;
        let apparence = extra_info.map_or([0u32; 5], |e| [e.skin_id, e.face_id, e.hair_style_id, e.hair_color_id, e.facial_hair_id].map(u32::from));
        let equipement = extra_info.map_or([None; 19], |e| e.equipped_display_ids);
        let cle_m2 = format!("fdid:{}", modele.fichier);

        // M2, animations externes (AFID) et squelette : une fois par modele.
        let (m2, md20, joints) = match self.animes_lus.get(&cle_m2) {
            Some(lu) => lu.clone(),
            None => {
                let debut = quest3d_plateforme::time::Instant::now();
                let brut = src.lire(modele.fichier)?;
                let mut m2 = M2Model::parse(&brut).ok()?;
                let mut afid = hd::animations_afid(&brut);
                let mut md20 = hd::bloc_md20(&brut).to_vec();
                // TSK-1386 : os et sequences dans un `.skel` externe (chunk SKID) : greffes dans le bloc MD20.
                if m2.bones.is_empty() {
                    let greffe = hd::squelette_externe(&brut).and_then(|f| src.lire(f)).and_then(|skel| {
                        afid.extend(hd::animations_afid(&skel));
                        hd::greffer_le_squelette(&md20, &skel)
                    });
                    let Some(greffe) = greffe else {
                        info!("[personnages HD] race {race} sexe {gender} : squelette externe (.skel) illisible, modele 3.3.5a");
                        return None;
                    };
                    // Le M2 relu sur le bloc greffe, avec les chunks d'origine (SFID, TXID...) a la suite.
                    let mut complet = b"MD21".to_vec();
                    complet.extend_from_slice(&(greffe.len() as u32).to_le_bytes());
                    complet.extend_from_slice(&greffe);
                    complet.extend_from_slice(brut.get(8 + md20.len()..).unwrap_or_default());
                    m2 = M2Model::parse(&complet).ok()?;
                    md20 = greffe;
                    if m2.bones.is_empty() {
                        info!("[personnages HD] race {race} sexe {gender} : squelette parent (SKPD) non suivi, modele 3.3.5a");
                        return None;
                    }
                }
                let integrees = m2.integrer_les_anims_externes(&mut md20, |id, variante| afid.get(&(id, variante)).and_then(|f| src.lire(*f)).map(hd::contenu_d_anim));
                let mut joints = crate::m2_anim_loader::build_joint_hierarchy(&m2);
                crate::m2_anim_loader::marquer_les_doigts(&mut joints, &m2, &md20);
                info!(
                    "[personnages HD] race {race} sexe {gender} : M2 {} v{}, {} os, {} sequences, {integrees}/{} animations externes lues, {:.2} s",
                    modele.fichier,
                    m2.version,
                    m2.bones.len(),
                    m2.animations.len(),
                    afid.len(),
                    debut.elapsed().as_secs_f32()
                );
                self.animes_lus.insert(cle_m2.clone(), (m2.clone(), md20.clone(), joints.clone()));
                (m2, md20, joints)
            }
        };

        // TSK-1386 : la texture cuite d'un PNJ Retail distingue deux PNJ de meme race, sexe et equipement.
        let cuite = if crate::personnages_hd::retail_actif() { extra_info.map_or("", |e| e.bake.as_str()) } else { "" };
        // shortcut: un humanoide Retail sans texture cuite est pris pour le joueur (ses choix) ; a distinguer par GUID quand
        // d'autres joueurs seront affiches.
        let choix_du_joueur = if crate::personnages_hd::retail_actif() && cuite.is_empty() { crate::personnages_hd::choix_du_joueur() } else { Vec::new() };
        let cle = format!("hd::{race}::{gender}::{apparence:?}::{equipement:?}::{cuite}::{choix_du_joueur:?}");
        if let Some(l) = self.models.get(&cle) {
            return Some((l.clone(), joints, m2, md20));
        }
        let debut = quest3d_plateforme::time::Instant::now();
        let skin = M2Skin::parse(&src.lire(*m2.skin_file_ids.first()?)?).ok()?;

        // Choix, geosets (options puis equipement 3.3.5a).
        let choix = if !choix_du_joueur.is_empty() {
            // TSK-1386 : le joueur Retail : ses choix tels que le serveur les envoie.
            d.appliquer_les_choix(modele.chr_model, &choix_du_joueur)
        } else if cata {
            crate::mode_cata::choix_du_joueur(d, race as u32, gender as u32, modele.chr_model, apparence)
        } else {
            d.choix_de_l_apparence(race as u32, gender as u32, modele.chr_model, apparence)
        };
        let (allumes, eteints) = d.geosets_des_options(modele.chr_model, &choix);
        let retail = crate::personnages_hd::retail_actif();
        let geosets_equipement = hd::geosets_d_equipement(|e| {
            let disp = equipement.get(e).copied().flatten()?;
            // TSK-1386 : en Retail, les affichages d'objet sont ceux de 12.x.
            if retail { crate::personnages_hd::groupes_de_geosets_retail().get(&disp).copied() } else { self.item_display_index.as_ref()?.geoset_groups.get(&disp).copied() }
        });
        let presents: Vec<u16> = skin.submeshes.iter().map(|s| s.id).collect();
        let visibles = hd::geosets_visibles(&presents, &allumes, &eteints, &geosets_equipement);
        let mut tous = presents.clone();
        tous.sort();
        tous.dedup();
        debug!("[personnages HD] race {race} sexe {gender} : geosets presents {tous:?} ; equipement {geosets_equipement:?} ; dessines {visibles:?}");

        // Toiles composees ; l'armure 3.3.5a sur la peau (sections 0 a 7). Les calques d'armure
        // portent des numeros de fichier hors de l'espace des FileDataID.
        let sections = d.sections(modele.disposition);
        let mut armures: Vec<(Vec<u8>, u32, u32)> = Vec::new();
        let mut toiles = d.toiles(modele.disposition, &choix);
        // TSK-1386 : un PNJ Retail a sa texture cuite : pas de calques d'armure 3.3.5 (identifiants d'objet d'une autre version).
        if let (true, Some(mpq), Some(index), Some(peau)) = (cuite.is_empty(), self.mpq_set.clone(), self.item_display_index.as_ref(), toiles.iter_mut().find(|t| t.type_texture == hd::TEXTURE_PEAU)) {
            for emplacement in crate::personnages_hd::ORDRE_DES_ARMURES {
                let Some(affichage) = equipement.get(emplacement).copied().flatten() else { continue };
                // TSK-1292 : en Cata, les textures d'armure sont des FileDataID choisis par race et sexe (DB2 4.4) ;
                // le chemin WotLK (noms de fichiers de `ItemDisplayInfo`) reste inchange.
                let couches = if cata {
                    crate::mode_cata::textures_d_armure_cata(&mpq, affichage, race as u32, gender as u32)
                        .into_iter()
                        .filter_map(|(region, f)| {
                            let (rgba, l, h) = quest3d_formats::blp::decode_blp(&src.lire(f)?).ok()?;
                            Some((region, rgba, l, h))
                        })
                        .collect()
                } else {
                    crate::personnages_hd::textures_d_armure(&mpq, index, affichage, gender)
                };
                for (region, rgba, l, h) in couches {
                    let Some(rect) = sections.get(&(region as u32)).copied() else { continue };
                    peau.calques.push(hd::Calque { cible: 1000 + emplacement as u32, fichier: 0xF000_0000 + armures.len() as u32, mode: 9, rect });
                    armures.push((rgba, l, h));
                }
            }
        }
        let mut par_type: HashMap<u32, Handle<Image>> = HashMap::new();
        for t in &toiles {
            let rgba = hd::composer(t, |f| {
                if f >= 0xF000_0000 {
                    armures.get((f - 0xF000_0000) as usize).cloned()
                } else {
                    src.lire(f).and_then(|o| quest3d_formats::blp::decode_blp(&o).ok())
                }
            });
            par_type.insert(t.type_texture, images.add(crate::personnages_hd::image_de_toile(rgba, t.largeur, t.hauteur)));
        }
        // TSK-1386 : un PNJ Retail porte sa peau et son armure peintes dans sa texture cuite, faite pour le modele HD.
        // shortcut: les geosets d'equipement des PNJ (NPCModelItemSlotDisplayInfo de 12.x) ne sont pas lus ; a faire si
        // manches, bottes ou capes manquent sur les PNJ.
        if crate::personnages_hd::retail_actif() {
            if let (Some(mpq), Some(e)) = (self.mpq_set.clone(), extra_info) {
                if let Some(h) = self.texture_precomposee(&mpq, e, images) {
                    par_type.insert(hd::TEXTURE_PEAU, h);
                }
            }
        }

        // Cape (type 2) : la texture de l'objet 3.3.5a.
        let cape = extra_info.and_then(|e| e.cape_display_id).and_then(|disp| {
            let tex = self.item_display_index.as_ref()?.get_cape_texture(disp)?.to_string();
            let mpq = self.mpq_set.clone()?;
            (!tex.is_empty()).then(|| self.load_m2_texture_named(&mpq, &quest3d_mpq::chemins_d_objet(&tex, |n| vec![format!(r"Item\ObjectComponents\Cape\{n}.blp")])[0], "", images)).flatten()
        });

        let mut parts = Vec::new();
        let mut part_texture_types = Vec::new();
        for (i, batch) in skin.batches.iter().enumerate() {
            let Some(sub) = skin.submeshes.get(batch.skin_section_index as usize) else { continue };
            if !visibles.contains(&sub.id) {
                continue;
            }
            let Some(tex) = m2.texture_lookup_table.get(batch.texture_combo_index as usize).and_then(|&t| m2.textures.get(t as usize)) else { continue };
            let image = match tex.texture_type {
                0 => {
                    let cle_tex = format!("hd_{}", tex.filename);
                    match self.textures.get(&cle_tex) {
                        Some(h) => Some(h.clone()),
                        None => tex
                            .filename
                            .strip_prefix("fdid:")
                            .and_then(|f| f.parse::<u32>().ok())
                            .and_then(|f| src.lire(f))
                            .and_then(|o| quest3d_formats::blp::BlpImage::parse(&o).ok())
                            .map(|blp| {
                                let h = images.add(crate::texture_sampler::image_depuis_blp(&blp, crate::texture_sampler::tiled_image_sampler()));
                                self.textures.insert(cle_tex, h.clone());
                                h
                            }),
                    }
                }
                2 => cape.clone(),
                t => par_type.get(&t).cloned(),
            };
            // Un lot sans texture resolue (accessoire d'une option non prise) n'est pas dessine.
            let Some(image) = image else { continue };
            let cle_part = format!("{cle_m2}::part{i}");
            let mesh = match self.meshes.get(&cle_part) {
                Some(h) => h.clone(),
                None => {
                    let Some(g) = m2.extract_submesh_geometry(&skin, batch.skin_section_index as usize) else { continue };
                    let full = FullMeshGeometry { positions: g.positions, normals: g.normals, uvs: g.uvs, uv2s: g.uv2s, bone_weights: g.bone_weights, bone_indices: g.bone_indices, indices: g.indices };
                    let h = meshes.add(build_bevy_mesh(&full, !m2.bones.is_empty()));
                    self.meshes.insert(cle_part, h.clone());
                    h
                }
            };
            let drapeaux = m2.render_flags.get(batch.material_index as usize).or_else(|| m2.render_flags.first());
            let mut materiau = build_standard_material_with_flags(drapeaux, Some(image));
            let (teinte, opacite) = teinte_et_opacite_du_batch(&m2, batch.color_index, batch.texture_weight_combo_index);
            appliquer_teinte_et_opacite(&mut materiau, teinte, opacite);
            parts.push((mesh, materials.add(materiau)));
            part_texture_types.push(Some(tex.texture_type));
        }
        let (mesh, material) = parts.first().cloned()?;
        info!(
            "[personnages HD] race {race} sexe {gender} apparence {apparence:?} : {} lots dessines sur {}, {} geosets, {} toiles, {} calques d'armure, {:.2} s",
            parts.len(),
            skin.batches.len(),
            visibles.len(),
            toiles.len(),
            armures.len(),
            debut.elapsed().as_secs_f32()
        );
        let n = parts.len();
        let loaded = LoadedM2Model {
            hd: true,
            mesh,
            material,
            collider: None,
            bounding_box: m2.bounding_box,
            bounding_sphere_radius: m2.bounding_sphere_radius,
            joints: joints.clone(),
            lights: m2.lights.clone(),
            parts,
            part_texture_types,
            panneaux: vec![None; n],
        };
        self.models.insert(cle, loaded.clone());
        Some((loaded, joints, m2, md20))
    }

    /// TSK-1061 : M2 anime lu, analyse et son squelette (doigts marques), lus une fois par chemin.
    fn m2_anime_lu(&mut self, norm_path: &str) -> Option<(M2Model, Vec<u8>, Vec<crate::m2_anim_loader::M2JointNode>)> {
        if let Some(lu) = self.animes_lus.get(norm_path) {
            return Some(lu.clone());
        }
        let mpq = self.mpq_set.as_ref()?.clone();
        let mut m2_bytes = mpq.read(norm_path)?;
        let m2 = M2Model::parse(&m2_bytes).ok()?;
        integrer_les_anims(&m2, &mut m2_bytes, &mpq, norm_path);
        let mut joints = crate::m2_anim_loader::build_joint_hierarchy(&m2);
        crate::m2_anim_loader::marquer_les_doigts(&mut joints, &m2, &m2_bytes);
        if self.animes_lus.len() > 512 {
            self.animes_lus.clear();
        }
        self.animes_lus.insert(norm_path.to_string(), (m2.clone(), m2_bytes.clone(), joints.clone()));
        Some((m2, m2_bytes, joints))
    }

    /// Charge un modèle M2 de créature avec ses articulations / joints pour l'animation squelettique (TSK-258/TSK-360/TSK-361)
    pub fn load_animated_creature(
        &mut self,
        display_id: u32,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> Option<(LoadedM2Model, Vec<crate::m2_anim_loader::M2JointNode>, M2Model, Vec<u8>)> {
        let (model_path, tex_override) = {
            let (p, t) = self.resolve_creature_display(display_id)?;
            (p.to_string(), t.map(|s| s.to_string()))
        };
        let extra_id = self.display_id_to_extra_id.get(&display_id).copied().unwrap_or(0);
        let extra_info = self.humanoid_extra_info.get(&extra_id).cloned();
        // TSK-1386 : en Retail, un PNJ humanoide est un personnage HD (squelette `.skel`, texture cuite) : meme chemin
        // anime que le joueur. Sans modele HD pour sa race, le chemin generique ci-dessous reprend.
        if let (true, Some(e)) = (crate::personnages_hd::retail_actif(), extra_info.as_ref()) {
            if let Some(r) = self.load_animated_character(e.race_id, e.sex_id, Some(e), meshes, materials, images) {
                return Some(r);
            }
        }

        let norm_path = normalize_m2_path(&model_path);
        let (m2, m2_bytes, joints) = self.m2_anime_lu(&norm_path)?;
        let loaded = self.load_m2_model_with_extra(&model_path, tex_override.as_deref(), extra_info.as_ref(), meshes, materials, images)?;
        Some((loaded, joints, m2, m2_bytes))
    }

    /// TSK-989 : le M2 lu et analyse (sequences, os) et ses octets, pour construire un graphe
    /// d'animation hors du chargement des maillages.
    /// TSK-1005 : le modele aura-t-il un squelette de decor anime ? Memorise par chemin.
    pub fn modele_anime_stand(&self, model_path: &str) -> bool {
        static MEMO: std::sync::OnceLock<std::sync::Mutex<HashMap<String, bool>>> = std::sync::OnceLock::new();
        let memo = MEMO.get_or_init(Default::default);
        if let Some(v) = memo.lock().ok().and_then(|m| m.get(model_path).copied()) {
            return v;
        }
        let v = self.modele_m2_brut(model_path).is_some_and(|(m2, octets)| crate::m2_anim_loader::a_une_sequence_stand(&m2, &octets));
        if let Ok(mut m) = memo.lock() {
            m.insert(model_path.to_string(), v);
        }
        v
    }

    pub fn modele_m2_brut(&self, model_path: &str) -> Option<(M2Model, Vec<u8>)> {
        let norm_path = normalize_m2_path(model_path);
        let mpq = self.mpq_set.as_ref()?.clone();
        let mut octets = mpq.read(&norm_path)?;
        let m2 = M2Model::parse(&octets).ok()?;
        integrer_les_anims(&m2, &mut octets, &mpq, &norm_path);
        Some((m2, octets))
    }

    /// TSK-989 : un objet de jeu avec son squelette, si son modele M2 a des sequences
    /// d'ouverture ou de destruction (`gameobjects_animes::modele_anime`).
    pub fn load_animated_gameobject(
        &mut self,
        display_id: u32,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> Option<(LoadedM2Model, Vec<crate::m2_anim_loader::M2JointNode>, M2Model, Vec<u8>)> {
        let path = self.gameobject_display_to_model.get(&display_id)?.clone();
        let (m2, octets) = self.modele_m2_brut(&path)?;
        if !crate::gameobjects_animes::modele_anime(m2.animations.iter().map(|a| a.id)) {
            return None;
        }
        let joints = crate::m2_anim_loader::build_joint_hierarchy(&m2);
        if joints.is_empty() {
            return None;
        }
        let loaded = self.load_m2_model(&path, None, meshes, materials, images)?;
        Some((loaded, joints, m2, octets))
    }

    /// Charge un modèle M2 à partir de son chemin MPQ et d'une éventuelle surcharge de texture
    pub fn load_m2_model(
        &mut self,
        model_path: &str,
        tex_override: Option<&str>,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> Option<LoadedM2Model> {
        self.load_m2_model_with_extra(model_path, tex_override, None, meshes, materials, images)
    }

    /// TSK-1261 : la texture precomposee du PNJ (`BakeName`), quand l'atlas composite manque.
    fn texture_precomposee(&mut self, mpq: &MpqSet, extra: &HumanoidExtraInfo, images: &mut Assets<Image>) -> Option<Handle<Image>> {
        if extra.bake.is_empty() {
            return None;
        }
        let cle = format!("npc_bake_{}", extra.bake);
        if let Some(h) = self.textures.get(&cle) {
            return Some(h.clone());
        }
        let chemin = if extra.bake.starts_with("fdid:") { extra.bake.clone() } else { format!(r"Textures\BakedNpcTextures\{}", extra.bake) };
        let blp = BlpImage::parse(&mpq.read(&chemin)?).ok()?;
        let h = images.add(crate::texture_sampler::image_depuis_blp_de(&blp, &cle, crate::texture_sampler::tiled_image_sampler()));
        self.textures.insert(cle, h.clone());
        Some(h)
    }

    /// Charge un modèle M2 avec support des apparences détaillées de PNJs humanoïdes (TSK-361)
    pub fn load_m2_model_with_extra(
        &mut self,
        model_path: &str,
        tex_override: Option<&str>,
        extra_info: Option<&HumanoidExtraInfo>,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> Option<LoadedM2Model> {
        let norm_path = normalize_m2_path(model_path);
        let cache_key = if let Some(extra) = extra_info {
            format!(
                "{}::extra_{}_{}_{}_{}_{}_{}_{}_{:?}::{:?}",
                norm_path,
                extra.race_id,
                extra.sex_id,
                extra.skin_id,
                extra.face_id,
                extra.hair_style_id,
                extra.hair_color_id,
                extra.facial_hair_id,
                extra.equipped_display_ids,
                tex_override
            )
        } else {
            format!("{}::{:?}", norm_path, tex_override)
        };

        if let Some(loaded) = self.models.get(&cache_key) {
            return Some(loaded.clone());
        }

        let mpq = self.mpq_set.as_ref()?.clone();

        // 1-2. M2 et Skin : prepares hors du thread principal (`prechauffer_m2`) quand le
        // streaming des tuiles a eu le temps de le faire, sinon lus et parses ici.
        let (m2, skin, mesh_prepare, collider_prepare) = match self.prechauffes.remove(&norm_path).flatten() {
            Some(p) => {
                for (cle, image) in p.images {
                    self.images_decodees.entry(cle).or_insert(image);
                }
                (p.m2, p.skin, Some(p.mesh), Some(p.collider))
            }
            None => {
                let m2_bytes = mpq.read(&norm_path)?;
                let m2 = M2Model::parse(&m2_bytes).ok()?;
                let skin = if let Some(ref embedded) = m2.embedded_skin {
                    embedded.clone()
                } else {
                    let skin_path = chemin_du_skin(&m2, &norm_path);
                    let skin_bytes = mpq.read(&skin_path)?;
                    M2Skin::parse(&skin_bytes).ok()?
                };
                (m2, skin, None, None)
            }
        };

        // 3. Construction du Mesh Bevy
        let mesh_handle = if let Some(handle) = self.meshes.get(&norm_path) {
            handle.clone()
        } else {
            let mesh = mesh_prepare.unwrap_or_else(|| build_bevy_mesh(&m2.extract_full_geometry(&skin), !m2.bones.is_empty()));
            info!(
                "M2ModelCache: chargé '{}' -- {} sommets, {} triangles, bones={}, rayon englobant={:.2}",
                norm_path,
                mesh.count_vertices(),
                mesh.indices().map(|i| i.len() / 3).unwrap_or(0),
                m2.bones.len(),
                m2.bounding_sphere_radius,
            );
            let handle = meshes.add(mesh);
            self.meshes.insert(norm_path.clone(), handle.clone());
            handle
        };

        let has_skin_attrs = meshes
            .get(&mesh_handle)
            .map(|m| m.attribute(Mesh::ATTRIBUTE_JOINT_INDEX).is_some())
            .unwrap_or(false);
        let joints = if has_skin_attrs {
            crate::m2_anim_loader::build_joint_hierarchy(&m2)
        } else {
            Vec::new()
        };

        // 4. Construction des parties multi-matériaux
        if skin.batches.len() <= 1 && m2.bones.iter().any(|b| b.flags & 0x78 != 0) {
            info!("[panneaux] '{norm_path}' : os panneaux mais un seul lot, non separe");
        }
        let (parts, part_texture_types, panneaux) = if skin.batches.len() > 1 {
            self.build_m2_parts(&mpq, &m2, &skin, &norm_path, tex_override, extra_info, meshes, materials, images)
        } else {
            (Vec::new(), Vec::new(), Vec::new())
        };

        let material_handle = {
            let mat_key = format!("mat_{}", cache_key);
            if let Some(handle) = self.materials.get(&mat_key) {
                handle.clone()
            } else {
                // Un modele a un seul lot mais plusieurs textures (portail de mage : poussiere, flamme,
                // halo, puis l'image de la destination) : la texture du lot, pas la premiere du fichier.
                let texture_du_lot = if skin.batches.len() == 1 && tex_override.is_none() && m2.textures.len() > 1 {
                    skin.batches.first()
                        .and_then(|b| m2.texture_lookup_table.get(b.texture_combo_index as usize))
                        .and_then(|&i| m2.textures.get(i as usize))
                        .map(|t| t.filename.clone())
                        .filter(|f| !f.is_empty())
                } else {
                    None
                };
                let image_handle = self.load_m2_texture(&mpq, &m2, &norm_path, texture_du_lot.as_deref().or(tex_override), images);
                let standard_mat = build_standard_material(&m2, image_handle);
                let handle = materials.add(standard_mat);
                self.materials.insert(mat_key, handle.clone());
                handle
            }
        };

        // 5. Extraction du Collider Trimesh
        let collider = if let Some(cached_col) = self.colliders.get(&norm_path) {
            cached_col.clone()
        } else {
            let col_opt =
                collider_prepare.unwrap_or_else(|| m2.get_collision_mesh().and_then(|col_mesh| build_trimesh_collider(&col_mesh)));
            self.colliders.insert(norm_path.clone(), col_opt.clone());
            col_opt
        };

        let loaded = LoadedM2Model {
            hd: false,
            mesh: mesh_handle,
            material: material_handle,
            collider,
            bounding_box: m2.bounding_box,
            bounding_sphere_radius: m2.bounding_sphere_radius,
            joints,
            lights: m2.lights.clone(),
            parts,
            part_texture_types,
            panneaux,
        };

        self.models.insert(cache_key, loaded.clone());
        Some(loaded)
    }

    /// TSK-319 / TSK-351 / TSK-361 : découpe un modèle M2 en une partie par batch de skin,
    /// chacune avec SA PROPRE texture résolue via `texture_lookup_table`, atlas composite
    /// `CreatureDisplayInfoExtra` ou texture cheveux `CharSections`.
    #[allow(clippy::too_many_arguments, clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
    fn build_m2_parts(
        &mut self,
        mpq: &MpqSet,
        m2: &M2Model,
        skin: &M2Skin,
        norm_path: &str,
        tex_override: Option<&str>,
        extra_info: Option<&HumanoidExtraInfo>,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> (Vec<(Handle<Mesh>, Handle<StandardMaterial>)>, Vec<Option<u32>>, Vec<Option<(Handle<Mesh>, Vec<(Handle<Mesh>, [f32; 3], [f32; 3], u32)>)>>) {
        let mut parts = Vec::with_capacity(skin.batches.len());
        let mut part_texture_types = Vec::with_capacity(skin.batches.len());
        let mut panneaux_des_parties = Vec::with_capacity(skin.batches.len());
        // TSK-1066 : drapeaux et pivot de chaque os, pour separer les halos des os panneaux.
        let os_du_modele: Vec<(u32, [f32; 3])> = m2.bones.iter().map(|b| (b.flags, b.pivot)).collect();
        let os_panneaux = os_du_modele.iter().filter(|(f, _)| f & 0x78 != 0).count();
        if os_panneaux > 0 {
            info!("[panneaux] '{norm_path}' : {} os panneaux sur {} ({} lots)", os_panneaux, os_du_modele.len(), skin.batches.len());
        }
        let effective_override = tex_override.or_else(|| default_character_skin_for_path(norm_path));

        // Résolution de l'atlas de corps composite pour les PNJs humanoïdes (TSK-361 / TSK-376)
        let is_humanoid_model = est_un_modele_de_personnage(norm_path);
        let deduced_race_gender = deduce_race_and_gender_from_path(norm_path);

        // TSK-1386 : en Retail, la texture cuite du PNJ (faite pour le modele HD) passe avant l'atlas compose depuis les
        // textures 3.3.5 (dont les regions ne correspondent pas au modele HD).
        let cuite = if crate::personnages_hd::retail_actif() { extra_info.and_then(|e| self.texture_precomposee(mpq, e, images)) } else { None };
        let npc_composite_handle = if cuite.is_some() {
            cuite
        } else if let Some(extra) = extra_info {
            let atlas_key = format!(
                "npc_atlas_{}_{}_{}_{}_{}_{}_{}_{:?}",
                extra.race_id,
                extra.sex_id,
                extra.skin_id,
                extra.face_id,
                extra.hair_style_id,
                extra.hair_color_id,
                extra.facial_hair_id,
                extra.equipped_display_ids,
            );
            if let Some(h) = self.textures.get(&atlas_key) {
                Some(h.clone())
            } else if let Some(img) = self.images_decodees.remove(&atlas_key) {
                // TSK-916 : atlas compose hors du thread principal (`prechauffer_atlas`).
                let h = images.add(img);
                self.textures.insert(atlas_key, h.clone());
                Some(h)
            } else if mpq.est_un_client_moderne() {
                // TSK-1261 : sans CharSections (client 4.4), l'atlas composite serait noir.
                self.texture_precomposee(mpq, extra, images)
            } else if let (Some(ref cs), Some(ref id)) = (&self.char_sections_index, &self.item_display_index) {
                let effective_race = deduced_race_gender.map(|(r, _)| r).unwrap_or(extra.race_id);
                let personnalisation = quest3d_char::Personnalisation { race: effective_race, ..extra.personnalisation() };
                if let Some(mut img) =
                    crate::char_composite::build_npc_composite_atlas(mpq, cs, id, personnalisation, &extra.equipped_display_ids)
                {
                    img.sampler = crate::texture_sampler::tiled_image_sampler();
                    let h = images.add(img);
                    self.textures.insert(atlas_key, h.clone());
                    Some(h)
                } else {
                    None
                }
            } else {
                None
            }
        } else if is_humanoid_model {
            // TSK-366 : PNJ humanoïde sans CreatureDisplayInfoExtra (ex. Frang) -- sans atlas
            // composite, le rendu retombe sur le BLP brut `<Race><Sex>Skin00_00.blp`, qui n'est
            // qu'un gabarit de corps nu (yeux/bouche proviennent de FaceLower/FaceUpper via
            // CharSections.dbc et doivent être compositées dans leurs régions dédiées). Sans
            // compositing, les UVs du visage échantillonnent des zones non peintes -- d'où
            // l'oeil/le sourire plaqués sur la tempe. On génère un atlas par défaut
            // (skin=face=hair=color=facial=0, aucun équipement) pour peindre ces régions.
            let (race, sex) = deduced_race_gender.unwrap_or((1, 0));
            let atlas_key = format!("npc_atlas_default_{race}_{sex}");
            if let Some(h) = self.textures.get(&atlas_key) {
                Some(h.clone())
            } else if let Some(img) = self.images_decodees.remove(&atlas_key) {
                let h = images.add(img);
                self.textures.insert(atlas_key, h.clone());
                Some(h)
            } else if let (Some(ref cs), Some(ref id)) = (&self.char_sections_index, &self.item_display_index) {
                if let Some(mut img) =
                    crate::char_composite::build_npc_composite_atlas(mpq, cs, id, quest3d_char::Personnalisation::par_defaut(race, sex), &[])
                {
                    img.sampler = crate::texture_sampler::tiled_image_sampler();
                    let h = images.add(img);
                    self.textures.insert(atlas_key, h.clone());
                    Some(h)
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        // Résolution de la texture de cheveux pour les humanoïdes (TSK-361)
        let hair_texture_handle = if let Some(extra) = extra_info {
            let hair_key = format!("npc_hair_{}_{}_{}_{}", extra.race_id, extra.sex_id, extra.hair_style_id, extra.hair_color_id);
            if let Some(h) = self.textures.get(&hair_key) {
                Some(h.clone())
            } else if let Some(ref cs) = self.char_sections_index {
                let resolved = cs.resolve(extra.personnalisation());
                if !resolved.hair.is_empty() {
                    let h = self.load_m2_texture_named(mpq, &resolved.hair, norm_path, images);
                    if let Some(ref handle) = h {
                        self.textures.insert(hair_key, handle.clone());
                    }
                    h
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        // TSK-367 : texture "Skin Extra" (texture_type=8 : yeux, oreilles, détails fins du
        // visage selon la race). C'est un fichier standalone distinct de l'atlas de corps
        // composite (ex. Character\Orc\Male\OrcMaleSkinExtra00_00.blp), pas une région
        // dedans -- sans ce câblage les batches type=8 retombaient sur l'atlas de corps,
        // donnant des yeux/oreilles à la couleur de peau au lieu du bon détail.
        let skin_extra_texture_handle = if let Some(extra) = extra_info {
            let key = format!("npc_skin_extra_{}_{}_{}", extra.race_id, extra.sex_id, extra.skin_id);
            if let Some(h) = self.textures.get(&key) {
                Some(h.clone())
            } else if let Some(ref cs) = self.char_sections_index {
                let resolved = cs.resolve(extra.personnalisation());
                // TSK-367 : quand `skin_extra` n'existe pas pour cette race (ex. Orc), il ne
                // doit y avoir AUCUN repli texture pour ce batch (ni l'atlas de corps composite,
                // ni le sous-vêtement) : les UVs de ce batch (oreilles/tempes) sont prévus pour
                // une petite texture standalone, donc n'importe quelle autre texture plaquée
                // dessus projette un motif incohérent (œil, plis de sous-vêtement) sur la joue.
                // Cf. WoWee character_renderer.cpp:2729 (drawSkinExtra=false => pas de handle).
                let nom = texture_extra(&resolved);
                if !nom.is_empty() {
                    let h = self.load_m2_texture_named(mpq, &nom, norm_path, images);
                    if let Some(ref handle) = h {
                        self.textures.insert(key, handle.clone());
                    }
                    h
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        // TSK-367 : texture de cape (texture_type=2), résolue depuis ItemDisplayInfo.dbc
        // (art.texture_left -> Item\ObjectComponents\Cape\{texture_left}.blp), sinon le
        // batch cape reste sans texture (blanc) faute de wiring équipement.
        let cape_texture_handle = if let Some(display_id) = extra_info.and_then(|e| e.cape_display_id) {
            let key = format!("cape_{display_id}");
            if let Some(h) = self.textures.get(&key) {
                Some(h.clone())
            } else {
                let cape_path = self.item_display_index.as_ref().and_then(|id| {
                    let tex = id.get_cape_texture(display_id)?;
                    (!tex.is_empty()).then(|| quest3d_mpq::chemins_d_objet(tex, |n| vec![format!(r"Item\ObjectComponents\Cape\{n}.blp")]).remove(0))
                });
                cape_path.and_then(|path| {
                    let h = self.load_m2_texture_named(mpq, &path, norm_path, images)?;
                    self.textures.insert(key, h.clone());
                    Some(h)
                })
            }
        } else {
            None
        };

        // TSK-366 : filtrage DBC-driven des geosets de cheveux/pilosité faciale, porté de
        // WoWee (`entity_spawner.cpp` : `selectedHairScalp`/`selectedFacial100/200/300`).
        // Uniquement pour les modèles humanoïdes (dossier `Character\`) : les geosets 0-3
        // sur un modèle non-humanoïde (bête, élémentaire) n'ont aucun rapport avec
        // cheveux/pilosité et ne doivent pas être filtrés. `extra_info` absent (PNJ sans
        // `CreatureDisplayInfoExtra`, ex. Frang) retombe sur race=sex=hair=facial=0 --
        // un visage nu sans variante parasite (TSK-366, Cause Racine 2), plutôt que sur
        // AUCUN filtrage (qui laissait les 10 coupes de cheveux superposées).
        let is_humanoid_model = est_un_modele_de_personnage(norm_path);
        let deduced_race_gender = deduce_race_and_gender_from_path(norm_path);
        let selected_geosets: Option<(u16, (u16, u16, u16))> = if is_humanoid_model {
            let (race, sex, hair_id, facial_id) = extra_info
                .map(|e| (e.race_id, e.sex_id, e.hair_style_id, e.facial_hair_id))
                .or_else(|| deduced_race_gender.map(|(r, g)| (r, g, 0, 0)))
                .unwrap_or((1, 0, 0, 0));
            let hair = self.char_geoset_index.as_ref().map(|g| g.selected_hair_scalp(race, sex, hair_id)).unwrap_or(1);
            let (f100, f200, f300) = self.char_geoset_index.as_ref().map(|g| g.selected_facial(race, sex, facial_id)).unwrap_or((100, 200, 300));
            // TSK-1449 : la machoire de la morte-vivante (102/104) n'est designee par aucune pilosite.
            Some((hair, (quest3d_char::geoset_100_du_modele(f100, m2, skin), f200, f300)))
        } else {
            None
        };

        // TSK-1429 : gants (groupe 4), manches (groupe 8) et robe (groupe 13) selon l'equipement, comme le
        // client 3.3.5a (`quest3d_char::geosets_d_equipement`) : joueur local, joueurs distants et PNJ habilles.
        let equipement = extra_info
            .zip(self.item_display_index.as_ref())
            .map(|(e, idx)| idx.geosets_d_equipement(&e.equipped_display_ids, |id| skin.submeshes.iter().any(|s| s.id == id)))
            .unwrap_or_default();

        let has_tabard = extra_info.map(|e| e.equipped_display_ids[18].is_some()).unwrap_or(false);
        // TSK-1035 : emplacement 5 = ceinture.
        let belt_geoset = extra_info
            .and_then(|e| e.equipped_display_ids[5])
            .and_then(|disp| self.item_display_index.as_ref().and_then(|idx| idx.geoset_groups.get(&disp).copied()))
            .and_then(|g| quest3d_char::belt_geoset_for(g[0]));

        for (batch_idx, batch) in skin.batches.iter().enumerate() {
            let submesh_idx = batch.skin_section_index as usize;

            // TSK-375 / TSK-376 : filtrage des sous-maillages porté dans `quest3d_char::should_render_geoset`
            if let Some(sub) = skin.submeshes.get(submesh_idx) {
                let ctx = quest3d_char::GeosetContext {
                    has_cape_texture: cape_texture_handle.is_some(),
                    equipement,
                    has_tabard,
                    bare_npc: is_humanoid_model && extra_info.is_none(),
                    selected: selected_geosets,
                    belt_geoset,
                };
                // Un modele de creature (hors `Character\\`) qui n'a qu'UN sous-maillage dans un groupe
                // (jupe 1302, manches 802 de Khadgar) l'a voulu tel quel : le filtre « personnage »
                // (robe/manches seulement si equipees) le masquait, d'ou un PNJ sans jambes (TSK-834).
                let seul_de_son_groupe = !is_humanoid_model
                    && skin.submeshes.iter().filter(|o| o.id / 100 == sub.id / 100).count() == 1;
                if !seul_de_son_groupe && !quest3d_char::should_render_geoset(sub.id, &ctx) {
                    continue;
                }
            }

            // TSK-1141 : une passe additive en coordonnees d'environnement (reflet de metal ou de
            // pierre polie) etait plaquee avec les UV du modele : stries claires sur les bancs de
            // Dalaran. shortcut: la passe est omise, faute de projection spherique ; a rendre avec
            // un materiau a sphere map si le reflet manque.
            if est_un_reflet_d_environnement(m2, batch) {
                continue;
            }

            // Résolution de LA texture propre à ce batch : texture_combo_index
            // pointe dans `texture_lookup_table`, qui pointe à son tour dans
            // `m2.textures`.
            let tex_entry = m2
                .texture_lookup_table
                .get(batch.texture_combo_index as usize)
                .and_then(|&tex_idx| m2.textures.get(tex_idx as usize));

            // TSK-367 : le batch type=8 (Skin Extra) apparaît sur deux catégories bien
            // distinctes de geoset, qui doivent être traitées différemment sans
            // `skin_extra_texture_handle` :
            // - geoset 0 (tête/corps de base) : c'est la 2e passe de rendu du
            //   maillage principal (prévue pour le fard lumineux des Elfes). Sans SkinExtra,
            //   elle ne doit JAMAIS être dessinée avec une autre texture (atlas de corps ou
            //   cheveux) -- ça écraserait le visage avec une texture au mauvais mapping UV
            //   (cf. WoWee character_renderer.cpp:2700-2735, drawSkinExtra=false).
            // - geoset != 0 (sous-maillages accessoires : anneaux de tresse, raccord de
            //   barbe/cuir chevelu) : ce sont des connecteurs de géométrie indépendants qui
            //   doivent TOUJOURS être dessinés (jamais de `continue`), avec la texture de
            //   cheveux en repli (`hair_texture_handle` ou
            //   `Character\<RaceFolder>\Hair00_00.blp`).
            // Note : le groupe de geoset (`sub.id / 100`) est utilisé plutôt que
            // `submesh_idx` (index brut dans le tableau `skin.submeshes`), qui ne
            // correspond pas forcément au geoset 0 si celui-ci n'est pas en première
            // position du tableau.
            let geoset_group = skin.submeshes.get(submesh_idx).map(|s| s.id / 100).unwrap_or(0);
            if tex_entry.map(|t| t.texture_type == 8).unwrap_or(false)
                && skin_extra_texture_handle.is_none()
                && geoset_group == 0
            {
                continue;
            }

            let mesh_key = format!("{norm_path}::part{batch_idx}");
            let mesh_handle = if let Some(h) = self.meshes.get(&mesh_key) {
                h.clone()
            } else {
                let Some(sub_geo) = m2.extract_submesh_geometry(skin, submesh_idx) else {
                    continue;
                };
                let full_geo = FullMeshGeometry {
                    positions: sub_geo.positions,
                    normals: sub_geo.normals,
                    uvs: sub_geo.uvs,
                    uv2s: sub_geo.uv2s,
                    bone_weights: sub_geo.bone_weights,
                    bone_indices: sub_geo.bone_indices,
                    indices: sub_geo.indices,
                };
                let mesh = build_bevy_mesh(&full_geo, !m2.bones.is_empty());
                let handle = meshes.add(mesh);
                let decoupe = crate::panneaux_m2::separer_les_panneaux(&full_geo, &os_du_modele).map(|(reste, halos)| {
                    let reste = meshes.add(build_bevy_mesh(&reste, !m2.bones.is_empty()));
                    #[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
                    let halos: Vec<(Handle<Mesh>, [f32; 3], [f32; 3], u32)> = halos.into_iter().map(|h| (meshes.add(build_bevy_mesh(&h.geometrie, !m2.bones.is_empty())), h.pivot, h.normale, h.drapeaux)).collect();
                    (reste, halos)
                });
                if let Some((_, halos)) = &decoupe {
                    info!("[panneaux] '{norm_path}' lot {batch_idx} : {} halo(s) separes", halos.len());
                }
                self.panneaux_des_parties.insert(mesh_key.clone(), decoupe);
                self.meshes.insert(mesh_key.clone(), handle.clone());
                handle
            };
            let panneaux_de_la_partie = self.panneaux_des_parties.get(&mesh_key).cloned().flatten();

            let (tex_filename, direct_image_handle) = match tex_entry {
                // Type 1 (Body/Atlas) / 11..13 (Monster Skin)
                Some(t) if matches!(t.texture_type, 1 | 11 | 12 | 13) => {
                    // TSK-1179 : un lot de type 12/13 prend Skin2/Skin3 (WoWee entity_spawner), pas Skin1.
                    let peau_2_ou_3 = matches!(t.texture_type, 12 | 13)
                        .then(|| tex_override)
                        .flatten()
                        .and_then(|p1| self.peaux_2_et_3.get(&(norm_path.to_string(), p1.to_string())))
                        .map(|p| p[(t.texture_type - 12) as usize].clone())
                        .filter(|p| !p.is_empty());
                    if let Some(ref h) = npc_composite_handle {
                        (None, Some(h.clone()))
                    } else if peau_2_ou_3.is_some() {
                        (peau_2_ou_3, None)
                    } else if effective_override.is_some() {
                        (effective_override.map(|s| s.to_string()), None)
                    } else if !t.filename.is_empty() {
                        (Some(t.filename.clone()), None)
                    } else {
                        (None, None)
                    }
                }
                Some(t) if !t.filename.is_empty() => (Some(t.filename.clone()), None),
                // Type 6 (Hair / Beard). Repli WoWee : jamais l'atlas de corps (donnerait des
                // cheveux couleur peau), toujours `Character\<RaceFolder>\Hair00_00.blp`.
                Some(t) if t.texture_type == 6 => {
                    if let Some(ref h) = hair_texture_handle {
                        (None, Some(h.clone()))
                    } else if let Some(extra) = extra_info {
                        (Some(format!(r"Character\{}\Hair00_00.blp", race_folder_name(extra.race_id))), None)
                    } else if let Some((race, _)) = deduced_race_gender {
                        (Some(format!(r"Character\{}\Hair00_00.blp", race_folder_name(race))), None)
                    } else {
                        (effective_override.map(|s| s.to_string()), None)
                    }
                }
                // Type 2 (Cape / Object)
                Some(t) if t.texture_type == 2 => {
                    if let Some(ref h) = cape_texture_handle {
                        (None, Some(h.clone()))
                    } else {
                        (tex_override.map(|s| s.to_string()), None)
                    }
                }
                // Type 8 (Skin Extra sur `submesh_idx == 0`, oreilles sur `geoset_group == 7`, ou connecteur de tresse/barbe sur
                // `geoset_group != 7` -- le `continue` ci-dessus garantit qu'on n'arrive ici avec
                // `skin_extra_texture_handle` absent que pour les géosets > 0).
                Some(t) if t.texture_type == 8 => {
                    if let Some(ref h) = skin_extra_texture_handle {
                        (None, Some(h.clone()))
                    } else if geoset_group == 7 {
                        // Les oreilles d'elfes/trolls/gnomes (geoset group 7) utilisent l'atlas de corps/peau composite (texture_type 1)
                        if let Some(ref h) = npc_composite_handle {
                            (None, Some(h.clone()))
                        } else if let Some(extra) = extra_info {
                            (Some(format!(r"Character\{}\Skin00_00.blp", race_folder_name(extra.race_id))), None)
                        } else if let Some((race, _)) = deduced_race_gender {
                            (Some(format!(r"Character\{}\Skin00_00.blp", race_folder_name(race))), None)
                        } else {
                            (effective_override.map(|s| s.to_string()), None)
                        }
                    } else if let Some(ref h) = hair_texture_handle {
                        (None, Some(h.clone()))
                    } else if let Some(extra) = extra_info {
                        (Some(format!(r"Character\{}\Hair00_00.blp", race_folder_name(extra.race_id))), None)
                    } else if let Some((race, _)) = deduced_race_gender {
                        (Some(format!(r"Character\{}\Hair00_00.blp", race_folder_name(race))), None)
                    } else {
                        (Some(r"Character\Orc\Hair00_00.blp".to_string()), None)
                    }
                }
                Some(_) => {
                    if let Some(ref h) = npc_composite_handle {
                        (None, Some(h.clone()))
                    } else {
                        (effective_override.map(|s| s.to_string()), None)
                    }
                }
                None => {
                    if let Some(ref h) = npc_composite_handle {
                        (None, Some(h.clone()))
                    } else {
                        (effective_override.map(|s| s.to_string()), None)
                    }
                }
            };

            let mat_key = format!(
                "mat_{}::part{}::{:?}::{:?}",
                norm_path,
                batch_idx,
                tex_filename,
                direct_image_handle.as_ref().map(|h| h.id())
            );
            let material_handle = if let Some(h) = self.materials.get(&mat_key) {
                h.clone()
            } else {
                let image_handle = direct_image_handle.clone().or_else(|| {
                    tex_filename
                        .as_deref()
                        .and_then(|f| self.load_m2_texture_named(mpq, f, norm_path, images))
                        .or_else(|| {
                            effective_override
                                .and_then(|ov| self.load_m2_texture_named(mpq, ov, norm_path, images))
                        })
                });
                let render_flags = m2.render_flags.get(batch.material_index as usize).or_else(|| m2.render_flags.first());
                let mut standard_mat = build_standard_material_with_flags(render_flags, image_handle);
                let (teinte, opacite) = teinte_et_opacite_du_batch(m2, batch.color_index, batch.texture_weight_combo_index);
                appliquer_teinte_et_opacite(&mut standard_mat, teinte, opacite);
                let handle = materials.add(standard_mat);
                self.materials.insert(mat_key, handle.clone());
                if let Some(o) = opacite_du_lot(m2, batch.color_index, batch.texture_weight_combo_index) {
                    self.opacites_animees.insert(handle.id(), o);
                }
                // TSK-840 : transformation de texture animee du batch (`texture_transforms_lookup[combo]`).
                if let Some(anim) = m2
                    .texture_transforms_lookup
                    .get(batch.texture_transform_combo_index as usize)
                    .and_then(|&i| m2.uv_animations.get(i as usize))
                    .filter(|a| a.est_animee())
                {
                    debug!("m2_loader: UV animes (cascade/portail) pour '{norm_path}' batch={batch_idx}");
                    self.animations_uv.insert(handle.id(), anim.clone());
                }
                handle
            };

            let resolved_alpha_mode = materials.get(&material_handle).map(|m| m.alpha_mode);
            info!(
                "m2_loader::part: model='{norm_path}' batch={batch_idx} submesh={submesh_idx} tex_type={:?} tex='{:?}' has_direct={} alpha_mode={:?}",
                tex_entry.map(|t| t.texture_type),
                tex_filename,
                direct_image_handle.is_some(),
                resolved_alpha_mode
            );

            let effective_tex_type = match tex_entry.map(|t| t.texture_type) {
                Some(8) if geoset_group == 7 && skin_extra_texture_handle.is_none() => Some(1),
                other => other,
            };

            parts.push((mesh_handle, material_handle));
            part_texture_types.push(effective_tex_type);
            panneaux_des_parties.push(panneaux_de_la_partie);
        }

        info!("m2_loader: model='{norm_path}' - {} parties générées avec succès", parts.len());
        (parts, part_texture_types, panneaux_des_parties)
    }

    /// Charge une texture BLP identifiée par son chemin exact (relatif au
    /// modèle si besoin), sans boucler sur toutes les textures du modèle --
    /// utilisé par `build_m2_parts` pour résoudre LA texture d'un batch
    /// précis plutôt que la première texture trouvée pour tout le modèle.
    fn load_m2_texture_named(
        &mut self,
        mpq: &MpqSet,
        tex_filename: &str,
        model_path: &str,
        images: &mut Assets<Image>,
    ) -> Option<Handle<Image>> {
        let mut candidates = vec![
            tex_filename.to_string(),
            format!("{tex_filename}.blp"),
            format!(r"Textures\BakedNpcTextures\{tex_filename}"),
            format!(r"Textures\BakedNpcTextures\{tex_filename}.blp"),
            format!(r"Textures\{tex_filename}"),
            format!(r"Textures\{tex_filename}.blp"),
        ];
        if let Some(dir) = get_directory(model_path) {
            candidates.push(format!(r"{dir}\{tex_filename}"));
            candidates.push(format!(r"{dir}\{tex_filename}.blp"));
        }

        for cand in candidates {
            let norm_cand = cand.replace('/', "\\");
            if let Some(handle) = self.textures.get(&norm_cand) {
                return Some(handle.clone());
            }
            if let Some(image) = self.images_decodees.remove(&norm_cand) {
                let handle = images.add(image);
                self.textures.insert(norm_cand, handle.clone());
                return Some(handle);
            }
            if let Some(blp_bytes) = mpq.read(&norm_cand) {
                if let Ok(blp) = BlpImage::parse(&blp_bytes) {
                    // TSK-319 (ex-TSK-010) : même fix que côté WMO -- UV M2
                    // (écorce, sol de décor) peuvent aussi dépasser [0,1].
                    let image = image_m2(&blp, &norm_cand);
                    let handle = images.add(image);
                    self.textures.insert(norm_cand, handle.clone());
                    return Some(handle);
                }
            }
        }
        None
    }

    /// Charge ou récupère la texture principale pour un modèle M2
    fn load_m2_texture(
        &mut self,
        mpq: &MpqSet,
        m2: &M2Model,
        model_path: &str,
        tex_override: Option<&str>,
        images: &mut Assets<Image>,
    ) -> Option<Handle<Image>> {
        // Collecte des chemins candidats pour la texture
        let mut candidates = Vec::new();
        let effective_override = tex_override.or_else(|| default_character_skin_for_path(model_path));

        if let Some(ov) = effective_override {
            if !ov.is_empty() {
                candidates.push(ov.to_string());
                candidates.push(format!("{ov}.blp"));
                candidates.push(format!(r"Textures\BakedNpcTextures\{ov}"));
                candidates.push(format!(r"Textures\BakedNpcTextures\{ov}.blp"));
                if let Some(dir) = get_directory(model_path) {
                    candidates.push(format!(r"{dir}\{ov}.blp"));
                    candidates.push(format!(r"{dir}\{ov}"));
                }
                candidates.push(format!(r"Textures\{ov}.blp"));
                candidates.push(format!(r"Interface\Icons\{ov}.blp"));
            }
        }

        for tex in &m2.textures {
            if !tex.filename.is_empty() {
                candidates.push(tex.filename.clone());
                candidates.push(format!("{}.blp", tex.filename));
                if let Some(dir) = get_directory(model_path) {
                    candidates.push(format!(r"{dir}\{}", tex.filename));
                    candidates.push(format!(r"{dir}\{}.blp", tex.filename));
                }
            }
        }

        for cand in candidates {
            let norm_cand = cand.replace('/', "\\");
            if let Some(handle) = self.textures.get(&norm_cand) {
                return Some(handle.clone());
            }

            if let Some(image) = self.images_decodees.remove(&norm_cand) {
                let handle = images.add(image);
                self.textures.insert(norm_cand, handle.clone());
                return Some(handle);
            }
            if let Some(blp_bytes) = mpq.read(&norm_cand) {
                if let Ok(blp) = BlpImage::parse(&blp_bytes) {
                    // TSK-319 (portage Quest3Debug, ex-TSK-010/DEC-013) : même
                    // fix que côté WMO -- UV M2 fréquemment hors [0,1].
                    let image = image_m2(&blp, &norm_cand);
                    let handle = images.add(image);
                    self.textures.insert(norm_cand, handle.clone());
                    return Some(handle);
                }
            }
        }

        None
    }
}

/// Normalise un chemin M2 (remplace .mdx/.mdl par .m2, normalise les séparateurs en antislash)
/// Modele d'un `GameObjectDisplayInfo` : un M2, ou un WMO (transports).
#[derive(Debug, PartialEq, Eq)]
pub enum CheminGameObject {
    M2(String),
    Wmo(String),
}

/// Classe le chemin brut d'un `GameObjectDisplayInfo`. Un `.wmo` garde son extension et ses
/// separateurs `\` ; le reste suit `normalize_m2_path`. `None` pour un chemin vide.
pub fn classer_chemin_gameobject(raw: &str) -> Option<CheminGameObject> {
    let brut = raw.trim();
    if brut.is_empty() {
        return None;
    }
    if brut.to_ascii_lowercase().ends_with(".wmo") {
        Some(CheminGameObject::Wmo(brut.replace('/', "\\")))
    } else {
        Some(CheminGameObject::M2(normalize_m2_path(raw)))
    }
}

#[allow(clippy::if_same_then_else)] // TSK-1417 : un cas par extension d'origine (.mdx, .mdl, sans extension)
pub fn normalize_m2_path(raw: &str) -> String {
    // TSK-1222 : un modele 4.4 designe par FileDataID (`fdid:<n>`) n'a ni extension ni dossier.
    if raw.trim().starts_with("fdid:") {
        return raw.trim().to_string();
    }
    let mut s = raw.trim().replace('/', "\\");
    let lower = s.to_ascii_lowercase();
    if lower.ends_with(".mdx") {
        s.truncate(s.len() - 4);
        s.push_str(".m2");
    } else if lower.ends_with(".mdl") {
        s.truncate(s.len() - 4);
        s.push_str(".m2");
    } else if !lower.ends_with(".m2") {
        s.push_str(".m2");
    }
    s
}

/// Nom du dossier MPQ `Character\<RaceFolder>\...` pour une race donnée
pub fn race_folder_name(race: u8) -> &'static str {
    match race {
        1 => "Human",
        2 => "Orc",
        3 => "Dwarf",
        4 => "NightElf",
        5 => "Scourge",
        6 => "Tauren",
        7 => "Gnome",
        8 => "Troll",
        10 => "BloodElf",
        11 => "Draenei",
        _ => "Human",
    }
}

/// Déduit (race_id, gender_id) depuis le chemin d'un modèle humanoïde Character\<Race>\<Gender>\...
pub fn deduce_race_and_gender_from_path(norm_path: &str) -> Option<(u8, u8)> {
    let lower = norm_path.to_ascii_lowercase();
    let race = if lower.contains(r"character\human") {
        1
    } else if lower.contains(r"character\orc") {
        2
    } else if lower.contains(r"character\dwarf") {
        3
    } else if lower.contains(r"character\nightelf") {
        4
    } else if lower.contains(r"character\scourge") {
        5
    } else if lower.contains(r"character\tauren") {
        6
    } else if lower.contains(r"character\gnome") {
        7
    } else if lower.contains(r"character\troll") {
        8
    } else if lower.contains(r"character\bloodelf") {
        10
    } else if lower.contains(r"character\draenei") {
        11
    } else {
        return None;
    };
    let gender = if lower.contains(r"female") { 1 } else { 0 };
    Some((race, gender))
}

/// Résout le chemin de fichier M2 pour un personnage joueur selon sa race et son genre (TSK-286)
pub fn character_m2_path(race: u8, gender: u8) -> String {
    let race_folder = race_folder_name(race);
    let gender_str = if gender == 1 { "Female" } else { "Male" };
    format!(r"Character\{race_folder}\{gender_str}\{race_folder}{gender_str}.m2")
}

/// Résout la texture de peau par défaut pour un modèle de personnage humanoïde selon son chemin
pub fn default_character_skin_for_path(norm_path: &str) -> Option<&'static str> {
    let lower = norm_path.to_ascii_lowercase();
    if lower.contains(r"character\orc\male") {
        Some(r"Character\Orc\Male\OrcMaleSkin00_00.blp")
    } else if lower.contains(r"character\orc\female") {
        Some(r"Character\Orc\Female\OrcFemaleSkin00_00.blp")
    } else if lower.contains(r"character\troll\male") {
        Some(r"Character\Troll\Male\TrollMaleSkin00_00.blp")
    } else if lower.contains(r"character\troll\female") {
        Some(r"Character\Troll\Female\TrollFemaleSkin00_00.blp")
    } else if lower.contains(r"character\tauren\male") {
        Some(r"Character\Tauren\Male\TaurenMaleSkin00_00.blp")
    } else if lower.contains(r"character\tauren\female") {
        Some(r"Character\Tauren\Female\TaurenFemaleSkin00_00.blp")
    } else if lower.contains(r"character\scourge\male") {
        Some(r"Character\Scourge\Male\ScourgeMaleSkin00_00.blp")
    } else if lower.contains(r"character\scourge\female") {
        Some(r"Character\Scourge\Female\ScourgeFemaleSkin00_00.blp")
    } else if lower.contains(r"character\human\male") {
        Some(r"Character\Human\Male\HumanMaleSkin00_00.blp")
    } else if lower.contains(r"character\human\female") {
        Some(r"Character\Human\Female\HumanFemaleSkin00_00.blp")
    } else if lower.contains(r"character\dwarf\male") {
        Some(r"Character\Dwarf\Male\DwarfMaleSkin00_00.blp")
    } else if lower.contains(r"character\dwarf\female") {
        Some(r"Character\Dwarf\Female\DwarfFemaleSkin00_00.blp")
    } else if lower.contains(r"character\gnome\male") {
        Some(r"Character\Gnome\Male\GnomeMaleSkin00_00.blp")
    } else if lower.contains(r"character\gnome\female") {
        Some(r"Character\Gnome\Female\GnomeFemaleSkin00_00.blp")
    } else if lower.contains(r"character\nightelf\male") {
        Some(r"Character\NightElf\Male\NightElfMaleSkin00_00.blp")
    } else if lower.contains(r"character\nightelf\female") {
        Some(r"Character\NightElf\Female\NightElfFemaleSkin00_00.blp")
    } else if lower.contains(r"character\bloodelf\male") {
        Some(r"Character\BloodElf\Male\BloodElfMaleSkin00_00.blp")
    } else if lower.contains(r"character\bloodelf\female") {
        Some(r"Character\BloodElf\Female\BloodElfFemaleSkin00_00.blp")
    } else if lower.contains(r"character\draenei\male") {
        Some(r"Character\Draenei\Male\DraeneiMaleSkin00_00.blp")
    } else if lower.contains(r"character\draenei\female") {
        Some(r"Character\Draenei\Female\DraeneiFemaleSkin00_00.blp")
    } else {
        None
    }
}

/// Détermine le chemin du fichier .skin associé à un modèle .m2
/// TSK-982 : le `.skin` d'un modele : par FileDataID (`SFID`, Legion+) quand le M2 en porte, sinon
/// `Nom00.skin` a cote du M2.
pub fn chemin_du_skin(m2: &M2Model, norm_path: &str) -> String {
    match m2.skin_file_ids.first() {
        Some(id) if *id != 0 => format!("fdid:{id}"),
        _ => get_skin_path_for_m2(norm_path),
    }
}

pub fn get_skin_path_for_m2(m2_path: &str) -> String {
    let norm = normalize_m2_path(m2_path);
    if norm.to_ascii_lowercase().ends_with(".m2") {
        let base = &norm[..norm.len() - 3];
        format!("{base}00.skin")
    } else {
        format!("{norm}00.skin")
    }
}

/// Extrait le dossier parent d'un chemin de fichier WoW
fn get_directory(path: &str) -> Option<&str> {
    let norm = path.trim_end_matches(['/', '\\']);
    let last_sep = norm.rfind(['/', '\\'])?;
    Some(&norm[..last_sep])
}

/// Construit un `bevy::render::mesh::Mesh` à partir de la géométrie M2 complète.
///
/// Inclut les attributs de squelettage (`ATTRIBUTE_JOINT_INDEX`/`ATTRIBUTE_JOINT_WEIGHT`,
/// déjà calculés par `extract_full_geometry`) uniquement si `has_bones` est vrai --
/// sans eux, Bevy affiche le maillage figé dans sa pose de liaison (bind pose) quel
/// que soit le contenu de l'`AnimationClip` (c'était la cause de l'avatar M2 statique,
/// régression TSK-286).
///
/// TSK-292 (fix perf) : `extract_full_geometry` remplit **toujours**
/// `bone_indices`/`bone_weights` par vertex (structure vertex M2 native, même à zéro
/// pour un modèle sans le moindre bone) -- `geo.bone_indices.is_empty()` n'est donc
/// quasiment jamais vrai et ne peut pas servir de test. Sans ce paramètre explicite
/// `has_bones` (calculé par l'appelant depuis `m2.bones.is_empty()`), TSK-290 a
/// fini par attacher un squelette complet (`build_m2_skeleton`, plusieurs entités
/// par bone) à quasiment TOUS les doodads M2 du monde (rochers, caisses, décors
/// statiques sans le moindre bone), causant une régression de performance massive
/// au chargement de zone (régression signalée par l'utilisateur : chargement "bien
/// plus lent qu'avant").
pub fn build_bevy_mesh(geo: &FullMeshGeometry, has_bones: bool) -> Mesh {
    // TSK-764 : un modèle M2 sans sommet (émetteur de particules, « stalker » invisible)
    // donnait un maillage vide. L'allocateur de Bevy 0.19 saute les maillages dont le
    // tampon de sommets fait 0 octet puis tente quand même de les copier : une erreur
    // « Use-after-free » par modèle vide (6 erreurs pour 6 modèles vides dans un journal
    // réel). Un triangle dégénéré (trois sommets confondus, aire nulle) ne dessine rien
    // et garde un tampon valide.
    if geo.positions.is_empty() {
        let degenere = FullMeshGeometry {
            positions: vec![[0.0; 3]; 3],
            normals: vec![[0.0, 1.0, 0.0]; 3],
            uvs: vec![[0.0; 2]; 3],
            uv2s: vec![[0.0; 2]; 3],
            bone_weights: vec![[1.0, 0.0, 0.0, 0.0]; 3],
            bone_indices: vec![[0; 4]; 3],
            indices: vec![0, 1, 2],
        };
        return build_bevy_mesh(&degenere, has_bones);
    }
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());

    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, geo.positions.clone());

    if !geo.normals.is_empty() {
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, geo.normals.clone());
    }

    if !geo.uvs.is_empty() {
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, geo.uvs.clone());
    }

    if has_bones && !geo.bone_indices.is_empty() {
        mesh.insert_attribute(
            Mesh::ATTRIBUTE_JOINT_INDEX,
            bevy::render::mesh::VertexAttributeValues::Uint16x4(geo.bone_indices.clone()),
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, geo.bone_weights.clone());
    }

    if !geo.indices.is_empty() {
        mesh.insert_indices(Indices::U32(geo.indices.clone()));
    }

    mesh
}

/// TSK-840 : fait defiler et tourner les UV des matieres animees (cascades, fontaines, portails). Seules les matieres
/// enregistrees sont visitees (quelques dizaines) ; une matiere sans reference (modele decharge) est oubliee.
pub fn animer_les_uv_system(
    time: Res<Time>,
    mut cache: ResMut<M2ModelCache>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    // TSK-1320 : les UV animees sont calculees dans le shader (`uv_animees`) ; ce chemin processeur ne
    // sert plus qu'a la comparaison (`QUEST3D_UV_PROCESSEUR=1`).
    if !crate::uv_animees::uv_par_le_processeur() {
        return;
    }
    if cache.animations_uv.is_empty() || quest3d_plateforme::env::var_os("QUEST3D_SANS_UV_ANIME").is_some() {
        return;
    }
    let t_ms = (time.elapsed_secs_f64() * 1000.0) as u64;
    cache.animations_uv.retain(|id, anim| {
        let Some(mut m) = materials.get_mut(*id) else { return false };
        m.uv_transform = crate::uv_animees::transformee_processeur(anim, t_ms);
        true
    });
}

/// Construit un `StandardMaterial` adapté aux propriétés de rendu du M2
pub fn build_standard_material(m2: &M2Model, texture: Option<Handle<Image>>) -> StandardMaterial {
    // Si l'un des drapeaux de rendu demande AlphaBlend / Additive / AlphaTesting, on l'utilise pour le modèle combiné
    let dominant_flags = m2.render_flags.iter().find(|rf| {
        matches!(
            rf.mode(),
            BlendingMode::AlphaBlend
                | BlendingMode::Additive
                | BlendingMode::BlendAdd
                | BlendingMode::AlphaTesting
        )
    }).or_else(|| m2.render_flags.first());

    let mut mat = build_standard_material_with_flags(dominant_flags, texture);
    if m2.render_flags.iter().any(|rf| rf.is_unlit()) {
        mat.unlit = true;
    }
    mat
}

/// TSK-1141 : passe additive dont l'unite de coordonnees est l'environnement (0xFFFF dans
/// `texture_units`) : un reflet qui suppose une projection spherique, pas les UV du modele.
pub fn est_un_reflet_d_environnement(m2: &M2Model, batch: &quest3d_formats::m2::M2SkinBatch) -> bool {
    let env = m2.texture_units.get(batch.texture_coord_combo_index as usize) == Some(&0xFFFF);
    let additif = m2
        .render_flags
        .get(batch.material_index as usize)
        .is_some_and(|rf| matches!(rf.mode(), BlendingMode::Additive | BlendingMode::BlendAdd));
    env && additif
}

/// TSK-319 / TSK-343 : variante paramétrable de `build_standard_material`
/// TSK-1033 : teinte et opacite fixes d'un batch : piste `colors` (RGB, alpha) et poids de
/// transparence (`texture_weights` par `transparency_lookup`), lues quand elles n'ont qu'une cle.
/// Une piste animee ou absente compte pour 1 (blanc, opaque), comme avant.
/// TSK-1188 : pistes animees d'un lot (alpha de sa couleur, poids de transparence) et la valeur
/// fixe de l'autre facteur ; `None` si rien n'est anime.
#[derive(Debug, Clone, PartialEq)]
pub struct OpaciteDuLot {
    pub alpha: Option<quest3d_formats::m2::PisteDOpacite>,
    pub poids: Option<quest3d_formats::m2::PisteDOpacite>,
    pub fixe: f32,
    /// TSK-1191 : teinte RGB animee de la couleur du lot.
    pub rgb: Option<[quest3d_formats::m2::PisteDOpacite; 3]>,
}

impl OpaciteDuLot {
    pub fn a(&self, t_ms: f32) -> f32 {
        (self.fixe * self.alpha.as_ref().map_or(1.0, |p| p.valeur(t_ms)) * self.poids.as_ref().map_or(1.0, |p| p.valeur(t_ms))).clamp(0.0, 1.0)
    }
    /// Teinte a `t_ms` si elle est animee.
    pub fn teinte(&self, t_ms: f32) -> Option<[f32; 3]> {
        self.rgb.as_ref().map(|c| [c[0].valeur(t_ms), c[1].valeur(t_ms), c[2].valeur(t_ms)])
    }
    /// Fin de la derniere cle (ms), pour boucler une aura.
    pub fn duree_ms(&self) -> u32 {
        let rgb = self.rgb.as_ref().and_then(|c| c[0].temps.last().copied()).unwrap_or(0);
        [&self.alpha, &self.poids].iter().filter_map(|p| p.as_ref().and_then(|p| p.temps.last().copied())).max().unwrap_or(0).max(rgb)
    }
}

pub fn opacite_du_lot(m2: &M2Model, color_index: u16, weight_combo: u16) -> Option<OpaciteDuLot> {
    let alpha = m2.alphas_animes.get(color_index as usize).cloned().flatten();
    let t = m2.transparency_lookup.get(weight_combo as usize).copied();
    let poids = t.and_then(|t| m2.poids_animes.get(t as usize).cloned().flatten());
    let rgb = m2.couleurs_animees.get(color_index as usize).cloned().flatten();
    if alpha.is_none() && poids.is_none() && rgb.is_none() {
        return None;
    }
    let alpha_fixe = if alpha.is_none() { m2.couleurs_statiques.get(color_index as usize).and_then(|c| c.1).unwrap_or(1.0) } else { 1.0 };
    let poids_fixe = if poids.is_none() { t.and_then(|t| m2.poids_statiques.get(t as usize).copied().flatten()).unwrap_or(1.0) } else { 1.0 };
    Some(OpaciteDuLot { alpha, poids, fixe: alpha_fixe * poids_fixe, rgb })
}

pub fn teinte_et_opacite_du_batch(m2: &M2Model, color_index: u16, weight_combo: u16) -> ([f32; 3], f32) {
    let (rgb, alpha) = m2.couleurs_statiques.get(color_index as usize).copied().unwrap_or((None, None));
    let poids = m2
        .transparency_lookup
        .get(weight_combo as usize)
        .and_then(|&t| m2.poids_statiques.get(t as usize).copied().flatten());
    (rgb.unwrap_or([1.0; 3]), (alpha.unwrap_or(1.0) * poids.unwrap_or(1.0)).clamp(0.0, 1.0))
}

/// TSK-1033 : la teinte multiplie la couleur de base ; l'opacite ne compte que pour les modes
/// melanges (Blend, Add), comme dans le client ; Multiply garde sa couleur (le blanc y est neutre).
pub fn appliquer_teinte_et_opacite(mat: &mut StandardMaterial, teinte: [f32; 3], opacite: f32) {
    if matches!(mat.alpha_mode, AlphaMode::Multiply) || (teinte == [1.0; 3] && opacite >= 1.0) {
        return;
    }
    let c = mat.base_color.to_linear();
    let a = if matches!(mat.alpha_mode, AlphaMode::Blend | AlphaMode::Add) { c.alpha * opacite } else { c.alpha };
    mat.base_color = Color::linear_rgba(c.red * teinte[0], c.green * teinte[1], c.blue * teinte[2], a);
}

pub fn build_standard_material_with_flags(
    render_flags: Option<&quest3d_formats::m2::M2RenderFlags>,
    texture: Option<Handle<Image>>,
) -> StandardMaterial {
    let is_unlit = render_flags.map(|rf| rf.is_unlit()).unwrap_or(false);
    let is_two_sided = render_flags.map(|rf| rf.is_two_sided()).unwrap_or(true);
    let mode = render_flags.map(|rf| rf.mode()).unwrap_or(BlendingMode::Opaque);

    let alpha_mode = if texture.is_none()
        && !matches!(
            mode,
            BlendingMode::Additive | BlendingMode::BlendAdd | BlendingMode::Modulate | BlendingMode::Modulate2x
        )
    {
        AlphaMode::Opaque
    } else {
        match mode {
            BlendingMode::AlphaTesting => AlphaMode::Mask(0.5),
            BlendingMode::AlphaBlend => AlphaMode::Blend,
            BlendingMode::Additive | BlendingMode::BlendAdd => AlphaMode::Add,
            // TSK-925 : Modulate et Mod2x assombrissent ce qu'il y a derriere (dst * src) ; ils
            // etaient rendus en additif, donc trop clairs et laiteux (ombres peintes, vitraux).
            BlendingMode::Modulate | BlendingMode::Modulate2x => AlphaMode::Multiply,
            _ => AlphaMode::Opaque,
        }
    };

    let unlit = is_unlit
        || matches!(mode, BlendingMode::Additive | BlendingMode::BlendAdd | BlendingMode::Modulate | BlendingMode::Modulate2x);
    let depth_bias = match alpha_mode {
        AlphaMode::Add | AlphaMode::Blend | AlphaMode::Multiply => 1.0,
        _ => 0.0,
    };
    // Mod2x : dst * src * 2 -- le facteur 2 passe par la couleur de base (lineaire, > 1 permis).
    let base_color = if matches!(mode, BlendingMode::Modulate2x) { Color::linear_rgb(2.0, 2.0, 2.0) } else { Color::WHITE };

    StandardMaterial {
        base_color,
        base_color_texture: texture,
        perceptual_roughness: 0.85,
        reflectance: 0.15,
        // Un sort de portail (additif, sans eclairage, un seul quad) est un plan vu des deux cotes :
        // le drapeau « deux faces » du M2 n'est pas pose, et un seul cote le montrerait.
        cull_mode: if is_two_sided || (unlit && matches!(alpha_mode, AlphaMode::Add)) {
            None
        } else {
            Some(bevy::render::render_resource::Face::Back)
        },
        alpha_mode,
        unlit,
        depth_bias,
        ..default()
    }
}

/// Construit un `avian3d::prelude::Collider::trimesh` à partir du maillage de collision M2
pub fn build_trimesh_collider(col_mesh: &M2CollisionMesh) -> Option<Collider> {
    if col_mesh.vertices.is_empty() || col_mesh.triangles.is_empty() {
        return None;
    }

    let n_verts = col_mesh.vertices.len();
    let verts: Vec<Vec3> = col_mesh
        .vertices
        .iter()
        .map(|v| Vec3::new(v[0], v[1], v[2]))
        .collect();

    let mut tris: Vec<[u32; 3]> = Vec::with_capacity(col_mesh.triangles.len());
    for t in &col_mesh.triangles {
        let i0 = t[0] as usize;
        let i1 = t[1] as usize;
        let i2 = t[2] as usize;
        if i0 < n_verts && i1 < n_verts && i2 < n_verts {
            tris.push([i0 as u32, i1 as u32, i2 as u32]);
        }
    }

    if tris.is_empty() {
        return None;
    }

    Some(Collider::trimesh(verts, tris))
}

#[cfg(all(test, feature = "cata"))] // TSK-1417 : sondes Cata seulement (sinon `use super::*` inutilise sans Cata).
mod sonde_tarecgosa {
    use super::*;

    /// Diagnostic (ignore) : animations du modele d'un affichage du client 4.4 (`QUEST3D_CASC_CLIENT`,
    /// `SONDE_AFFICHAGE`, 38312 = Tarecgosa par defaut).
    #[cfg(feature = "cata")]
    #[test]
    #[ignore]
    fn animations_d_un_affichage_cata() {
        let Ok(dir) = quest3d_plateforme::env::var("QUEST3D_CASC_CLIENT") else { return };
        let set = Arc::new(quest3d_donnees_cata::ouvrir(std::path::Path::new(&dir)).expect("CASC"));
        let cache = M2ModelCache::with_mpq_set(set.clone());
        let affichage: u32 = std::env::var("SONDE_AFFICHAGE").ok().and_then(|v| v.parse().ok()).unwrap_or(38312);
        let Some((chemin, _)) = cache.resolve_creature_display(affichage) else { panic!("affichage {affichage} inconnu") };
        println!("affichage {affichage} : {chemin}");
        let brut = set.read(chemin).expect("modele");
        let m2 = quest3d_formats::m2::M2Model::parse(&brut).expect("M2");
        let ids: Vec<u16> = m2.animations.iter().map(|a| a.id).collect();
        println!("animations : {ids:?}");
    }

    /// Diagnostic (ignore) : modele et type de fichier des affichages d'objets de jeu `SONDE_GO` (1907 = boite aux
    /// lettres de Hurlevent, 433 = pomme) dans le client 4.4.
    #[cfg(feature = "cata")]
    #[test]
    #[ignore]
    fn modele_d_un_objet_de_jeu_cata() {
        let Ok(dir) = quest3d_plateforme::env::var("QUEST3D_CASC_CLIENT") else { return };
        let set = Arc::new(quest3d_donnees_cata::ouvrir(std::path::Path::new(&dir)).expect("CASC"));
        let cache = M2ModelCache::with_mpq_set(set.clone());
        let liste = std::env::var("SONDE_GO").unwrap_or_else(|_| "1907,433".into());
        for id in liste.split(',').filter_map(|x| x.trim().parse::<u32>().ok()) {
            let m2 = cache.gameobject_display_to_model.get(&id).cloned();
            let wmo = cache.gameobject_wmo_path(id).map(str::to_string);
            let chemin = m2.clone().or(wmo.clone());
            let signature = chemin.as_deref().and_then(|c| set.read(c)).map(|o| String::from_utf8_lossy(&o[..4.min(o.len())]).to_string());
            println!("objet {id} : m2 {m2:?}, wmo {wmo:?}, signature {signature:?}");
        }
    }
}

#[cfg(test)]
mod tests_tsk764 {
    use super::*;

    fn vide() -> FullMeshGeometry {
        FullMeshGeometry {
            positions: vec![],
            normals: vec![],
            uvs: vec![],
            uv2s: vec![],
            bone_weights: vec![],
            bone_indices: vec![],
            indices: vec![],
        }
    }

    #[test]
    fn tsk764_un_modele_sans_sommet_ne_donne_pas_un_tampon_vide() {
        for os in [false, true] {
            let mesh = build_bevy_mesh(&vide(), os);
            // C'est la condition qui déclenche l'erreur de l'allocateur de Bevy 0.19.
            assert!(mesh.get_vertex_buffer_size() > 0, "os={os}");
            assert_eq!(mesh.count_vertices(), 3);
        }
    }

    #[test]
    fn tsk764_le_triangle_de_remplacement_ne_dessine_rien() {
        let mesh = build_bevy_mesh(&vide(), true);
        let positions = mesh
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .and_then(|a| a.as_float3())
            .expect("positions");
        assert!(positions.iter().all(|p| *p == positions[0]), "aire nulle : sommets confondus");
        assert!(mesh.attribute(Mesh::ATTRIBUTE_JOINT_INDEX).is_some(), "mêmes attributs qu'un modèle à os");
    }

    #[test]
    fn tsk764_un_modele_normal_est_inchange() {
        let geo = FullMeshGeometry {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            uvs: vec![[0.0; 2]; 3],
            uv2s: vec![],
            bone_weights: vec![],
            bone_indices: vec![],
            indices: vec![0, 1, 2],
        };
        let mesh = build_bevy_mesh(&geo, false);
        let positions = mesh.attribute(Mesh::ATTRIBUTE_POSITION).and_then(|a| a.as_float3()).unwrap();
        assert_eq!(positions[1], [1.0, 0.0, 0.0]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use avian3d::prelude::SimpleCollider;

    #[test]
    fn un_chemin_wmo_d_objet_de_jeu_garde_son_extension() {
        assert_eq!(
            classer_chemin_gameobject("World/wmo/transports/transport_ship/transportship.wmo"),
            Some(CheminGameObject::Wmo(r"World\wmo\transports\transport_ship\transportship.wmo".into()))
        );
        assert_eq!(
            classer_chemin_gameobject(r"World\Generic\Door.mdx"),
            Some(CheminGameObject::M2(r"World\Generic\Door.m2".into()))
        );
        assert_eq!(classer_chemin_gameobject("  "), None);
    }

    /// TSK-756 C03, client reel : les quatre transports vus dans la sonde sont des WMO et
    /// se chargent depuis les MPQ avec de la geometrie, sans `.glb`.
    #[test]
    fn les_transports_de_la_sonde_se_chargent_depuis_les_mpq() {
        let d = quest3d_mpq::chemin_du_client_de_test();
        let Ok(set) = MpqSet::open(d, &[format!("{d}/enUS")]) else {
            eprintln!("client WotLK absent : test ignore");
            return;
        };
        let set = Arc::new(set);
        let m2 = M2ModelCache::with_mpq_set(set.clone());
        let mut wmo = crate::wmo_loader::WmoModelCache::with_mpq_set(set);
        let (mut meshes, mut materials, mut images) = (Assets::<Mesh>::default(), Assets::<StandardMaterial>::default(), Assets::<Image>::default());
        for id in [3015u32, 3031, 7087, 7546] {
            let chemin = m2.gameobject_wmo_path(id).unwrap_or_else(|| panic!("display {id} : pas un WMO"));
            assert!(!m2.gameobject_display_to_model.contains_key(&id), "display {id} ne doit plus etre un faux .m2");
            let modele = wmo.get_or_load_wmo(chemin, &mut meshes, &mut materials, &mut images).unwrap_or_else(|| panic!("display {id} : {chemin} illisible"));
            assert!(!modele.groups.is_empty(), "display {id} : aucun groupe");
            assert!(modele.groups.iter().any(|g| !g.batches.is_empty()), "display {id} : aucun lot de geometrie");
            // TSK-1186 : le pont doit porter le joueur : au moins un groupe a une collision, et
            // `attacher_groupes_wmo(.., true)` (chemin des transports) la pose sur l'entite du groupe.
            assert!(modele.groups.iter().any(|g| g.collider.is_some()), "display {id} : aucune collision");
            let mut monde = World::new();
            let parent = monde.spawn_empty().id();
            let mut file = bevy::ecs::world::CommandQueue::default();
            let mut commandes = Commands::new(&mut file, &monde);
            crate::wmo_loader::attacher_groupes_wmo(&mut commandes, &modele, parent, &bevy::camera::visibility::RenderLayers::default(), true, 0);
            file.apply(&mut monde);
            let n = monde.query::<&Collider>().iter(&monde).count();
            assert!(n > 0, "display {id} : aucune collision posee");
        }
    }

    #[test]
    fn test_normalize_m2_path_and_skin_path() {
        assert_eq!(
            normalize_m2_path(r"Creature\Wolf\Wolf.mdx"),
            r"Creature\Wolf\Wolf.m2"
        );
        assert_eq!(
            normalize_m2_path("Creature/Wolf/Wolf.MDX"),
            r"Creature\Wolf\Wolf.m2"
        );
        assert_eq!(
            normalize_m2_path("World/Generic/Human/Passive Doodads/Barrels/Barrel01.m2"),
            r"World\Generic\Human\Passive Doodads\Barrels\Barrel01.m2"
        );
        assert_eq!(
            get_skin_path_for_m2(r"Creature\Wolf\Wolf.m2"),
            r"Creature\Wolf\Wolf00.skin"
        );
        assert_eq!(
            get_skin_path_for_m2(r"Creature\Wolf\Wolf.mdx"),
            r"Creature\Wolf\Wolf00.skin"
        );
    }

    #[test]
    fn test_build_bevy_mesh_and_trimesh_collider() {
        let geo = FullMeshGeometry {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0]],
            uvs: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
            uv2s: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
            bone_weights: vec![[1.0, 0.0, 0.0, 0.0]; 3],
            bone_indices: vec![[0, 0, 0, 0]; 3],
            indices: vec![0, 1, 2],
        };

        let mesh = build_bevy_mesh(&geo, true);
        assert_eq!(mesh.count_vertices(), 3);
        assert!(mesh.indices().is_some());

        let col_mesh = M2CollisionMesh {
            vertices: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            triangles: vec![[0, 1, 2]],
            normals: vec![[0.0, 0.0, 1.0]],
            bounding_box: M2BoundingBox::default(),
            sphere_radius: 1.0,
        };

        let collider = build_trimesh_collider(&col_mesh).expect("Collider trimesh doit être créé");
        let aabb = collider.aabb(Vec3::ZERO, Quat::IDENTITY, 0.0);
        assert!(aabb.max.x >= 1.0);
        assert!(aabb.max.y >= 1.0);
    }

    #[test]
    fn test_m2_model_cache_with_real_mpq() {
        let cache = M2ModelCache::new();
        if cache.mpq_set.is_none() {
            eprintln!("Archives MPQ non trouvées, test ignoré");
            return;
        }

        let wolf_display = 4124; // Wolf Diseased
        let resolved = cache.resolve_creature_display(wolf_display);
        assert!(resolved.is_some(), "Le display_id 4124 doit être résolu");
        let (path, tex) = resolved.unwrap();
        println!("Display 4124 -> model: '{}', tex: '{:?}'", path, tex);
        assert!(path.to_ascii_lowercase().contains("wolf.m2"));
    }

    /// TSK-319 (portage Quest3Debug, ex-TSK-009/DEC-013) : régression -- un
    /// modèle vanilla multi-textures (arbre générique, tronc/branche/
    /// rameaux) doit produire une partie par batch avec un matériau
    /// distinct (texture propre), pas un seul matériau appliqué à tout le
    /// mesh combiné.
    #[test]
    fn test_load_m2_model_multi_texture_produces_distinct_parts() {
        let mut cache = M2ModelCache::new();
        if cache.mpq_set.is_none() {
            eprintln!("Archives MPQ non trouvées, test ignoré");
            return;
        }

        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();

        let loaded = cache.load_m2_model(
            r"WORLD\KHAZMODAN\IRONFORGE\PASSIVEDOODADS\TREES\WINTERTREE04.M2",
            None,
            &mut meshes,
            &mut materials,
            &mut images,
        );
        let Some(loaded) = loaded else {
            eprintln!("WinterTree04 introuvable sur ce poste, test ignoré");
            return;
        };

        assert!(loaded.parts.len() >= 2, "Au moins 2 batches attendus");

        let mut texture_handles = std::collections::HashSet::new();
        for (mesh_h, mat_h) in &loaded.parts {
            let mesh = meshes.get(mesh_h).expect("mesh de la partie doit exister");
            assert!(mesh.attribute(Mesh::ATTRIBUTE_POSITION).is_some(), "mesh de partie sans positions");
            let mat = materials.get(mat_h).expect("matériau de la partie doit exister");
            if let Some(tex) = &mat.base_color_texture {
                texture_handles.insert(tex.id());
            }
        }
        assert!(texture_handles.len() >= 2, "au moins 2 textures distinctes");
    }

    /// TSK-1141 : le banc de Dalaran a trois passes ; le reflet additif en coordonnees
    /// d'environnement (ORBREFLECTDARK) n'est plus plaque avec les UV du banc.
    #[test]
    fn tsk1141_le_reflet_d_environnement_du_banc_n_est_pas_plaque() {
        let mut cache = M2ModelCache::new();
        if cache.mpq_set.is_none() {
            eprintln!("Archives MPQ non trouvées, test ignoré");
            return;
        }
        let (mut meshes, mut materials, mut images) = (Assets::<Mesh>::default(), Assets::<StandardMaterial>::default(), Assets::<Image>::default());
        let banc = cache
            .load_m2_model(r"WORLD\EXPANSION02\DOODADS\DALARAN\DALARAN_BENCH01.M2", None, &mut meshes, &mut materials, &mut images)
            .expect("banc de Dalaran");
        assert_eq!(banc.parts.len(), 2, "base opaque et base en transparence, sans le reflet");
        assert!(banc.parts.iter().all(|(_, m)| !matches!(materials.get(m).map(|m| m.alpha_mode), Some(AlphaMode::Add))));
    }

    #[cfg(feature = "cata")]
    /// TSK-1222 E2 : depuis le CASC 4.4 seul, le cache du client resout une apparence de creature par
    /// les DBC fabriques et prepare son modele (FileDataID) ; idem pour un doodad de tuile (E3).
    #[test]
    fn tsk1222_creature_et_doodad_cata_depuis_le_casc() {
        let Some(casc) = quest3d_donnees_cata::client_cata_de_test() else { return };
        let set = std::sync::Arc::new(quest3d_donnees_cata::ouvrir(std::path::Path::new(&casc)).expect("CASC"));
        assert_eq!(normalize_m2_path(" fdid:126488 "), "fdid:126488");
        assert_eq!(normalize_m2_path("Creature/Wolf/Wolf.mdx"), "Creature\\Wolf\\Wolf.m2");
        let cache = M2ModelCache::with_mpq_set(set.clone());
        let (modele, texture) = cache.resolve_creature_display(100).expect("apparence 100 (loup)");
        let (modele, texture) = (modele.to_string(), texture.map(str::to_string));
        println!("loup : {modele}, texture {texture:?}");
        assert!(modele.starts_with("fdid:"));
        assert!(prechauffer_m2(&set, &modele, texture.as_deref()).is_some(), "modele du loup");
        let tuile = crate::adt_loader::load_adt_tile_from_set(&set, "Azeroth", 32, 48, 0.0, 0.0).expect("Azeroth_32_48");
        let mut noms: Vec<_> = tuile.mddf_placements.iter().map(|d| d.name.clone()).collect();
        noms.sort();
        noms.dedup();
        let ratés: Vec<_> = noms.iter().filter(|n| prechauffer_m2(&set, n, None).is_none()).collect();
        println!("doodads d'Elwynn : {} modeles distincts, {} non prepares {:?}", noms.len(), ratés.len(), ratés.iter().take(5).collect::<Vec<_>>());
        assert!(ratés.is_empty());
    }

    #[cfg(feature = "cata")]
    /// TSK-1222 : un PNJ humain de Cataclysm 4.4 (MD21) : la sequence Stand (0) lue par le chemin du
    /// client donne des quaternions unitaires sur tous ses os (avant : octets decales de 8, rotations folles).
    #[test]
    fn tsk1222_les_animations_d_un_md21_sont_lues_dans_son_bloc_md20() {
        let Some(casc) = quest3d_donnees_cata::client_cata_de_test() else { return };
        let set = std::sync::Arc::new(quest3d_donnees_cata::ouvrir(std::path::Path::new(&casc)).expect("CASC"));
        let brut = set.read("fdid:119940").expect("humain (CreatureDisplayInfo 5814)");
        let cache = M2ModelCache::with_mpq_set(set);
        let (m2, octets) = cache.modele_m2_brut("fdid:119940").unwrap();
        let stand = m2.animations.iter().position(|a| a.id == 0).expect("Stand");
        let compter = |o: &[u8]| {
            let (mut quats, mut unitaires) = (0, 0);
            for os in 0..m2.bones.len() {
                for q in m2.extract_bone_anim_data(o, os, stand).rotation.map(|r| r.values_f32).unwrap_or_default() {
                    quats += 1;
                    let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
                    unitaires += usize::from((n - 1.0).abs() < 0.01);
                }
            }
            (unitaires, quats)
        };
        let (avant, apres) = (compter(&brut), compter(&octets));
        println!("Stand, {} os : fichier entier {}/{} quaternions unitaires ; bloc MD20 {}/{}", m2.bones.len(), avant.0, avant.1, apres.0, apres.1);
        assert!(apres.1 > 0 && apres.0 == apres.1, "bloc MD20");
        // Fichier entier : decalages faux, les pistes sortent vides ou fausses (mesure : 0/0) ; sinon le test ne prouve rien.
        assert!(avant != apres, "le fichier entier devrait donner d'autres rotations");
    }

    #[cfg(feature = "cata")]
    /// TSK-1261 : client Cata 4.4 seul (sans CharSections), les PNJ de la capture E7 (Eagan Peltskinner
    /// 3251, Marshal McBride 1859) recoivent leur texture precomposee (`BakeName` -> `TextureFileData`)
    /// au lieu d'une peau absente : le chargement reel du client produit une texture de corps non noire.
    #[test]
    fn tsk1261_les_pnj_cata_ont_leur_texture_precomposee() {
        let Some(casc) = quest3d_donnees_cata::client_cata_de_test() else { return };
        let set = std::sync::Arc::new(quest3d_donnees_cata::ouvrir(std::path::Path::new(&casc)).expect("CASC"));
        let mut cache = M2ModelCache::with_mpq_set(set);
        let (mut meshes, mut materials, mut images) = (Assets::<Mesh>::default(), Assets::<StandardMaterial>::default(), Assets::<Image>::default());
        // Ordre du jeu (McBride d'abord) : deux PNJ du meme modele ne partagent pas leur texture.
        for display in [1859u32, 3251] {
            let extra_id = *cache.display_id_to_extra_id.get(&display).expect("apparence humanoide");
            println!("{display} : {:?}", cache.humanoid_extra_info[&extra_id]);
            let bake = cache.humanoid_extra_info[&extra_id].bake.clone();
            assert!(bake.starts_with("fdid:"), "{display} : bake {bake:?}");
            let modele = cache.load_creature_model(display, &mut meshes, &mut materials, &mut images).expect("modele");
            let cle = format!("npc_bake_{bake}");
            let h = cache.textures.get(&cle).unwrap_or_else(|| panic!("{display} : texture precomposee non chargee"));
            let img = images.get(h).expect("image");
            let px = img.data.as_ref().map(|d| d.as_chunks::<4>().0.iter().filter(|p| p[0] as u32 + p[1] as u32 + p[2] as u32 > 30).count() * 100 / (d.len() / 4)).unwrap_or(0);
            println!("{display} : {bake}, {}x{}, {px} % de pixels non noirs, {} parties", img.width(), img.height(), modele.parts.len());
            assert!(px > 50, "{display} : texture presque noire");
            // La texture du corps du modele est bien celle-la.
            assert!(modele.parts.iter().any(|p| materials.get(&p.1).and_then(|m| m.base_color_texture.as_ref()) == Some(h)), "{display} : le corps n'utilise pas la texture precomposee");
        }
        // Chemin du jeu (`net_entities::entity_visual`) : `load_animated_creature`, McBride puis Eagan.
        let mut cache = M2ModelCache::with_mpq_set(cache.mpq_set.clone().unwrap());
        for display in [1859u32, 3251] {
            let (modele, ..) = cache.load_animated_creature(display, &mut meshes, &mut materials, &mut images).expect("modele anime");
            let textures: Vec<_> = modele.parts.iter().filter_map(|p| materials.get(&p.1).and_then(|m| m.base_color_texture.clone())).collect();
            let corps = textures.iter().filter_map(|h| images.get(h)).map(|i| (i.width(), i.height())).collect::<std::collections::BTreeSet<_>>();
            println!("{display} anime : {} parties, {} avec texture, tailles {corps:?}", modele.parts.len(), textures.len());
            assert!(corps.contains(&(1024, 1024)), "{display} anime : texture precomposee absente");
        }
    }

    /// TSK-1180 (diagnostic) : le portail de Darnassus (TELEPORTTREE) garde ses 7 lots, dont le plancher
    /// en bois sur lequel se tiennent les sentinelles. `--nocapture` liste les sous-maillages.
    #[test]
    fn tsk1180_le_portail_de_darnassus_garde_son_plancher() {
        let mut cache = M2ModelCache::new();
        let Some(mpq) = cache.mpq_set.clone() else { return };
        let chemin = r"WORLD\GENERIC\NIGHTELF\PASSIVE DOODADS\TELEPORTTREE\TELEPORTTREE.M2";
        let norm = normalize_m2_path(chemin);
        let m2 = M2Model::parse(&mpq.read(&norm).expect("m2")).expect("m2");
        let skin = M2Skin::parse(&mpq.read(&chemin_du_skin(&m2, &norm)).expect("skin")).expect("skin");
        let ids: Vec<u16> = skin.batches.iter().map(|b| skin.submeshes[b.skin_section_index as usize].id).collect();
        let (mut meshes, mut materials, mut images) = (Assets::<Mesh>::default(), Assets::<StandardMaterial>::default(), Assets::<Image>::default());
        let charge = cache.load_m2_model(chemin, None, &mut meshes, &mut materials, &mut images).expect("portail");
        println!("[TSK-1180] sous-maillages {ids:?} : {} parties chargees sur {} lots", charge.parts.len(), skin.batches.len());
        assert_eq!(charge.parts.len(), skin.batches.len(), "un lot du portail n'est pas dessine");
    }

    /// TSK-1188 : les effets du chevalier de la mort ont des fondus (alpha anime) : sans eux, leurs
    /// quads restaient opaques en permanence (« carres textures transparents »).
    #[test]
    fn tsk1188_les_effets_du_chevalier_de_la_mort_ont_leurs_fondus() {
        let mut cache = M2ModelCache::new();
        if cache.mpq_set.is_none() { return; }
        let (mut meshes, mut materials, mut images) = (Assets::<Mesh>::default(), Assets::<StandardMaterial>::default(), Assets::<Image>::default());
        for c in [r"SPELLS\DeathKnight_IcyTouch.m2", r"Spells\DeathAndDecay_Area_Runes.m2"] {
            let ch = cache.load_m2_model(c, None, &mut meshes, &mut materials, &mut images).expect(c);
            let fondus: Vec<_> = ch.parts.iter().filter_map(|(_, m)| cache.opacites_animees.get(&m.id())).collect();
            assert_eq!(fondus.len(), ch.parts.len(), "{c}");
            assert!(fondus.iter().all(|f| f.duree_ms() > 0 && (0..=f.duree_ms()).step_by(50).any(|t| f.a(t as f32) < 0.5)), "{c} : un fondu doit descendre");
        }
    }

    /// TSK-1191 : le cercle de Mort et decomposition (texture TELEPORTTARGET, cyan) prend la teinte
    /// de sa piste de couleur animee ; laisse blanc, il sortait cyan en jeu (banc10). Et les copies de
    /// materiau par instance gardent leurs UV animes (voir `effets_animes`).
    #[test]
    fn tsk1191_le_cercle_de_mort_et_decomposition_est_teinte() {
        let cache = M2ModelCache::new();
        if cache.mpq_set.is_none() { return; }
        let (m2, _) = cache.modele_m2_brut(r"Spells\DeathAndDecay_Area_Runes.m2").expect("modele");
        let teintes: Vec<[f32; 3]> = m2.couleurs_statiques.iter().filter_map(|c| c.0).collect();
        println!("[tsk1191] teintes {teintes:?}");
        assert_eq!(teintes.len(), m2.couleurs_statiques.len(), "chaque couleur a sa teinte (la premiere, animee, manquait)");
        // Et la teinte animee du cercle se joue : sa piste RGB est lue, et elle change dans le temps.
        let rgb = m2.couleurs_animees.first().cloned().flatten().expect("piste RGB du cercle");
        let (debut, fin) = (rgb[0].valeur(0.0), rgb[0].valeur(*rgb[0].temps.last().unwrap() as f32));
        println!("[tsk1191] rouge du cercle {:?} -> {:?}", rgb[0].valeurs, (debut, fin));
        assert!(rgb[0].valeurs.iter().any(|v| (v - debut).abs() > 0.05), "la teinte du cercle varie");
    }

    /// TSK-1191 : sonde du cercle de Mort et decomposition : par lot, texture, etendue du sous-maillage,
    /// os et premieres cles (rotation, echelle) de la sequence 0. `-- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn tsk1191_sonde_mort_et_decomposition() {
        let cache = M2ModelCache::new();
        if cache.mpq_set.is_none() { return; }
        if let Ok(t) = quest3d_plateforme::env::var("SONDE_BLP") {
            let o = cache.mpq_set.as_ref().unwrap().read(&t).expect("blp absent");
            if let Ok((px, _, _)) = quest3d_formats::blp::decode_blp(&o) {
                let n = (px.len() / 4) as f64;
                let m: Vec<f64> = (0..4).map(|c| px.iter().skip(c).step_by(4).map(|&v| v as f64).sum::<f64>() / n).collect();
                println!("[sonde-blp] moyenne rgba {m:.0?}");
            }
            println!("[sonde-blp] {t} {:?} compression {} alpha {} type {} mips {} taille {}x{} octets {}", &o[0..4], o[8], o[9], o[10], o[11], u32::from_le_bytes(o[12..16].try_into().unwrap()), u32::from_le_bytes(o[16..20].try_into().unwrap()), o.len());
            return;
        }
        if quest3d_plateforme::env::var_os("SONDE_SCAN").is_some() {
            let mpq = cache.mpq_set.as_ref().unwrap();
            let (mut vus, mut trouves) = (0, 0);
            for f in mpq.liste_des_fichiers().iter().filter(|f| { let b = f.to_lowercase(); b.ends_with(".m2") && (b.starts_with("world\\") || b.starts_with("spells\\")) }) {
                let Some(o) = mpq.read(f) else { continue };
                let Ok(m2) = quest3d_formats::m2::M2Model::parse(&o) else { continue };
                vus += 1;
                let cyl: Vec<u32> = m2.bones.iter().map(|b| b.flags).filter(|f| f & 0x8 == 0 && f & 0x70 != 0).collect();
                if !cyl.is_empty() { trouves += 1; if trouves <= 25 { println!("[sonde-scan] {f} {:x?}", cyl); } }
            }
            println!("[sonde-scan] {trouves} modeles a os cylindriques sur {vus}");
            return;
        }
        if let Ok(motif) = quest3d_plateforme::env::var("SONDE_LISTE") {
            for f in cache.mpq_set.as_ref().unwrap().liste_des_fichiers().iter().filter(|f| f.to_lowercase().contains(&motif)) { println!("[sonde-liste] {f}"); }
            return;
        }
        let c_env = quest3d_plateforme::env::var("SONDE_M2").unwrap_or(r"Spells\DeathAndDecay_Area_Runes.m2".into());
        let c = c_env.as_str();
        let (m2, octets) = cache.modele_m2_brut(c).expect("modele");
        let mpq = cache.mpq_set.as_ref().unwrap().clone();
        let skin = M2Skin::parse(&mpq.read(&chemin_du_skin(&m2, &normalize_m2_path(c))).unwrap()).unwrap();
        println!("[sonde] {} sequences, {} os, {} sommets", m2.animations.len(), m2.bones.len(), m2.vertices.len());
        for (i, b) in m2.bones.iter().enumerate().filter(|(_, b)| b.flags & 0x78 != 0) {
            let n = m2.vertices.iter().filter(|v| v.bone_indices.iter().zip(v.bone_weights.iter()).any(|(&o, &w)| w > 0 && o as usize == i)).count();
            println!("[sonde-os] os {i} drapeaux {:#x} cle {} parent {} pivot {:?} sommets(lookup brut) {n}", b.flags, b.key_bone_id, b.parent_bone, b.pivot);
        }
        println!("[sonde] alphas animes {:?}", m2.alphas_animes.iter().map(|p| p.as_ref().map(|p| (p.temps.clone(), p.valeurs.clone()))).collect::<Vec<_>>());
        println!("[sonde] poids animes {:?} poids fixes {:?} lookup {:?}", m2.poids_animes.iter().map(|p| p.as_ref().map(|p| (p.temps.clone(), p.valeurs.clone()))).collect::<Vec<_>>(), m2.poids_statiques, m2.transparency_lookup);
        let (mut me, mut ma, mut im) = (Assets::<Mesh>::default(), Assets::<StandardMaterial>::default(), Assets::<Image>::default());
        let mut c2 = M2ModelCache::new();
        let charge = c2.load_m2_model(c, None, &mut me, &mut ma, &mut im);
        println!("[sonde] charge {}", charge.as_ref().map_or("None".into(), |ch| format!("{} parties", ch.parts.len())));
        if let Some(ch) = charge {
            for (k, (_, m)) in ch.parts.iter().enumerate() {
                let mat = ma.get(m).unwrap();
                println!("[sonde] partie {k} base {:?} unlit {} mode {:?} fondu {} uv {}", mat.base_color.to_linear(), mat.unlit, mat.alpha_mode, c2.opacites_animees.contains_key(&m.id()), c2.animations_uv.contains_key(&m.id()));
            }
        }
        let d1 = m2.extract_bone_anim_data(&octets, 1.min(m2.bones.len() - 1), 0);
        println!("[sonde] os 1 echelle {:?}", d1.scale.as_ref().map(|k| (k.timestamps_ms.clone(), k.values_f32.clone())));
        for (i, b) in skin.batches.iter().enumerate() {
            let sm = &skin.submeshes[b.skin_section_index as usize];
            let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
            let mut os = std::collections::BTreeMap::new();
            for k in 0..sm.vertex_count as usize {
                let v = &m2.vertices[skin.indices[sm.vertex_start as usize + k] as usize];
                for a in 0..3 { lo[a] = lo[a].min(v.position[a]); hi[a] = hi[a].max(v.position[a]); }
                *os.entry(v.bone_indices[0]).or_insert(0) += 1;
            }
            let tex = m2.texture_lookup_table.get(b.texture_combo_index as usize).and_then(|&t| m2.textures.get(t as usize)).map(|t| t.filename.clone()).unwrap_or_default();
            println!("[sonde] lot {i} poids_combo {} transfo {} drapeaux_rendu {:?}", b.texture_weight_combo_index, b.texture_transform_combo_index, m2.render_flags.get(b.material_index as usize).map(|r| (r.flags, r.blending_mode)));
            println!("[sonde] lot {i} {tex} couleur {} etendue x {:.1}..{:.1} y {:.1}..{:.1} z {:.1}..{:.1} os {os:?}", b.color_index, lo[0], hi[0], lo[1], hi[1], lo[2], hi[2]);
            for &o in os.keys() {
                let osd = m2.bone_lookup_table.get(sm.bone_combo_index as usize + o as usize).copied().unwrap_or(o as u16) as usize;
                let d = m2.extract_bone_anim_data(&octets, osd, 0);
                println!("[sonde]    os {osd} parent {} drapeaux {:#x} pivot {:?} rot0 {:?} ech0 {:?}", m2.bones[osd].parent_bone, m2.bones[osd].flags, m2.bones[osd].pivot, d.rotation.as_ref().and_then(|r| r.values_f32.first()), d.scale.as_ref().and_then(|r| r.values_f32.first()));
            }
        }
    }

    /// TSK-1188 : sonde des modeles d'effet du chevalier de la mort et de quelques autres : os panneaux,
    /// os animes (sequence Stand). `cargo test --bin quest3d tsk1188_sonde -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn tsk1188_sonde_des_modeles_d_effet() {
        let mut cache = M2ModelCache::new();
        if cache.mpq_set.is_none() { return; }
        let (mut meshes, mut materials, mut images) = (Assets::<Mesh>::default(), Assets::<StandardMaterial>::default(), Assets::<Image>::default());
        for c in [r"SPELLS\DeathKnight_IcyTouch.m2", r"Spells\DeathKnight_PlagueStrikeCaster_Impact.m2", r"Spells\DeathAndDecay_Area_Runes.m2", r"Spells\Ice_Precast_Med_Hand.m2", r"Spells\Blizzard_Spawn2.m2", r"spells\wrath_impact_chest.m2"] {
            let Some(ch) = cache.load_m2_model(c, None, &mut meshes, &mut materials, &mut images) else { println!("[sonde] {c} : absent"); continue };
            let halos: usize = ch.panneaux.iter().flatten().map(|(_, h)| h.len()).sum();
            let anime = cache.modele_m2_brut(c).is_some_and(|(m2, o)| crate::m2_anim_loader::a_une_sequence_stand(&m2, &o));
            let fondus = ch.parts.iter().filter(|(_, m)| cache.opacites_animees.contains_key(&m.id())).count();
            println!("[sonde] {c} : {} parties, {halos} halos, Stand anime {anime}, {fondus} fondus", ch.parts.len());
        }
    }

    /// TSK-1179 : le Wisp (affichage 10045, Skin1 `Wisp`, Skin2 `WispGlow`) a des lots de type 11 et 12 ;
    /// le lot de type 12 prenait `Wisp` (boite texturee) : il faut Wisp, WispGlow et STAR2_32.
    #[test]
    fn tsk1179_le_lot_de_type_12_prend_la_peau_2() {
        let mut cache = M2ModelCache::new();
        if cache.mpq_set.is_none() {
            eprintln!("Archives MPQ non trouvées, test ignoré");
            return;
        }
        let (chemin, peau) = cache.resolve_creature_display(10045).map(|(c, p)| (c.to_string(), p.map(str::to_string))).expect("affichage 10045");
        assert_eq!(peau.as_deref(), Some("Wisp"));
        let (mut meshes, mut materials, mut images) = (Assets::<Mesh>::default(), Assets::<StandardMaterial>::default(), Assets::<Image>::default());
        let charge = cache.load_m2_model(&chemin, peau.as_deref(), &mut meshes, &mut materials, &mut images).expect("Wisp.m2");
        let textures: std::collections::HashSet<_> =
            charge.parts.iter().filter_map(|(_, m)| materials.get(m)?.base_color_texture.as_ref().map(|t| t.id())).collect();
        assert_eq!(textures.len(), 3, "Wisp, WispGlow et STAR2_32 attendus");
    }

    #[test]
    fn test_spirit_healer_loading() {
        let mut cache = M2ModelCache::new();
        if cache.mpq_set.is_none() {
            eprintln!("Archives MPQ non trouvées, test ignoré");
            return;
        }

        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();

        // Search for Spirit Healer display_id in display_id_to_model
        let mut spirit_display = None;
        for (&d_id, (path, tex)) in &cache.display_id_to_model {
            if path.to_ascii_lowercase().contains("spirithealer") {
                spirit_display = Some((d_id, path.clone(), tex.clone()));
                break;
            }
        }
        println!("Spirit Healer display resolution: {:?}", spirit_display);

        if let Some((d_id, path, _tex)) = spirit_display {
            println!("Spirit Healer Display ID: {d_id}, Path: {path}");
            let mpq = cache.mpq_set.as_ref().unwrap();
            let m2_bytes = mpq.read(&path).unwrap();
            let m2 = M2Model::parse(&m2_bytes).unwrap();
            println!("SpiritHealer m2 textures: {:?}", m2.textures);
            println!("SpiritHealer m2 render_flags: {:?}", m2.render_flags);
            println!("SpiritHealer m2 texture_lookup_table: {:?}", m2.texture_lookup_table);

            let tex_name = "creature/spirithealer2/spirithealer2.blp";
            if let Some(blp_bytes) = mpq.read(tex_name) {
                println!("Found {}, size: {}", tex_name, blp_bytes.len());
                if let Ok((rgba, w, h)) = quest3d_formats::blp::decode_blp(&blp_bytes) {
                    println!("Decoded BLP: {}x{}, total bytes: {}", w, h, rgba.len());
                    // Print sample pixels
                    let mut sample = Vec::new();
                    for i in (0..rgba.len().min(40)).step_by(4) {
                        sample.push((rgba[i], rgba[i+1], rgba[i+2], rgba[i+3]));
                    }
                    println!("Sample pixels (RGBA): {:?}", sample);
                }
            } else {
                println!("BLP NOT FOUND: {}", tex_name);
            }

            let skin = if let Some(ref embedded) = m2.embedded_skin {
                embedded.clone()
            } else {
                let skin_path = get_skin_path_for_m2(&path);
                let skin_bytes = mpq.read(&skin_path).unwrap();
                M2Skin::parse(&skin_bytes).unwrap()
            };
            println!("Skin batches count: {}", skin.batches.len());
            for (i, b) in skin.batches.iter().enumerate() {
                let tex_lookup = m2.texture_lookup_table.get(b.texture_combo_index as usize);
                let rf = m2.render_flags.get(b.material_index as usize);
                println!("Batch {}: skin_section_index={}, material_index={:?} (rf={:?}), texture_combo_index={} (tex_idx={:?})", 
                    i, b.skin_section_index, b.material_index, rf, b.texture_combo_index, tex_lookup);
            }

            let loaded = cache.load_creature_model(d_id, &mut meshes, &mut materials, &mut images);
            let Some(loaded) = loaded else {
                panic!("Spirit healer doit pouvoir être chargé");
            };
            let mat = materials.get(&loaded.material).expect("material must exist");
            assert!(mat.base_color_texture.is_some(), "Main material must have a texture");
            assert!(matches!(mat.alpha_mode, AlphaMode::Mask(_) | AlphaMode::Blend), "Spirit healer main material must have AlphaMode::Mask or Blend");
            assert!(mat.unlit, "Spirit healer must be unlit (glowing aura)");
        }
    }

    #[test]
    fn test_elf_ears_use_skin_texture_not_hair() {
        let mut cache = M2ModelCache::new();
        let Some(ref _mpq) = cache.mpq_set.clone() else { return; };
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();

        for race in [4, 10] { // NightElf, BloodElf
            for gender in [0, 1] { // Male, Female
                let extra_info = HumanoidExtraInfo {
                    race_id: race,
                    sex_id: gender,
                    skin_id: 0,
                    face_id: 0,
                    hair_style_id: 0,
                    hair_color_id: 0,
                    facial_hair_id: 0,
                    equipped_display_ids: [None; 19],
                    cape_display_id: None,
                    bake: String::new(),
                };
                let loaded = cache.load_animated_character(race, gender, Some(&extra_info), &mut meshes, &mut materials, &mut images);
                assert!(loaded.is_some(), "Character model must load for race={race}, gender={gender}");
                let (loaded_parts, _, _, _) = loaded.unwrap();

                // Check that body parts are loaded with Some(1)
                assert!(!loaded_parts.parts.is_empty(), "Model should have multiple parts");
                let body_parts_count = loaded_parts.part_texture_types.iter().filter(|&&t| t == Some(1)).count();
                assert!(body_parts_count > 0, "Model for race={race} gender={gender} should have body parts with tex_type=1 (including ears)");
            }
        }
    }

    /// TSK-1429 : chemin du jeu (`load_animated_character`, joueur comme PNJ habille) : un torse a manches
    /// ajoute les lots du geoset 802, des gants a geoset les retirent et remplacent 401 par 402, une robe
    /// remplace les jambes 1301 par 1302 et retire les tibias 501.
    #[test]
    fn tsk1429_manches_gants_et_robe_dans_les_parties_du_personnage() {
        let mut cache = M2ModelCache::new();
        let Some(mpq) = cache.mpq_set.clone() else { return };
        let Some(index) = cache.item_display_index.clone() else { return };
        let (mut meshes, mut materials, mut images) = (Assets::<Mesh>::default(), Assets::<StandardMaterial>::default(), Assets::<Image>::default());
        let display = |g: [u32; 3]| *index.geoset_groups.iter().filter(|(_, v)| **v == g).map(|(d, _)| d).min().expect("display");
        let (manches, gants, robe) = (display([1, 0, 0]), display([1, 0, 0]), display([0, 0, 1]));
        let norm = normalize_m2_path(&character_m2_path(1, 0));
        let m2 = M2Model::parse(&mpq.read(&norm).expect("m2")).expect("m2");
        let skin = M2Skin::parse(&mpq.read(&chemin_du_skin(&m2, &norm)).expect("skin")).expect("skin");
        let lots = |pred: &dyn Fn(u16) -> bool| skin.batches.iter().filter(|b| pred(skin.submeshes[b.skin_section_index as usize].id)).count();
        let mut parties = |equipe: &[(usize, u32)]| {
            let mut extra = HumanoidExtraInfo { race_id: 1, ..Default::default() };
            for &(e, d) in equipe {
                extra.equipped_display_ids[e] = Some(d);
            }
            cache.load_animated_character(1, 0, Some(&extra), &mut meshes, &mut materials, &mut images).expect("personnage").0.parts.len()
        };
        let nu = parties(&[]);
        let avec_manches = parties(&[(4, manches)]);
        let avec_gants = parties(&[(4, manches), (9, gants)]);
        let en_robe = parties(&[(4, robe)]);
        println!("[TSK-1429] parties : nu {nu}, manches {avec_manches}, manches+gants {avec_gants}, robe {en_robe}");
        assert!(lots(&|id| id == 802) > 0);
        assert_eq!(avec_manches, nu + lots(&|id| id == 802));
        assert_eq!(avec_gants, nu - lots(&|id| id == 401) + lots(&|id| id == 402));
        // TSK-1429 suite : nu, les jambes 1301 et les tibias 501, ni genouilleres ni groupe 11 ; la robe
        // remplace 1301 par 1302 et masque les tibias.
        assert_eq!(en_robe, nu - lots(&|id| id == 1301 || id == 501) + lots(&|id| id == 1302));
    }

    /// TSK-1449 : les lots de type 8 du geoset 0 (oreilles, machoire, sourcils) prennent la texture `<peau>_Extra.blp`
    /// des archives quand `CharSections` n'en nomme pas : sur les 20 modeles de joueur, tous les lots du geoset 0 sont
    /// dessines, donc la tete n'a pas plus de bords ouverts que le geoset 0 entier du modele (troll femme : 160, contre
    /// 206 quand son lot etait saute). Les taurens (extra nomme par la table) gardent la sienne.
    #[test]
    fn tsk1449_les_lots_extra_du_geoset_0_sont_dessines() {
        let mut cache = M2ModelCache::new();
        let Some(mpq) = cache.mpq_set.clone() else { return };
        let (mut meshes, mut materials, mut images) = (Assets::<Mesh>::default(), Assets::<StandardMaterial>::default(), Assets::<Image>::default());
        let ouverts = |geos: &[quest3d_formats::m2::SubmeshGeometry]| {
            let cle = |p: [f32; 3]| p.map(|c| (c * 1e3).round() as i64);
            let mut aretes = HashMap::<([i64; 3], [i64; 3]), u32>::new();
            for g in geos {
                for t in g.indices.chunks(3) {
                    for k in 0..3 {
                        let (a, b) = (cle(g.positions[t[k] as usize]), cle(g.positions[t[(k + 1) % 3] as usize]));
                        if a != b {
                            *aretes.entry((a.min(b), a.max(b))).or_default() += 1;
                        }
                    }
                }
            }
            aretes.values().filter(|&&n| n == 1).count()
        };
        let mut lots_extra = 0;
        for race in [1u8, 2, 3, 4, 5, 6, 7, 8, 10, 11] {
            for sexe in [0u8, 1] {
                let norm = normalize_m2_path(&character_m2_path(race, sexe));
                let m2 = M2Model::parse(&mpq.read(&norm).expect("m2")).expect("m2");
                let skin = M2Skin::parse(&mpq.read(&chemin_du_skin(&m2, &norm)).expect("skin")).expect("skin");
                let extra = HumanoidExtraInfo { race_id: race, sex_id: sexe, ..Default::default() };
                let charge = cache.load_animated_character(race, sexe, Some(&extra), &mut meshes, &mut materials, &mut images).expect("personnage").0;
                let dessines: std::collections::HashSet<usize> = charge
                    .parts
                    .iter()
                    .filter_map(|(m, _)| cache.meshes.iter().find(|(_, h)| *h == m).and_then(|(k, _)| k.rsplit("::part").next()?.parse().ok()))
                    .collect();
                let section = |lot: usize| skin.batches[lot].skin_section_index as usize;
                let tete: Vec<usize> = (0..skin.batches.len()).filter(|&l| skin.submeshes[section(l)].id == 0).collect();
                let type_8 = |l: &usize| m2.texture_lookup_table.get(skin.batches[*l].texture_combo_index as usize).and_then(|&t| m2.textures.get(t as usize)).is_some_and(|t| t.texture_type == 8);
                lots_extra += tete.iter().filter(|l| type_8(l)).count();
                let manquants: Vec<usize> = tete.iter().copied().filter(|l| !dessines.contains(l)).collect();
                let geos = |lots: &mut dyn Iterator<Item = usize>| lots.filter_map(|l| m2.extract_submesh_geometry(&skin, section(l))).collect::<Vec<_>>();
                let (dessinee, entiere) = (ouverts(&geos(&mut tete.iter().copied().filter(|l| dessines.contains(l)))), ouverts(&geos(&mut tete.iter().copied())));
                println!("{norm} : lots du geoset 0 {tete:?}, manquants {manquants:?}, bords ouverts {dessinee} (modele {entiere})");
                assert!(manquants.is_empty(), "{norm} : lots du geoset 0 non dessines {manquants:?}");
                assert_eq!(dessinee, entiere, "{norm}");
            }
        }
        assert!(lots_extra >= 20, "{lots_extra} lots de type 8 au geoset 0");
        let tauren = cache.char_sections_index.as_ref().expect("CharSections").resolve(quest3d_char::Personnalisation { race: 6, ..Default::default() });
        assert_eq!(texture_extra(&tauren), tauren.skin_extra, "tauren : l'extra de la table");
        let troll = cache.char_sections_index.as_ref().unwrap().resolve(quest3d_char::Personnalisation { race: 8, sexe: 1, peau: 5, ..Default::default() });
        assert!(troll.skin_extra.is_empty());
        assert!(texture_extra(&troll).eq_ignore_ascii_case(r"Character\Troll\Female\TrollFemaleSkin00_05_Extra.blp"), "{}", texture_extra(&troll));
    }

    /// Diagnostic TSK-828 (ignore) : que contient le modele de portail de mage ?
    #[test]
    #[ignore]
    fn tsk828_diagnostic_du_modele_de_portail() {
        let mut cache = M2ModelCache::new();
        if cache.mpq_set.is_none() { return; }
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();
        for nom in [r"World\Generic\ActiveDoodads\SpellPortals\MagePortal_Ironforge.m2", r"World\Generic\ActiveDoodads\SpellPortals\MagePortal_Stormwind.m2", r"WORLD\GENERIC\HUMAN\PASSIVE DOODADS\RUGS\GENERALBEARSKINRUG01.m2"] {
            let loaded = cache.load_m2_model(nom, None, &mut meshes, &mut materials, &mut images);
            println!("{nom} -> {:?} parties", loaded.as_ref().map(|l| l.parts.len()));
            if let Some(mpq) = cache.mpq_set.as_ref() {
                if let Some(b) = mpq.read(nom) {
                    if let Ok(m2) = M2Model::parse(&b) {
                        for t in &m2.textures { println!("  texture M2 type={} nom='{}'", t.texture_type, t.filename); }
                        println!("  lookup={:?} unites={:?}", m2.texture_lookup_table, m2.texture_units);
                        for t in &m2.textures {
                            let r = mpq.read(&t.filename);
                            let dir = r"WORLD\GENERIC\HUMAN\PASSIVE DOODADS\RUGS";
                            for essai in ["BearRug.blp", "BEARRUG.BLP", "BearSkinRug01.blp", "GeneralBearskinRug01.blp", "Bearskinrug.blp", "BearRug01.blp", "BearSkinRug.blp"] { println!("  essai {essai} -> {}", mpq.has_file(&format!(r"{dir}\{essai}"))); }
                            println!("  lecture '{}' -> {:?} octets", t.filename, r.as_ref().map(|b| b.len()));
                            if let Some(b) = r { println!("  decode -> {:?}", quest3d_formats::blp::decode_blp(&b).map(|(_, w, h)| (w, h)).map_err(|e| format!("{e:?}"))); }
                        }
                    }
                }
            }
            if let Some(l) = &loaded {
                let m = materials.get(&l.material).unwrap();
                println!("  materiau : texture={:?} alpha={:?} unlit={} cull={:?} base={:?}", m.base_color_texture.is_some(), m.alpha_mode, m.unlit, m.cull_mode, m.base_color);
            }
        }
    }

    /// Diagnostic TSK-834 (ignore) : lots et textures du modele de Khadgar.
    #[test]
    #[ignore]
    fn tsk834_diagnostic_khadgar() {
        let cache = M2ModelCache::new();
        let Some(mpq) = cache.mpq_set.clone() else { return };
        let nom = r"Creature\HumanMaleCaster\HumanMaleCaster.m2";
        let b = mpq.read(nom).expect("m2");
        let m2 = M2Model::parse(&b).unwrap();
        for (i, t) in m2.textures.iter().enumerate() { println!("tex {i} type={} '{}'", t.texture_type, t.filename); }
        let skin = M2Skin::parse(&mpq.read(&get_skin_path_for_m2(nom)).unwrap()).unwrap();
        for (i, sm) in skin.submeshes.iter().enumerate() { println!("submesh {i} id={} verts={} tris={}", sm.id, sm.vertex_count, sm.index_count / 3); }
        for (i, bt) in skin.batches.iter().enumerate() {
            let tex = m2.texture_lookup_table.get(bt.texture_combo_index as usize).and_then(|&k| m2.textures.get(k as usize)).map(|t| (t.texture_type, t.filename.clone()));
            println!("batch {i} submesh={} tex={tex:?}", bt.skin_section_index);
        }
    }
}

#[cfg(test)]
mod tests_tsk907 {
    use super::*;

    /// TSK-907 : un modele reference par deux tuiles ne devient dormant qu'au second dechargement,
    /// et seuls les dormants au-dela du seuil sont evinces, du plus ancien au plus recent.
    #[test]
    fn tsk1033_la_teinte_et_l_opacite_du_batch_s_appliquent() {
        let m2 = M2Model {
            couleurs_statiques: vec![(Some([0.5, 1.0, 1.0]), Some(0.5)), (None, None)],
            poids_statiques: vec![Some(0.6), None],
            transparency_lookup: vec![0, 1],
            ..Default::default()
        };
        let (t, o) = teinte_et_opacite_du_batch(&m2, 0, 0);
        assert_eq!(t, [0.5, 1.0, 1.0]);
        assert!((o - 0.3).abs() < 1e-6);
        assert_eq!(teinte_et_opacite_du_batch(&m2, 1, 1), ([1.0; 3], 1.0), "pistes animees : neutre");
        assert_eq!(teinte_et_opacite_du_batch(&m2, 0xFFFF, 0xFFFF), ([1.0; 3], 1.0), "sans couleur");
        let mut blend = StandardMaterial { alpha_mode: AlphaMode::Blend, ..default() };
        appliquer_teinte_et_opacite(&mut blend, t, o);
        let c = blend.base_color.to_linear();
        assert!((c.red - 0.5).abs() < 1e-6 && (c.alpha - 0.3).abs() < 1e-6);
        let mut opaque = StandardMaterial::default();
        appliquer_teinte_et_opacite(&mut opaque, [1.0; 3], 0.2);
        assert_eq!(opaque.base_color.to_linear().alpha, 1.0, "l'opacite ne touche pas un opaque");
        let mut mult = StandardMaterial { alpha_mode: AlphaMode::Multiply, ..default() };
        appliquer_teinte_et_opacite(&mut mult, [0.0; 3], 0.0);
        assert_eq!(mult.base_color, Color::WHITE);
    }

    fn modele_de_test() -> LoadedM2Model {
        LoadedM2Model {
            hd: false,
            mesh: Handle::default(),
            material: Handle::default(),
            collider: None,
            bounding_box: M2BoundingBox::default(),
            bounding_sphere_radius: 1.0,
            joints: Vec::new(),
            lights: Vec::new(),
            parts: Vec::new(),
            part_texture_types: Vec::new(),
            panneaux: Vec::new(),
        }
    }

    #[test]
    fn les_references_de_tuiles_bornent_l_eviction() {
        let mut cache = M2ModelCache::new();
        let (a, b, c) = ("World\\A.m2", "World\\B.m2", "World\\C.m2");
        for k in [a, b, c] {
            let cle = normalize_m2_path(k);
            cache.models.insert(format!("{cle}::None"), modele_de_test());
            cache.colliders.insert(cle, None);
        }
        cache.referencer([a, b]);
        cache.referencer([a, c]);
        cache.liberer([a, b]);
        assert_eq!(cache.dormants.iter().cloned().collect::<Vec<_>>(), vec![normalize_m2_path(b)], "a est encore reference par la seconde tuile");
        cache.liberer([a, c]);
        assert_eq!(cache.dormants.len(), 3);
        assert_eq!(cache.evincer_les_dormants(1), 2, "deux dormants au-dela du seuil");
        assert_eq!(cache.models.len(), 1);
        assert!(cache.models.contains_key(&format!("{}::None", normalize_m2_path(c))), "le plus recent reste");
        cache.referencer([c]);
        assert!(cache.dormants.is_empty());
        assert_eq!(cache.evincer_les_dormants(0), 0, "un modele reference n'est jamais evince");
    }
}


#[cfg(test)]
mod tests_tsk775 {
    use super::*;
    use bevy::math::{Mat4, Vec3};

    fn client() -> Option<Arc<MpqSet>> {
        let d = quest3d_mpq::chemin_du_client_de_test();
        MpqSet::open(d, &[format!("{d}/enUS")]).ok().map(Arc::new)
    }

    /// Part des texels non transparents d'une region de l'atlas.
    fn couverture(atlas: &quest3d_char::RawRgbaAtlas, r: quest3d_char::AtlasRegion) -> f32 {
        let mut n = 0;
        for y in r.y..r.y + r.h {
            for x in r.x..r.x + r.w {
                if atlas.data[((y * atlas.width + x) * 4 + 3) as usize] > 0 {
                    n += 1;
                }
            }
        }
        n as f32 / (r.w * r.h) as f32
    }

    /// TSK-775, client reel : la peau composee des PNJ elfes de sang (un `CreatureDisplayInfoExtra` sur huit, race 10)
    /// couvre les regions des bras et des mains : aucun bras « transparent » dans l'atlas.
    #[test]
    fn tsk775_l_atlas_des_elfes_de_sang_couvre_les_bras() {
        let Some(set) = client() else { eprintln!("client WotLK absent : test ignore"); return };
        let cache = M2ModelCache::with_mpq_set(set.clone());
        let (cs, id) = (cache.char_sections_index.clone().unwrap(), cache.item_display_index.clone().unwrap());
        let mut elfes: Vec<(u32, &HumanoidExtraInfo)> = cache.humanoid_extra_info.iter().filter(|(_, e)| e.race_id == 10).map(|(k, e)| (*k, e)).collect();
        elfes.sort_by_key(|(k, _)| *k);
        assert!(elfes.len() > 1000, "{} extras d'elfes de sang", elfes.len());
        let mut pire = 1.0f32;
        for (k, e) in elfes.iter().step_by(8) {
            let atlas = quest3d_char::build_npc_composite_atlas(&set, &cs, &id, e.personnalisation(), &e.equipped_display_ids).expect("atlas");
            for r in [quest3d_char::atlas::REGION_ARM_UPPER, quest3d_char::atlas::REGION_ARM_LOWER, quest3d_char::atlas::REGION_HAND] {
                let c = couverture(&atlas, r);
                pire = pire.min(c);
                assert!(c > 0.9, "extra {k} {:?} : region {r:?} couverte a {c:.2}", e.personnalisation());
            }
        }
        println!("[TSK-775] {} atlas d'elfes de sang verifies, couverture minimale des bras {pire:.3}", elfes.len().div_ceil(8));
    }

    /// TSK-775, client reel (avec et sans correctifs HD) : chargees comme en jeu (`load_animated_creature`), les
    /// parties d'un PNJ elfe de sang (avec et sans `CreatureDisplayInfoExtra`) qui portent les UV des bras sont
    /// dessinees, opaques, texturees, et la texture y est opaque au centre de chaque triangle.
    #[test]
    fn tsk775_les_bras_des_elfes_de_sang_sont_dessines() {
        let Some(set) = client() else { eprintln!("client WotLK absent : test ignore"); return };
        for (profil, set) in [("HD", set.clone()), ("stock", Arc::new(set.sans_correctifs_hd()))] {
            let mut cache = M2ModelCache::with_mpq_set(set);
            let (mut meshes, mut materials, mut images) = (Assets::<Mesh>::default(), Assets::<StandardMaterial>::default(), Assets::<Image>::default());
            for affichage in [15517u32, 15518, 15476, 15475] {
                let (charge, ..) = cache.load_animated_creature(affichage, &mut meshes, &mut materials, &mut images).expect("modele");
                let (mut bras, mut transparents) = (0, 0);
                for (mh, mm) in &charge.parts {
                    let mesh = meshes.get(mh).unwrap();
                    let Some(bevy::mesh::VertexAttributeValues::Float32x2(uvs)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0) else { continue };
                    let Some(indices) = mesh.indices() else { continue };
                    let idx: Vec<usize> = indices.iter().collect();
                    let mat = materials.get(mm).unwrap();
                    let img = mat.base_color_texture.as_ref().and_then(|h| images.get(h));
                    for t in idx.chunks(3) {
                        let u = (uvs[t[0]][0] + uvs[t[1]][0] + uvs[t[2]][0]) / 3.0;
                        let v = (uvs[t[0]][1] + uvs[t[1]][1] + uvs[t[2]][1]) / 3.0;
                        if !(u < 0.5 && v < 0.5) || !matches!(mat.alpha_mode, AlphaMode::Opaque) {
                            continue;
                        }
                        bras += 1;
                        let img = img.unwrap_or_else(|| panic!("{profil} {affichage} : bras sans texture"));
                        let (w, h) = (img.width(), img.height());
                        let x = ((u * w as f32) as u32).min(w - 1);
                        let y = ((v * h as f32) as u32).min(h - 1);
                        if img.data.as_ref().unwrap()[((y * w + x) * 4 + 3) as usize] < 128 {
                            transparents += 1;
                        }
                    }
                }
                println!("[TSK-775] {profil} affichage {affichage} : {bras} triangles de bras opaques, {transparents} sur texel transparent");
                assert!(bras >= 200, "{profil} {affichage} : {bras} triangles de bras");
                assert_eq!(transparents, 0, "{profil} {affichage}");
            }
        }
    }

    /// TSK-775, client reel : la sequence que joue un elfe de sang qui marche (ou court) est bien `Walk` (4) / `Run` (5),
    /// et elle fait bouger les pieds (sous-maillage 501, peau calculee sur le CPU a t0 puis a mi-sequence), alors qu'a
    /// l'arret ils restent en place. Le graphe d'animation des PNJ donne a `Walk` un noeud distinct de `Idle`.
    #[test]
    fn tsk775_un_elfe_de_sang_qui_marche_bouge_les_jambes() {
        use crate::camera_follow::AvatarAnimState;
        let Some(set) = client() else { eprintln!("client WotLK absent : test ignore"); return };
        let mut cache = M2ModelCache::with_mpq_set(set.clone());
        for chemin in [r"Character\BloodElf\Male\BloodElfMale.m2", r"Character\BloodElf\Female\BloodElfFemale.m2"] {
            let (m2, octets, joints) = cache.m2_anime_lu(chemin).unwrap();
            let skin = M2Skin::parse(&set.read(&chemin_du_skin(&m2, chemin)).unwrap()).unwrap();
            let geo = m2.extract_full_geometry(&skin);
            let squelette = quest3d_anim::M2Skeleton::new(quest3d_anim::build_joint_hierarchy(&m2));
            let inverses: Vec<Mat4> = m2.bones.iter().map(|b| Mat4::from_translation(-Vec3::from(b.pivot))).collect();
            let pieds: Vec<usize> = skin
                .submeshes
                .iter()
                .enumerate()
                .filter(|(_, s)| s.id == 501)
                .flat_map(|(i, _)| m2.extract_submesh_geometry(&skin, i).unwrap().original_vertex_indices)
                .collect();
            assert!(!pieds.is_empty());
            let poser = |seq: usize, t: u32| -> Vec<Vec3> {
                let anim: Vec<_> = (0..m2.bones.len()).map(|b| m2.extract_bone_anim_data(&octets, b, seq)).collect();
                let w = squelette.joint_world_matrices(&anim, t);
                pieds
                    .iter()
                    .map(|&v| {
                        let p = Vec3::from(geo.positions[v]);
                        (0..4)
                            .filter(|&k| geo.bone_weights[v][k] > 0.0)
                            .map(|k| {
                                let b = geo.bone_indices[v][k] as usize;
                                (w[b] * inverses[b]).transform_point3(p) * geo.bone_weights[v][k]
                            })
                            .sum()
                    })
                    .collect()
            };
            let mouvement = |etat: AvatarAnimState| -> (u16, f32) {
                let seq = crate::m2_anim_loader::resolve_m2_sequence_idx(&m2, etat).expect("sequence");
                let (a, b) = (poser(seq, 0), poser(seq, m2.animations[seq].duration / 2));
                (m2.animations[seq].id, a.iter().zip(&b).map(|(x, y)| (*x - *y).length()).sum::<f32>() / a.len() as f32)
            };
            let (id_arret, arret) = mouvement(AvatarAnimState::Idle);
            let (id_marche, marche) = mouvement(AvatarAnimState::Walk);
            let (id_course, course) = mouvement(AvatarAnimState::Run);
            println!("[TSK-775] {chemin} : pieds a l'arret {arret:.3}, en marche {marche:.3}, en course {course:.3}");
            assert_eq!((id_arret, id_marche, id_course), (0, 4, 5));
            assert!(arret < 0.05 && marche > 0.2 && course > 0.2, "arret {arret}, marche {marche}, course {course}");

            let (mut clips, mut graphes) = (Assets::<bevy::animation::AnimationClip>::default(), Assets::<bevy::animation::graph::AnimationGraph>::default());
            let (_, noeuds) = crate::m2_anim_loader::build_avatar_animation_graph(&m2, &octets, &joints, &mut clips, &mut graphes);
            let n = |e: AvatarAnimState| noeuds[e as usize];
            assert_ne!(n(AvatarAnimState::Walk), n(AvatarAnimState::Idle), "{chemin} : Walk retombe sur Idle");
            assert_ne!(n(AvatarAnimState::Run), n(AvatarAnimState::Walk), "{chemin} : Run retombe sur Walk");
        }
    }
}
