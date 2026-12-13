use avian3d::prelude::*;
use bevy::asset::RenderAssetUsages;
use bevy::image::Image;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::camera::visibility::RenderLayers;
use quest3d_monde::{SourceKind, WorldDataSource, WorldTile};
use bevy::tasks::futures::check_ready;
use bevy::tasks::{AsyncComputeTaskPool, Task};
use quest3d_bake::BakeDataSource;
use quest3d_mpq::MpqSet;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

use crate::coords::{to_world, world_to_tile};
use crate::menu::SpawnConfig;
use crate::sky::SunDirection;
use crate::world_source::DataSource;
use crate::{objects_dir, placements, water};

/// How many tiles to keep loaded around the camera in each direction —
/// adjustable at runtime from the in-game settings panel (`settings.rs`),
/// since collider generation on placements (the previous bottleneck) is now
/// disabled, tiles stream in fast enough to afford a wider radius than the
/// original fixed radius of 1.
#[derive(Resource)]
pub struct ViewDistance {
    pub radius: i32,
}

impl Default for ViewDistance {
    fn default() -> Self {
        // TSK-767 : `QUEST3D_VIEW_RADIUS` (1 à 8) force le rayon au lancement, pour comparer des
        // distances de vue dans des conditions identiques. Absente : 2 (5x5 tuiles), comme avant.
        let radius = quest3d_plateforme::env::var("QUEST3D_VIEW_RADIUS")
            .ok()
            .and_then(|v| v.parse::<i32>().ok())
            .map(|r| r.clamp(1, 16))
            .unwrap_or(2);
        Self { radius }
    }
}

/// How many placements to spawn per frame while draining a tile's queue.
/// Keeps a dense tile (1000s of placements) from firing that many glTF load
/// requests in a single frame — which bunches up the resulting collider
/// generation into one big stutter once the scenes finish loading. Spread
/// over many frames instead, it reads as a brief ramp-up rather than a freeze.
/// Plafond de placements par trame (borne de sécurité du budget de temps).
const SPAWN_BATCH_MAX: usize = 40;
/// TSK-767 : budget de temps par trame pour instancier des placements, en millisecondes.
/// Réglable par `QUEST3D_SPAWN_BUDGET_MS` ; 4 ms laisse ~12 ms au reste d'une trame à 60 FPS.
const SPAWN_BUDGET_MS_DEFAUT: f32 = 4.0;

pub(crate) fn budget_de_spawn() -> quest3d_plateforme::time::Duration {
    let ms = quest3d_plateforme::env::var("QUEST3D_SPAWN_BUDGET_MS")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(SPAWN_BUDGET_MS_DEFAUT);
    quest3d_plateforme::time::Duration::from_secs_f32(ms / 1000.0)
}

/// Shared scene-space origin: the WoW world (x, y) mapped to `Vec3::ZERO`.
/// Every tile must be positioned relative to this same origin so adjacent
/// tiles line up in one continuous scene.
#[derive(Resource)]
pub struct WorldOrigin {
    pub x: f32,
    pub y: f32,
}

/// TSK-767 : propriété partagée des WMO entre tuiles. Un grand WMO (Hurlevent : ~6 000 doodads)
/// figure dans le MODF de chaque tuile qu'il recouvre ; l'instancier par tuile le multipliait par
/// le nombre de tuiles voisines. Comme `preparedWmoUniqueIds_` de WoWee, il n'est instancié
/// qu'une fois, sous une entité racine propre, rattachée à la durée de vie de TOUTES les tuiles
/// qui le référencent : la racine n'est supprimée que lorsque la dernière a été déchargée.
#[derive(Default)]
pub struct WmoPartages {
    wmos: HashMap<u32, (Entity, HashSet<(i32, i32)>)>,
}

impl WmoPartages {
    /// Déclare que `tuile` référence le WMO `id`. Renvoie `Some(racine)` si la tuile doit
    /// instancier les placements du WMO (premier référent, la racine est créée par
    /// `creer_racine`), `None` s'ils existent déjà sous la racine d'une autre tuile.
    fn referencer(&mut self, id: u32, tuile: (i32, i32), creer_racine: impl FnOnce() -> Entity) -> Option<Entity> {
        match self.wmos.get_mut(&id) {
            Some((_, tuiles)) => {
                tuiles.insert(tuile);
                None
            }
            None => {
                let racine = creer_racine();
                self.wmos.insert(id, (racine, HashSet::from([tuile])));
                Some(racine)
            }
        }
    }

    /// Retire `tuile` de tous les WMO ; renvoie les racines devenues sans référent (à supprimer).
    fn liberer_tuile(&mut self, tuile: (i32, i32)) -> Vec<Entity> {
        let mut orphelines = Vec::new();
        self.wmos.retain(|_, (racine, tuiles)| {
            tuiles.remove(&tuile);
            if tuiles.is_empty() {
                orphelines.push(*racine);
                false
            } else {
                true
            }
        });
        orphelines
    }

    fn vider(&mut self) -> Vec<Entity> {
        self.wmos.drain().map(|(_, (racine, _))| racine).collect()
    }
}

#[derive(Resource, Default)]
pub struct StreamedTiles {
    /// TSK-903 : eau et fouillis d'une tuile posee, a mettre en place une etape par trame.
    differees: VecDeque<((i32, i32), EtapeDifferee)>,
    /// TSK-907 : modeles (M2, WMO) references par chaque tuile posee, rendus au dechargement.
    modeles_par_tuile: HashMap<(i32, i32), (Vec<String>, Vec<String>)>,
    loaded: HashMap<(i32, i32), Entity>,
    /// TSK-1353 : tuiles chargees dont le terrain a change de source (phase Cata) : dechargees, puis rechargees.
    a_recharger: std::collections::HashSet<(i32, i32)>,
    timer: Option<Timer>,
    partages: WmoPartages,
    /// Tuile en cours de chargement sur le pool de calcul (une seule a la fois : la pression de
    /// chargement reste celle d'une tuile, cf. le commentaire de `stream_tiles_system`).
    en_cours: Option<ChargementEnCours>,
    /// Tuiles chargees, pas encore posees : celles du rayon de vue attendent que la file de
    /// placements soit vide ; celles de la couronne (`couronne_a_precharger`) attendent d'entrer
    /// dans le rayon. Evincees des qu'elles s'eloignent.
    prechargees: HashMap<(i32, i32), TuileChargee>,
    /// TSK-911 : maillages sources des modeles de detail du fouillis, partages entre les taches de
    /// chargement (`None` = modele a plusieurs batches, non fusable hors trame). Sans ce cache,
    /// chaque tuile re-parsait et re-decodait les memes `World\NoDXT\Detail\*.m2`.
    sources_du_fouillis: SourcesDuFouillis,
    /// TSK-913 : niveau de terrain des tuiles natives posees ; un reclassement a la fois.
    niveaux: HashMap<(i32, i32), NiveauDeTerrain>,
    reclassement: Option<ReclassementEnCours>,
    /// TSK-959 : tuiles posees sans leurs placements (au-dela du rayon des placements) ; dechargees
    /// des qu'elles rentrent dans ce rayon, pour etre rechargees entieres.
    sans_placements: std::collections::HashSet<(i32, i32)>,
    /// TSK-991 etape 4 ter : tuiles de la carte du joueur 2 (`carte_2.rs`) : `despawn_all` ne
    /// retire que les racines de sa carte (`DeLaCarte2`), jamais celles de l'autre.
    carte_2: bool,
}

type SourcesDuFouillis = Arc<std::sync::Mutex<HashMap<String, Option<Arc<Mesh>>>>>;

impl StreamedTiles {
    /// TSK-991 etape 4 ter : les tuiles de la carte du joueur 2.
    pub fn de_la_carte_2() -> Self {
        Self { carte_2: true, ..Self::default() }
    }

    /// TSK-991 etape 4 ter : tuiles posees (pour les tests et le journal de la carte 2).
    pub fn tuiles_posees(&self) -> Vec<(i32, i32)> {
        let mut t: Vec<(i32, i32)> = self.loaded.keys().copied().collect();
        t.sort_unstable();
        t
    }

    /// TSK-991 etape 4 ter (tests sans fenetre) : declare la tuile `tuile` posee sous `racine`.
    #[cfg(test)]
    pub(crate) fn marquer_posee(&mut self, tuile: (i32, i32), racine: Entity) {
        self.loaded.insert(tuile, racine);
    }

    /// TSK-736 : la tuile est-elle chargee ? (sol du joueur pret.)
    pub fn contient(&self, tuile: (i32, i32)) -> bool {
        self.loaded.contains_key(&tuile)
    }

    /// TSK-1200 : (tuiles posees, tuiles prechargees en attente de pose, tuile en cours de lecture).
    pub fn etat_du_flux(&self) -> (usize, usize, Option<(i32, i32)>) {
        (self.loaded.len(), self.prechargees.len(), self.en_cours.as_ref().map(|c| c.tuile))
    }

    /// Despawns every currently streamed tile and forgets them — used when
    /// teleporting to a new continent/point, since the old tiles are no
    /// longer near the (reset) camera and would otherwise leak as orphaned
    /// entities far from the new origin.
    ///
    /// Vide aussi les volumes d'eau : ils sont en coordonnees de scene de
    /// l'ancienne origine et feraient nager a l'arrivee (TSK-695).
    pub fn despawn_all(&mut self, commands: &mut Commands, water_volumes: &mut water::WaterVolumes) {
        // Un chargement en vol ou deja prechargé vise l'ancienne origine : abandonner la tache
        // (son `Drop` l'annule) et les resultats.
        self.en_cours = None;
        self.prechargees.clear();
        self.niveaux.clear();
        self.reclassement = None;
        // TSK-1163 : une seule suppression en masse (Bevy 0.20 `despawn_all`) pour toutes les racines.
        self.loaded.clear();
        self.partages.vider();
        // TSK-991 etape 4 ter : chaque carte ne retire que ses racines (la carte 1, seule a un joueur,
        // n'en voit aucune de la carte 2 : meme effet qu'avant).
        if self.carte_2 {
            commands.despawn_all::<(With<RacineDeTuile>, With<DeLaCarte2>)>();
        } else {
            commands.despawn_all::<(With<RacineDeTuile>, Without<DeLaCarte2>)>();
        }
        water_volumes.clear();
    }
}

/// TSK-991 etape 4 ter : reglages d'une passe de streaming. Absente a un joueur (et pour la carte 1
/// quand une seule carte est chargee) : la camera principale et `ViewDistance`, comme avant. La
/// passe de la carte du joueur 2 la pose avec le centre de son avatar ; quand deux cartes sont
/// chargees, la carte 1 la porte avec son rayon reduit (`quest3d_multi::cartes::rayon_a_deux_cartes`).
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq)]
pub struct PasseDeCarte {
    /// Centre du streaming (scene) a la place de la camera principale.
    pub centre: Option<Vec3>,
    /// Rayon de vue a la place de `ViewDistance`.
    pub rayon: Option<i32>,
}

/// TSK-991 etape 4 ter : demontage d'une carte (celle du joueur 2, ressources echangees par
/// `carte_2.rs`) : tuiles et WMO partages retires, file de placements videe, modeles rendus aux
/// caches.
pub fn tout_decharger_system(
    mut commands: Commands,
    mut assets: TileAssets,
    mut streamed: ResMut<StreamedTiles>,
    mut spawn_queue: ResMut<PlacementSpawnQueue>,
    mut water_volumes: ResMut<water::WaterVolumes>,
) {
    spawn_queue.clear();
    streamed.differees.clear();
    let toutes: Vec<(i32, i32)> = streamed.modeles_par_tuile.keys().copied().collect();
    streamed.despawn_all(&mut commands, &mut water_volumes);
    liberer_les_modeles(&mut streamed, &mut assets, &toutes);
}

/// TSK-1163 : racine d'une tuile ou d'un WMO partage entre tuiles (supprimees ensemble par
/// `StreamedTiles::despawn_all`).
#[derive(Component)]
pub struct RacineDeTuile;

/// TSK-1430 (diagnostic des pertes du GPU Adreno) : `QUEST3D_SANS=eau,fouillis,decors,wmo` ne pose pas ces
/// contenus ; `QUEST3D_SANS_MODELES=mot1,mot2` ne pose pas les placements dont le chemin contient un des mots.
pub fn contenu_coupe(nom: &str) -> bool {
    static S: std::sync::LazyLock<Vec<String>> = std::sync::LazyLock::new(|| {
        quest3d_plateforme::env::var("QUEST3D_SANS").unwrap_or_default().split(',').map(|m| m.trim().to_ascii_lowercase()).filter(|m| !m.is_empty()).collect()
    });
    S.iter().any(|m| m == nom)
}

fn contenu_coupe_par_modele(chemin: &str) -> bool {
    static S: std::sync::LazyLock<Vec<String>> = std::sync::LazyLock::new(|| {
        quest3d_plateforme::env::var("QUEST3D_SANS_MODELES").unwrap_or_default().split(',').map(|m| m.trim().to_ascii_lowercase()).filter(|m| !m.is_empty()).collect()
    });
    !S.is_empty() && {
        let c = chemin.to_ascii_lowercase();
        S.iter().any(|m| c.contains(m.as_str()))
    }
}

/// Placements still waiting to be spawned for the tile currently being
/// loaded — drained within a per-frame time budget, once per frame, independently
/// of `StreamedTiles`'s slower tile add/remove timer.
#[derive(Resource, Default)]
#[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
pub struct PlacementSpawnQueue {
    tile: Option<(i32, i32)>,
    parent: Option<Entity>,
    /// TSK-320 (DEC-015) : chaque placement en attente porte désormais son
    /// propre `DataSource` à forcer (Bake/Mpq/Auto -- inchangé hors mode
    /// `Dual`, où c'est toujours `data_sources.mode`) et son `RenderLayers`
    /// (`RenderLayers::default()` -- layer 0 partagé -- hors mode `Dual`).
    /// Permet de mettre en file les placements des DEUX côtés (bake ET mpq)
    /// d'une même tuile sans dupliquer toute la logique de drainage.
    ///
    /// TSK-767 : le dernier élément est la racine partagée d'un WMO (cf. `WmoPartages`) sous
    /// laquelle instancier le placement ; `None` = enfant de la tuile (`parent`).
    ///
    /// Le `CleModele` est le modele MPQ a preparer hors du thread principal (`PrechauffeModeles`) ;
    /// tant qu'il est en vol, le placement attend son tour sans bloquer les autres.
    remaining: Vec<(crate::world_source::DataSource, RenderLayers, placements::Placement, Option<Entity>, Option<placements::CleModele>)>,
    /// TSK-841 : la file vient d'etre remplie, dans l'ordre du fichier ADT : a trier du plus proche de la camera au plus lointain.
    a_trier: bool,
}

impl PlacementSpawnQueue {
    /// Indique si des placements (structures WMO, doodads M2) sont encore en file d'attente d'instanciation.
    pub fn is_active(&self) -> bool {
        !self.remaining.is_empty()
    }

    /// Drops any placements still queued for the tile being despawned by
    /// `StreamedTiles::despawn_all` — their `parent` entity is about to be
    /// gone, so spawning them would orphan scenes onto a dead parent.
    pub fn clear(&mut self) {
        self.tile = None;
        self.parent = None;
        self.remaining.clear();
    }

    /// TSK-1200 : tuile dont les placements sont en file.
    pub fn tuile(&self) -> Option<(i32, i32)> {
        self.tile
    }

    /// TSK-1200 : nombre de placements restant a instancier.
    pub fn restants(&self) -> usize {
        self.remaining.len()
    }

    /// TSK-1200 : diagnostic de l'ecran de chargement : nombre de placements dont le modele est encore
    /// en preparation, et les `n` premiers modeles de la file (avec ` (prechauffe)` s'ils attendent).
    pub fn apercu(&self, prechauffe: &PrechauffeModeles, n: usize) -> (usize, Vec<String>) {
        let attend = |cle: &Option<placements::CleModele>| cle.as_ref().is_some_and(|c| prechauffe.en_vol(c));
        let en_attente = self.remaining.iter().filter(|r| attend(&r.4)).count();
        let premiers = self
            .remaining
            .iter()
            .take(n)
            .map(|r| if attend(&r.4) { format!("{} (prechauffe)", r.2.model) } else { r.2.model.clone() })
            .collect();
        (en_attente, premiers)
    }
}

/// TSK-1200 : nom lisible d'un modele a preparer (journal de l'ecran de chargement).
fn nom_de_cle(cle: &placements::CleModele) -> String {
    match cle {
        placements::CleModele::M2(p, _) | placements::CleModele::Wmo(p) => p.clone(),
        placements::CleModele::Atlas(_) => "atlas composite".to_string(),
    }
}

#[derive(bevy::ecs::system::SystemParam)]
pub struct TileAssets<'w> {
    pub meshes: ResMut<'w, Assets<Mesh>>,
    pub materials: ResMut<'w, Assets<StandardMaterial>>,
    pub terrain_materials: ResMut<'w, Assets<quest3d_monde::TerrainMaterial>>,
    pub water_materials: ResMut<'w, Assets<water::WaterMaterial>>,
    pub images: ResMut<'w, Assets<Image>>,
    pub wmo_cache: ResMut<'w, crate::wmo_loader::WmoModelCache>,
    pub m2_cache: Option<ResMut<'w, crate::m2_loader::M2ModelCache>>,
}

/// TSK-316 : facteur de répétition (tiling) par chunk du terrain natif MPQ,
/// même valeur par défaut que `build_turtle_ground.py --repeat` côté bake.
const NATIVE_TERRAIN_REPEAT: f32 = 4.0;

/// TSK-1386 : le client Retail repete chaque texture 8 fois par chunk (wow.export : `uv * 16 * 8 / echelle`, echelle 1
/// sans `MTXP`) ; WotLK et Cata gardent leur valeur.
fn repetition_du_sol() -> f32 {
    if crate::personnages_hd::retail_actif() { 8.0 } else { NATIVE_TERRAIN_REPEAT }
}

/// TSK-1386 : melange Retail (couche dominante accentuee) dans `terrain.wesl`.
fn melange_retail() -> f32 {
    if crate::personnages_hd::retail_actif() { 1.0 } else { 0.0 }
}

/// TSK-1386 : force du speculaire du sol (alpha des textures `_s`) ; en Retail seulement, WotLK et Cata inchanges.
fn brillance_du_sol() -> f32 {
    if crate::personnages_hd::retail_actif() { 0.6 } else { 0.0 }
}

/// TSK-1415 : bande de sable mouille des rives (`terrain.wesl`) : assombrie et un peu brillante de
/// `RIVE_SOUS_L_EAU` yards sous le niveau de l'eau a `RIVE_AU_DESSUS` yards au-dessus, en fondu.
const RIVE_AU_DESSUS: f32 = 2.0;
const RIVE_SOUS_L_EAU: f32 = 4.0;

/// TSK-1415 : uniforme `rive` du materiau du terrain ; `QUEST3D_SABLE_MOUILLE=0` coupe l'effet.
fn rive_du_sable_mouille() -> Vec4 {
    let actif = quest3d_plateforme::env::var("QUEST3D_SABLE_MOUILLE").map_or(true, |v| v.trim() != "0");
    Vec4::new(if actif { 1.0 } else { 0.0 }, RIVE_AU_DESSUS, RIVE_SOUS_L_EAU, 0.0)
}

/// Niveaux de mip de l'atlas du sol : 256 -> 8 texels par case. Plus bas, le filtrage d'une case
/// deborderait sur sa voisine de l'atlas (les cases sont empilees verticalement).
const NIVEAUX_DE_L_ATLAS: u32 = 6;

/// Chaine de mipmaps d'un atlas vertical de `cases` cases carrees de `cote` texels (RGBA8 sRGB) :
/// chaque case est reduite seule (moyenne 2x2 en lumiere lineaire), donc un niveau reste un atlas
/// vertical des memes cases. Niveau 0 d'abord, comme l'attend wgpu.
fn chaine_de_l_atlas(niveau0: Vec<u8>, cote: u32, cases: u32) -> (Vec<u8>, u32) {
    let vers_lin: Vec<f32> = (0..256).map(|v| { let c = v as f32 / 255.0; if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) } }).collect();
    let vers_srgb = |l: f32| -> u8 {
        let c = if l <= 0.003_130_8 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 };
        (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
    };
    let mut donnees = niveau0;
    let mut debut = 0usize;
    let mut c = cote as usize;
    let mut niveaux = 1;
    while niveaux < NIVEAUX_DE_L_ATLAS && c >= 2 {
        let demi = c / 2;
        let largeur = c; // l'atlas fait une case de large
        let mut suivant = Vec::with_capacity(demi * demi * cases as usize * 4);
        for y in 0..demi * cases as usize {
            // Les lignes 2y et 2y+1 restent dans la meme case : c est pair.
            for x in 0..demi {
                for canal in 0..4 {
                    let px = |xx: usize, yy: usize| donnees[debut + (yy * largeur + xx) * 4 + canal];
                    let v = [px(2 * x, 2 * y), px(2 * x + 1, 2 * y), px(2 * x, 2 * y + 1), px(2 * x + 1, 2 * y + 1)];
                    suivant.push(if canal == 3 {
                        ((v.iter().map(|&a| a as u32).sum::<u32>() + 2) / 4) as u8
                    } else {
                        vers_srgb(v.iter().map(|&a| vers_lin[a as usize]).sum::<f32>() / 4.0)
                    });
                }
            }
        }
        debut = donnees.len();
        donnees.extend(suivant);
        c = demi;
        niveaux += 1;
    }
    (donnees, niveaux)
}

/// L'atlas du sol avec ses mipmaps et un filtrage anisotrope : sans eux, la texture repetee
/// (herbe, terre) moirait en bandes ondulees a distance moyenne (constate sur le PC, TSK-1009).
/// `terrain.wesl` echantillonne deja par `textureSampleGrad`, avec les derivees de l'UV repete.
fn image_de_l_atlas(niveau0: Vec<u8>, cote: u32, cases: u32) -> Image {
    let (donnees, niveaux) = chaine_de_l_atlas(niveau0, cote, cases);
    let mut image = Image::new_uninit(
        Extent3d { width: cote, height: cote * cases, depth_or_array_layers: 1 },
        TextureDimension::D2,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.texture_descriptor.mip_level_count = niveaux;
    image.data = Some(donnees);
    image.sampler = bevy::image::ImageSampler::Descriptor(bevy::image::ImageSamplerDescriptor {
        address_mode_u: bevy::image::ImageAddressMode::Repeat,
        address_mode_v: bevy::image::ImageAddressMode::ClampToEdge,
        mag_filter: bevy::image::ImageFilterMode::Linear,
        min_filter: bevy::image::ImageFilterMode::Linear,
        mipmap_filter: bevy::image::ImageFilterMode::Linear,
        anisotropy_clamp: 8,
        ..Default::default()
    });
    image
}

/// Étend un canevas RGB8 en RGBA8 (alpha = 255) -- `Image::new` de Bevy exige
/// un format à 4 canaux, `terrain.wesl` n'utilise de toute façon que `.rgb`.
fn rgb_to_rgba(rgb: &[u8]) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(rgb.len() / 3 * 4);
    for chunk in rgb.as_chunks::<3>().0.iter() {
        rgba.extend_from_slice(chunk);
        rgba.push(255);
    }
    rgba
}

/// Charge une tuile via le backend MPQ natif (ADT) depuis le `MpqSet` deja monte par les caches
/// modeles (`mpq_monte`). Ne touche ni au `World` ni aux `Assets` : appelable hors du thread principal.
pub(crate) fn load_native_tile(
    mpq_set: &Arc<MpqSet>,
    continent: &str,
    tx: i32,
    ty: i32,
    origin_x: f32,
    origin_y: f32,
) -> Option<WorldTile> {
    crate::world_source::MpqDataSource::new(mpq_set.clone()).load_tile(continent, tx, ty, origin_x, origin_y)
}

/// MPQ monte, quel que soit le cache qui le porte.
pub(crate) fn mpq_monte(assets: &TileAssets) -> Option<Arc<MpqSet>> {
    assets
        .wmo_cache
        .mpq_set()
        .or(assets.m2_cache.as_ref().and_then(|c| c.mpq_set.as_ref()))
        .cloned()
}

/// TSK-913 : niveau de detail du terrain natif. `Fin` = grille complete (145 sommets par chunk) et
/// collider ; `Grossier` = grille 9x9 (81 sommets), sans collider ni fouillis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NiveauDeTerrain {
    Fin,
    Grossier,
}

/// TSK-959 : rayon du terrain fin (`quest3dDetailRadius`, `QUEST3D_TERRAIN_LOD_RAYON` au lancement,
/// 1 par defaut ; 0 : tout fin) et rayon des placements (`quest3dPlacementRadius`, 16 par defaut :
/// tout le rayon de vue). Au-dela du rayon des placements, une tuile n'est que du sol grossier :
/// c'est ce qui rend une distance de vue de 12 a 16 tuiles tenable en memoire.
pub static RAYON_DE_DETAIL: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(i32::MIN);
pub static RAYON_DES_PLACEMENTS: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(16);

pub fn rayon_de_detail() -> i32 {
    use std::sync::atomic::Ordering::Relaxed;
    let v = RAYON_DE_DETAIL.load(Relaxed);
    if v != i32::MIN {
        return v;
    }
    let initial = quest3d_plateforme::env::var("QUEST3D_TERRAIN_LOD_RAYON").ok().and_then(|v| v.parse::<i32>().ok()).unwrap_or(1);
    RAYON_DE_DETAIL.store(initial, Relaxed);
    initial
}

pub fn rayon_des_placements() -> i32 {
    RAYON_DES_PLACEMENTS.load(std::sync::atomic::Ordering::Relaxed)
}

/// Niveau voulu pour une tuile selon sa distance (Tchebychev) au centre : fin jusqu'au rayon de
/// detail, grossier au-dela ; `0` desactive le LOD.
fn niveau_voulu(centre: (i32, i32), tuile: (i32, i32)) -> NiveauDeTerrain {
    let rayon = rayon_de_detail();
    if rayon <= 0 || tuile_a_portee(centre, rayon, tuile) {
        NiveauDeTerrain::Fin
    } else {
        NiveauDeTerrain::Grossier
    }
}

/// TSK-913 : l'entite du terrain natif d'une tuile, pour echanger son maillage au changement de
/// niveau sans toucher aux placements.
#[derive(Component)]
pub struct TerrainDeTuile {
    pub tuile: (i32, i32),
    pub with_collider: bool,
}

/// Reclassement du terrain d'une tuile posee vers un autre niveau, sur le pool de calcul.
struct ReclassementEnCours {
    tuile: (i32, i32),
    niveau: NiveauDeTerrain,
    tache: Task<Option<(Mesh, Option<Collider>)>>,
}

/// Tout ce qu'une tuile produit hors du thread principal : lecture MPQ ou bake, parse de l'ADT,
/// maillage et collider du terrain, couches de sol, eau (MH2O du terrain et MLIQ des WMO). Ne
/// restent au thread principal que l'upload des assets et le spawn des entites (`poser_la_tuile`).
pub(crate) struct TuileChargee {
    /// Niveau de detail du terrain natif demande au chargement (TSK-913).
    niveau: NiveauDeTerrain,
    /// Un cote par pipeline (deux en mode `Dual`).
    cotes: Vec<CoteCharge>,
    surfaces_d_eau: Vec<water::WaterSurface>,
    volumes_d_eau: Vec<water::WaterBox>,
}

/// Un pipeline d'une tuile chargee : source, calque de rendu, collider ou non, donnees, et pour
/// chaque placement le modele MPQ a prechauffer (resolu ici, hors du thread principal).
pub(crate) struct CoteCharge {
    mode: DataSource,
    layers: RenderLayers,
    with_collider: bool,
    tuile: WorldTile,
    cles: Vec<Option<placements::CleModele>>,
    /// TSK-911 : fouillis de sol deja fusionne (les touffes restantes sont dans `tuile.ground_clutter`).
    fouillis: Vec<crate::ground_clutter::FouillisFusionne>,
    /// Modeles de detail prepares pour `fouillis` (materiaux a deposer dans le cache avant la pose).
    prechauffes_m2: Vec<(String, crate::m2_loader::M2Prechauffe)>,
}

impl CoteCharge {
    fn new(
        mode: DataSource,
        layers: RenderLayers,
        with_collider: bool,
        mut tuile: WorldTile,
        mpq: Option<&Arc<MpqSet>>,
        sources: &SourcesDuFouillis,
    ) -> Self {
        let models_dir = PathBuf::from(objects_dir()).join("models");
        let cles = tuile.placements.iter().map(|p| placements::cle_modele(&models_dir, p, mode)).collect();

        // TSK-911 : fusion du fouillis ici, sur le pool de calcul. Un modele de detail a plusieurs
        // batches garde l'ancien chemin (`poser_le_fouillis`, par partie).
        let mut prechauffes_m2: Vec<(String, crate::m2_loader::M2Prechauffe)> = Vec::new();
        let mut fouillis = Vec::new();
        if let (Some(mpq), false) = (mpq, tuile.ground_clutter.is_empty()) {
            let mut modeles: Vec<&str> = tuile.ground_clutter.iter().map(|i| i.model.as_str()).collect();
            modeles.sort_unstable();
            modeles.dedup();
            let mut fusables: HashMap<String, Arc<Mesh>> = HashMap::new();
            for modele in modeles {
                let connu = sources.lock().ok().and_then(|s| s.get(modele).cloned());
                let source = match connu {
                    Some(source) => source,
                    None => {
                        // Premiere rencontre : preparation complete (le materiau ira au cache), et le
                        // maillage source est partage avec les tuiles suivantes.
                        let source = crate::m2_loader::prechauffer_m2(mpq, modele, None).and_then(|p| {
                            let source = (p.skin.batches.len() <= 1).then(|| Arc::new(p.mesh.clone()));
                            prechauffes_m2.push((modele.to_string(), p));
                            source
                        });
                        if let Ok(mut s) = sources.lock() {
                            s.insert(modele.to_string(), source.clone());
                        }
                        source
                    }
                };
                if let Some(source) = source {
                    fusables.insert(modele.to_string(), source);
                }
            }
            let (fusions, restes) =
                crate::ground_clutter::fusionner_le_fouillis(&tuile.ground_clutter, |m| fusables.get(m).map(|a| a.as_ref()));
            if !restes.is_empty() {
                debug!("[fouillis] {} touffe(s) a plusieurs batches posees par l'ancien chemin", restes.len());
            }
            fouillis = fusions;
            tuile.ground_clutter = restes;
        }
        Self { mode, layers, with_collider, tuile, cles, fouillis, prechauffes_m2 }
    }
}

/// Preparation des modeles M2/WMO hors du thread principal, avant leur tour dans la file de
/// placements : `spawn_placement` n'a plus que des `Assets::add` a faire (cf.
/// `m2_loader::prechauffer_m2`, `wmo_loader::prechauffer_wmo`). C'etait la premiere cause de
/// stutter : un modele jamais vu coutait 20 a 70 ms dans la trame, et le budget par trame ne se
/// verifie qu'entre deux placements.
#[derive(Resource, Default)]
pub struct PrechauffeModeles {
    en_vol: HashMap<placements::CleModele, Task<ProduitPrechauffe>>,
}

#[allow(clippy::large_enum_variant)] // TSK-1417 : produits de prechauffe transitoires : pas de Box pour ne rien changer
enum ProduitPrechauffe {
    M2(Option<crate::m2_loader::M2Prechauffe>),
    Wmo(Option<crate::wmo_loader::WmoPrechauffe>),
    /// TSK-916 : atlas composite et textures annexes decodees.
    Images(Vec<(String, Image)>),
}

impl PrechauffeModeles {
    pub(crate) fn en_vol(&self, cle: &placements::CleModele) -> bool {
        self.en_vol.contains_key(cle)
    }

    /// TSK-1200 : nombre de preparations en vol et les `n` premieres (journal de l'ecran de chargement).
    pub fn apercu(&self, n: usize) -> (usize, Vec<String>) {
        let mut noms: Vec<String> = self.en_vol.keys().map(nom_de_cle).collect();
        noms.sort();
        noms.truncate(n);
        (self.en_vol.len(), noms)
    }

    /// Lance la preparation des modeles ni prets ni deja en vol. Sans cache M2 (resp. WMO), les
    /// cles M2 (resp. WMO) sont tenues pour pretes : leur instanciation n'aurait rien a charger.
    pub(crate) fn lancer<'a>(
        &mut self,
        mpq: &Arc<MpqSet>,
        cles: impl Iterator<Item = &'a placements::CleModele>,
        m2: Option<&crate::m2_loader::M2ModelCache>,
        wmo: Option<&crate::wmo_loader::WmoModelCache>,
    ) {
        let mut vus: HashSet<&placements::CleModele> = HashSet::new();
        for cle in cles {
            if !vus.insert(cle) || self.en_vol(cle) {
                continue;
            }
            let pret = match cle {
                placements::CleModele::M2(p, t) => m2.is_none_or(|c| c.est_pret(p, t.as_deref())),
                placements::CleModele::Wmo(p) => wmo.is_none_or(|c| c.est_pret(p)),
                placements::CleModele::Atlas(p) => m2.is_none_or(|c| c.atlas_pret(&p.cle())),
            };
            if pret {
                continue;
            }
            // Les index DBC de composition sont partages (`Arc`) avec la tache.
            let index = m2.and_then(|c| Some((c.char_sections_index.as_ref()?.0.clone(), c.item_display_index.as_ref()?.0.clone())));
            if matches!(cle, placements::CleModele::Atlas(_)) && index.is_none() {
                continue;
            }
            let (mpq, cle_tache) = (mpq.clone(), cle.clone());
            let tache = AsyncComputeTaskPool::get().spawn(async move {
                match &cle_tache {
                    placements::CleModele::M2(p, t) => ProduitPrechauffe::M2(crate::m2_loader::prechauffer_m2(&mpq, p, t.as_deref())),
                    placements::CleModele::Wmo(p) => {
                        ProduitPrechauffe::Wmo(crate::wmo_loader::prechauffer_wmo(&mpq, &crate::wmo_loader::clean_wmo_path(p)))
                    }
                    placements::CleModele::Atlas(p) => {
                        let (cs, id) = index.expect("verifie avant le lancement");
                        ProduitPrechauffe::Images(crate::m2_loader::prechauffer_atlas(&mpq, &cs, &id, p))
                    }
                }
            });
            self.en_vol.insert(cle.clone(), tache);
        }
    }

    /// Depose les preparations terminees dans les caches modeles.
    pub(crate) fn recolter(
        &mut self,
        mut m2: Option<&mut crate::m2_loader::M2ModelCache>,
        mut wmo: Option<&mut crate::wmo_loader::WmoModelCache>,
    ) {
        self.en_vol.retain(|cle, tache| {
            let Some(produit) = check_ready(tache) else {
                return true;
            };
            match (cle, produit) {
                (placements::CleModele::M2(p, _), ProduitPrechauffe::M2(x)) => {
                    if let Some(cache) = m2.as_deref_mut() {
                        cache.deposer_prechauffe(p, x);
                    }
                }
                (placements::CleModele::Wmo(p), ProduitPrechauffe::Wmo(x)) => {
                    if let Some(cache) = wmo.as_deref_mut() {
                        cache.deposer_prechauffe(p, x);
                    }
                }
                (placements::CleModele::Atlas(_), ProduitPrechauffe::Images(x)) => {
                    if let Some(cache) = m2.as_deref_mut() {
                        cache.deposer_images(x);
                    }
                }
                _ => {}
            }
            false
        });
    }
}

/// Nombre de tuiles de la couronne (rayon de vue + 1) a precharger, les plus proches de la
/// camera d'abord : le sol est pret avant d'y entrer. `QUEST3D_PRECHARGE_TUILES` (0 = aucune).
fn nombre_de_tuiles_a_precharger() -> usize {
    quest3d_plateforme::env::var("QUEST3D_PRECHARGE_TUILES")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .map(|n| n.min(64))
        // TSK-1107 : sous Android, une seule tuile d'avance (chaque tuile prechargee garde en memoire
        // son terrain, son eau et ses modeles en preparation) ; le bureau garde 4.
        .unwrap_or(if cfg!(target_os = "android") { 1 } else { 4 })
}

/// Tuiles de la couronne a precharger, de la plus proche de la position monde `(wx, wy)` a la plus
/// lointaine, limitees a `nombre_de_tuiles_a_precharger`.
fn couronne_a_precharger(centre: (i32, i32), radius: i32, wx: f32, wy: f32) -> Vec<(i32, i32)> {
    let n = nombre_de_tuiles_a_precharger();
    if n == 0 {
        return Vec::new();
    }
    let r = radius + 1;
    let mut couronne: Vec<(i32, i32)> = (-r..=r)
        .flat_map(|dx| (-r..=r).map(move |dy| (dx, dy)))
        .filter(|(dx, dy)| dx.abs().max(dy.abs()) == r)
        .map(|(dx, dy)| (centre.0 + dx, centre.1 + dy))
        .collect();
    couronne.sort_by_key(|&(tx, ty)| {
        let (cx, cy) = crate::coords::tile_center_world(tx, ty);
        ((cx - wx) * (cx - wx) + (cy - wy) * (cy - wy)) as i64
    });
    couronne.truncate(n);
    couronne
}

/// Chargement d'une tuile lance sur `AsyncComputeTaskPool` ; `tuile` sert a verifier a l'arrivee
/// qu'elle est toujours a portee de la camera.
struct ChargementEnCours {
    tuile: (i32, i32),
    tache: Task<TuileChargee>,
}

/// La tuile est-elle dans le carre de rayon `radius` autour de `centre` ? (Meme forme que la liste
/// `wanted` de `stream_tiles_system`.)
fn tuile_a_portee(centre: (i32, i32), radius: i32, tuile: (i32, i32)) -> bool {
    (tuile.0 - centre.0).abs().max((tuile.1 - centre.1).abs()) <= radius
}

// TSK-991 etape 4 (2026-12-02) : centre du joueur 2, union des tuiles et rayon par joueur deplaces
// dans `quest3d-multi` ; `stream_tiles_system` les appelle avec la liste des centres (un seul a un joueur).
pub use quest3d_multi::monde::CentreDuJoueur2;
use quest3d_multi::cartes::DeLaCarte2;
pub(crate) use quest3d_multi::monde::{a_portee_d_un, centre_le_plus_proche, distance2_au_plus_proche, rayon_par_joueur, tuiles_voulues};

/// TSK-991 : niveau voulu d'une tuile d'apres le centre le plus proche.
fn niveau_voulu_de(centres: &[(i32, i32)], tuile: (i32, i32)) -> NiveauDeTerrain {
    niveau_voulu(centre_le_plus_proche(centres, tuile), tuile)
}

/// Partie lourde du chargement d'une tuile, sans acces au `World` : s'execute sur le pool de calcul.
///
/// TSK-313 (DEC-012) : la source de données monde est choisie au lancement
/// (`--data-source bake|mpq|auto` / `QUEST3D_DATA_SOURCE`) via le trait
/// commun `WorldDataSource` -- point de bascule unique, plus de logique
/// dispersée. En mode forcé (`bake`/`mpq`), le choix est GLOBAL à la
/// session : plus de mix tuile par tuile.
///
/// `auto` reproduit le comportement TSK-295 historique : les fichiers bake
/// (issus du pipeline d'export MPQ->JSON/GLB) sont la source de vérité
/// prioritaire ; la lecture native .adt en direct depuis les MPQ montés
/// (TSK-249) ne sert qu'en fallback pour les tuiles sans données bake.
///
/// TSK-320 (DEC-015) : en mode `Dual`, les DEUX pipelines sont chargés ET
/// spawnés pour CETTE tuile (au lieu d'un choix exclusif) -- terrain et
/// placements de chaque côté tagués avec leur `RenderLayers` exclusif,
/// enfants du MÊME `parent`. Seul le côté bake reçoit un collider
/// physique (DEC-013 : pas de double collision).
#[allow(clippy::too_many_arguments)] // TSK-1417 : signature conservee, la regrouper serait un refactor hors perimetre
fn charger_la_tuile(
    mpq: Option<Arc<MpqSet>>,
    bake: BakeDataSource,
    mode: DataSource,
    continent: &'static str,
    tx: i32,
    ty: i32,
    origin_x: f32,
    origin_y: f32,
    sources: SourcesDuFouillis,
    niveau: NiveauDeTerrain,
) -> TuileChargee {
    let _chrono = crate::profil_systemes::Chrono::demarrer("charger_la_tuile");
    // L'eau MH2O sort du meme parse que le terrain (une seule lecture de l'ADT).
    let mut eau_native: Option<(Vec<water::WaterSurface>, Vec<water::WaterBox>)> = None;
    let mut natif = || {
        let (tuile, eau) = mpq
            .as_ref()
            .and_then(|m| {
                crate::world_source::MpqDataSource::new(m.clone()).load_tile_et_eau(
                    continent,
                    tx,
                    ty,
                    origin_x,
                    origin_y,
                    niveau == NiveauDeTerrain::Grossier,
                )
            })?;
        eau_native = eau;
        Some(tuile)
    };
    let mut cotes: Vec<CoteCharge> = Vec::new();

    if mode == DataSource::Dual {
        match bake.load_tile(continent, tx, ty, origin_x, origin_y) {
            Some(t) => cotes.push(CoteCharge::new(DataSource::Bake, crate::split_screen::bake_only_layer(), true, t, mpq.as_ref(), &sources)),
            None => warn!("tile ({tx}, {ty}): mode `dual` -- côté bake introuvable, moitié gauche vide pour cette tuile"),
        }
        match natif() {
            Some(t) => cotes.push(CoteCharge::new(DataSource::Mpq, crate::split_screen::mpq_only_layer(), false, t, mpq.as_ref(), &sources)),
            None => warn!("tile ({tx}, {ty}): mode `dual` -- côté mpq introuvable, moitié droite vide pour cette tuile"),
        }
    } else {
        let world_tile = match mode {
            DataSource::Bake => bake.load_tile(continent, tx, ty, origin_x, origin_y),
            DataSource::Mpq => match natif() {
                Some(t) => Some(t),
                None => {
                    warn!("tile ({tx}, {ty}): mode `mpq` forcé -- tuile introuvable ou illisible dans les MPQ montés, AUCUN fallback bake (choix global de session)");
                    None
                }
            },
            DataSource::Auto => {
                if bake.has_tile(continent, tx, ty) {
                    bake.load_tile(continent, tx, ty, origin_x, origin_y)
                } else {
                    // Fallback historique sur les fichiers JSON précalculés si
                    // les MPQs sont indisponibles (la branche bake loggue elle-
                    // même l'absence du heightfield, cf. TSK-293).
                    natif().or_else(|| bake.load_tile(continent, tx, ty, origin_x, origin_y))
                }
            }
            DataSource::Cdn => natif().or_else(|| bake.load_tile(continent, tx, ty, origin_x, origin_y)),
            DataSource::Dual => unreachable!("branche Dual traitée séparément ci-dessus"),
        };
        if let Some(t) = world_tile {
            cotes.push(CoteCharge::new(mode, RenderLayers::default(), true, t, mpq.as_ref(), &sources));
        }
    }

    // TSK-422: Chargement des surfaces et volumes de collision d'eau (MCNK terrain + WMO liquide)
    // TSK-756 C01 : hors mode `bake`, l'eau du terrain est decodee depuis l'ADT du MPQ (chunk
    // MH2O) ; le `water_*.json` du bake ne sert que de repli quand l'ADT n'a pas de MH2O.
    // Mode `bake` sans cote natif (`Bake`, ou `Auto`/`Cdn` retombes sur le bake) : l'ADT n'a pas
    // ete lu par `natif` ; on le lit ici une fois pour son MH2O, comme avant.
    let mpq_eau = if mode != DataSource::Bake { mpq.as_ref() } else { None };
    if eau_native.is_none() && mode != DataSource::Bake && !cotes.iter().any(|c| c.tuile.source == SourceKind::Native) {
        eau_native = mpq_eau
            .and_then(|m| crate::adt_loader::read_adt_bytes(m, continent, ty as u32, tx as u32))
            .and_then(|adt| water::load_water_surfaces_from_adt(&adt, tx, ty, origin_x, origin_y));
    }
    let water_dir = PathBuf::from(objects_dir()).join("water").join(continent);
    let water_path = water_dir.join(format!("water_{tx}_{ty}.json"));
    let wmoliquid_path = water_dir.join(format!("wmoliquid_{tx}_{ty}.json"));
    let (mut surfaces_d_eau, mut volumes_d_eau) = match eau_native {
        Some(eau) => eau,
        None => {
            crate::sonde_bake::lecture("eau", &water_path);
            water::load_water_surfaces(&water_path, tx, ty, origin_x, origin_y)
        }
    };
    // Liquide interne des WMO (canaux, douves) : MLIQ lu dans les MPQ pour les batiments de la
    // tuile ; le `wmoliquid_*.json` ne sert qu'en mode `bake` ou sans MPQ monte.
    let (wmo_surfaces, wmo_boxes) = match mpq_eau {
        Some(m) => water::load_wmo_liquid_surfaces_from_mpq(
            m,
            cotes.iter().flat_map(|c| c.tuile.placements.iter()),
            tx,
            ty,
            origin_x,
            origin_y,
        ),
        None => {
            crate::sonde_bake::lecture("wmoliquid", &wmoliquid_path);
            water::load_wmo_liquid_surfaces(&wmoliquid_path, origin_x, origin_y)
        }
    };
    surfaces_d_eau.extend(wmo_surfaces);
    volumes_d_eau.extend(wmo_boxes);

    TuileChargee { niveau, cotes, surfaces_d_eau, volumes_d_eau }
}

/// TSK-320 (DEC-015) : spawn le terrain (+ retourne les placements) d'un
/// `WorldTile` déjà résolu, tagué avec le `RenderLayers` fourni -- extrait
/// de l'ancien corps de `stream_tiles_system` (identique bit-à-bit pour les
/// modes Bake/Mpq/Auto existants, où `render_layers = RenderLayers::default()`
/// et `with_collider = true`, comme avant TSK-320) pour permettre l'appeler
/// DEUX fois par tuile en mode `Dual` (une fois par côté). `with_collider`
/// contrôle l'ajout du collider physique -- en mode `Dual`, seul le côté
/// bake en reçoit un (DEC-013 : pas de double collision).
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub(crate) fn spawn_tile_terrain(
    commands: &mut Commands,
    assets: &mut TileAssets,
    asset_server: &AssetServer,
    sun: Dir3,
    parent: Entity,
    world_tile: WorldTile,
    render_layers: RenderLayers,
    with_collider: bool,
    tuile: Option<(i32, i32)>,
) -> Vec<placements::Placement> {
    match world_tile.source {
        SourceKind::Native => {
            if let Some(mesh) = world_tile.terrain_mesh {
                let mesh_handle = assets.meshes.add(mesh);
                let mut terrain_cmd = if let Some(layers) = world_tile.native_ground_layers {
                    // TSK-316 : mêmes textures/manifest que le backend bake,
                    // mais assemblés en mémoire depuis MTEX/MCLY/MCAL
                    // (adt_loader) au lieu d'être lus depuis des fichiers
                    // `atlas_`/`alpha_*.png`.
                    let manifest = layers.to_layer_manifest(repetition_du_sol());
                    let atlas_count = layers.atlas_count;
                    let alpha_size = layers.alpha_canvas_size;
                    let layer_index_texture = assets.images.add(quest3d_monde::layer_manifest_to_index_image(&manifest));
                    let atlas_texture = assets.images.add(image_de_l_atlas(layers.atlas_rgba, quest3d_monde::ATLAS_TILE_SIZE, atlas_count));
                    let mut alpha_image = Image::new(
                        Extent3d {
                            width: alpha_size,
                            height: alpha_size,
                            depth_or_array_layers: 1,
                        },
                        TextureDimension::D2,
                        rgb_to_rgba(&layers.alpha_rgb),
                        TextureFormat::Rgba8Unorm,
                        RenderAssetUsages::default(),
                    );
                    alpha_image.sampler = bevy::image::ImageSampler::linear();
                    let alpha_texture = assets.images.add(alpha_image);
                    let material = assets.terrain_materials.add(quest3d_monde::TerrainMaterial {
                        light_dir: Vec4::new(sun.x, sun.y, sun.z, 0.0),
                        // TSK-923 : valeurs de jour ; `appliquer_la_lumiere_du_monde_system` les remplace a l'ajout.
                        light_color: Vec4::new(1.0, 1.0, 1.0, 1.0),
                        ambiance: Vec4::new(crate::sky::AMBIANCE_DU_TERRAIN_DE_JOUR, 0.0, 0.0, 0.0),
                        params: Vec4::new(atlas_count as f32, repetition_du_sol(), brillance_du_sol(), melange_retail()),
                        rive: rive_du_sable_mouille(),
                        eau: quest3d_monde::eau_en_uniforme(&layers.niveaux_d_eau),
                        atlas_texture,
                        alpha_texture,
                        layer_index_texture,
                    });
                    commands.spawn((
                        Mesh3d(mesh_handle),
                        MeshMaterial3d(material),
                        Transform::IDENTITY,
                        render_layers.clone(),
                    ))
                } else {
                    // Aucune texture de sol résolue (MTEX vide ou toutes les
                    // textures illisibles) -- déjà loggué par
                    // `adt_loader::build_native_ground_layers`.
                    let material = assets.materials.add(StandardMaterial {
                        base_color: Color::srgb(0.35, 0.45, 0.3),
                        perceptual_roughness: 0.9,
                        ..default()
                    });
                    commands.spawn((
                        Mesh3d(mesh_handle),
                        MeshMaterial3d(material),
                        Transform::IDENTITY,
                        render_layers.clone(),
                    ))
                };
                if with_collider {
                    terrain_cmd.insert(RigidBody::Static);
                    // Le backend natif fournit son collider au niveau fin (extrait de l'ADT) ; au
                    // niveau grossier (TSK-913) il n'y en a pas.
                    if let Some(collider) = world_tile.terrain_collider {
                        terrain_cmd.insert(collider);
                    }
                }
                if let Some(tuile) = tuile {
                    terrain_cmd.insert(TerrainDeTuile { tuile, with_collider });
                }
                let terrain_entity = terrain_cmd.id();
                rattacher_si_parent_vivant(commands, parent, terrain_entity);
                // TSK-731 : herbe et vegetation basse semees sur les couches de terrain.
                if !world_tile.ground_clutter.is_empty() {
                    if let Some(cache) = assets.m2_cache.as_deref_mut() {
                        let n = crate::ground_clutter::poser_le_fouillis(
                            commands,
                            parent,
                            &world_tile.ground_clutter,
                            cache,
                            &mut assets.meshes,
                            &mut assets.materials,
                            &mut assets.images,
                            render_layers.clone(),
                        );
                        info!("[fouillis] {} touffes -> {n} maillages fusionnes", world_tile.ground_clutter.len());
                    }
                }
            }
        }
        SourceKind::Bake => {
            if let Some(mesh) = world_tile.terrain_mesh {
                let mesh_handle = assets.meshes.add(mesh);
                let mut terrain_cmd = if let Some(layers) = world_tile.ground_layers {
                    let repeat = layers.manifest.repeat;
                    let atlas_count = layers.manifest.atlas_count;
                    let layer_index_texture = assets.images.add(quest3d_monde::layer_manifest_to_index_image(&layers.manifest));
                    let atlas_texture = asset_server.load(layers.atlas_path);
                    let alpha_texture = asset_server
                        .load_builder()
                        .with_settings(|s: &mut bevy::image::ImageLoaderSettings| s.is_srgb = false)
                        .load(layers.alpha_path);
                    let material = assets.terrain_materials.add(quest3d_monde::TerrainMaterial {
                        light_dir: Vec4::new(sun.x, sun.y, sun.z, 0.0),
                        light_color: Vec4::new(1.0, 1.0, 1.0, 1.0),
                        ambiance: Vec4::new(crate::sky::AMBIANCE_DU_TERRAIN_DE_JOUR, 0.0, 0.0, 0.0),
                        params: Vec4::new(atlas_count as f32, repeat, brillance_du_sol(), melange_retail()),
                        // TSK-1415 : le bake ne porte pas les niveaux d'eau : pas de sable mouille.
                        rive: Vec4::ZERO,
                        eau: [Vec4::splat(quest3d_monde::SANS_EAU); 64],
                        atlas_texture,
                        alpha_texture,
                        layer_index_texture,
                    });
                    commands.spawn((
                        Mesh3d(mesh_handle),
                        MeshMaterial3d(material),
                        Transform::IDENTITY,
                        render_layers.clone(),
                    ))
                } else {
                    // L'absence de manifest de layers a déjà été logguée par
                    // le backend bake.
                    let material = assets.materials.add(StandardMaterial {
                        base_color: Color::srgb(0.35, 0.45, 0.3),
                        ..default()
                    });
                    commands.spawn((
                        Mesh3d(mesh_handle),
                        MeshMaterial3d(material),
                        Transform::IDENTITY,
                        render_layers.clone(),
                    ))
                };
                if with_collider {
                    terrain_cmd.insert(RigidBody::Static);
                    // TSK-296 : collider dérivé du mesh réellement affiché
                    // (calculé par le backend bake via `trimesh_from_mesh`).
                    if let Some(collider) = world_tile.terrain_collider {
                        terrain_cmd.insert(collider);
                    }
                }
                let terrain_entity = terrain_cmd.id();
                rattacher_si_parent_vivant(commands, parent, terrain_entity);
            }
        }
    }
    world_tile.placements
}

#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn stream_tiles_system(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    mut assets: TileAssets,
    sun_direction: Option<Res<SunDirection>>,
    origin: Res<WorldOrigin>,
    spawn_config: Res<SpawnConfig>,
    view_distance: Res<ViewDistance>,
    data_sources: Res<crate::world_source::WorldDataSources>,
    mut streamed: ResMut<StreamedTiles>,
    mut spawn_queue: ResMut<PlacementSpawnQueue>,
    mut prechauffe: ResMut<PrechauffeModeles>,
    mut water_volumes: ResMut<water::WaterVolumes>,
    time: Res<Time>,
    camera_q: Query<&Transform, (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    terrains_q: Query<(Entity, &TerrainDeTuile)>,
    (joueur_2, passe): (Option<Res<CentreDuJoueur2>>, Option<Res<PasseDeCarte>>),
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("stream_tiles_system");
    // TSK-991 etape 4 ter : la passe de la carte du joueur 2 (`carte_2.rs`) centre le streaming sur
    // son avatar et reduit les rayons ; sans `PasseDeCarte` (un joueur), la camera et le rayon de
    // vue, comme avant.
    let centre_impose = passe.as_deref().and_then(|p| p.centre);
    let rayon_de_vue = passe.as_deref().and_then(|p| p.rayon).unwrap_or(view_distance.radius);
    let position_du_centre = || -> Option<Vec3> {
        match centre_impose {
            Some(c) => Some(c),
            None => camera_q.single().ok().map(|t| t.translation),
        }
    };
    // TSK-991 etape 4 : en ecran partage, le monde se charge aussi autour du joueur 2 (meme carte).
    let position_2 = joueur_2.and_then(|j| j.0).map(|p| to_world(p.x, p.z, origin.x, origin.y));
    let centres_de = |wx: f32, wy: f32| -> Vec<(i32, i32)> {
        let mut c = vec![world_to_tile(wx, wy)];
        if let Some((x2, y2)) = position_2 {
            let t2 = world_to_tile(x2, y2);
            if t2 != c[0] {
                c.push(t2);
            }
        }
        c
    };
    let models_dir = PathBuf::from(objects_dir()).join("models");

    prechauffe.recolter(assets.m2_cache.as_deref_mut(), Some(&mut assets.wmo_cache));

    // TSK-1353 : remplacement de terrain change (phase Cata) : les tuiles chargees dont la source change sont rechargees.
    if let Some((anciens, nouveaux)) = crate::phases_cata::prendre_le_changement() {
        if let Some(mpq) = mpq_monte(&assets) {
            let continent = crate::adt_loader::nom_wdt_mpq(spawn_config.continent).to_string();
            let existe = |c: &str| mpq.has_file(c);
            let touchees: Vec<(i32, i32)> = streamed
                .loaded
                .keys()
                .copied()
                .filter(|&(tx, ty)| {
                    let (x, y) = (ty as u32, tx as u32);
                    crate::phases_cata::choisir(&anciens, &continent, x, y, existe) != crate::phases_cata::choisir(&nouveaux, &continent, x, y, existe)
                })
                .collect();
            info!("[phases] remplacements {anciens:?} -> {nouveaux:?} : {} tuile(s) a recharger {touchees:?}", touchees.len());
            streamed.a_recharger.extend(touchees);
        }
    }

    // La file de placements d'une tuile qui n'est plus a portee (teleportation) ne sert plus a rien : la vider
    // tout de suite libere le chargement des tuiles d'arrivee (TSK-836).
    if let (Some(tuile_file), Some(cam)) = (spawn_queue.tile, position_du_centre()) {
        let (wx, wy) = to_world(cam.x, cam.z, origin.x, origin.y);
        let centres = centres_de(wx, wy);
        let rayon = rayon_par_joueur(rayon_de_vue, &centres);
        if !a_portee_d_un(&centres, rayon + 1, tuile_file) {
            info!("tile ({}, {}): file de placements abandonnee (hors de portee apres un saut)", tuile_file.0, tuile_file.1);
            spawn_queue.tile = None;
            spawn_queue.parent = None;
            spawn_queue.remaining.clear();
        }
    }

    // Drain the current tile's placement queue a bit every frame, regardless
    // of the tile timer below — this is what actually spreads a dense tile's
    // spawn cost out instead of doing it all in the frame the tile is added.
    let file_active = !spawn_queue.remaining.is_empty();
    if file_active {
        let Some(parent) = spawn_queue.parent else {
            spawn_queue.remaining.clear();
            return;
        };
        // TSK-767 : budget de TEMPS par trame au lieu d'un nombre fixe (un lot de 40 coûtait de
        // 20 à 70 ms selon les modèles). Au moins un placement par trame : la file avance toujours.
        // TSK-841 : ordre de l'ADT -> du plus proche au plus lointain (les batiments comptent pour la moitie de leur distance :
        // leurs sols et murs doivent etre la avant les petits objets). Sans cela, le decor lointain passait avant ce qu'on regarde.
        if spawn_queue.a_trier {
            spawn_queue.a_trier = false;
            if let Some(cam) = position_du_centre() {
                let (wx, wy) = to_world(cam.x, cam.z, origin.x, origin.y);
                // TSK-991 : au plus proche des deux joueurs en ecran partage.
                let distance = |p: &placements::Placement| {
                    let (dx, dy) = (p.pos[0] - wx, p.pos[1] - wy);
                    let mut d = (dx * dx + dy * dy).sqrt();
                    if let Some((x2, y2)) = position_2 {
                        d = d.min(((p.pos[0] - x2).powi(2) + (p.pos[1] - y2).powi(2)).sqrt());
                    }
                    if p.est_un_wmo() { d * 0.5 } else { d }
                };
                spawn_queue.remaining.sort_by(|a, b| distance(&a.2).total_cmp(&distance(&b.2)));
            }
        }
        let budget = budget_de_spawn();
        let debut = quest3d_plateforme::time::Instant::now();
        let mut faits: Vec<usize> = Vec::new();
        for (i, (mode, render_layers, p, racine_wmo, cle)) in spawn_queue.remaining.iter().enumerate() {
            if faits.len() >= SPAWN_BATCH_MAX || (!faits.is_empty() && debut.elapsed() >= budget) {
                break;
            }
            // Modele en preparation hors du thread principal : ce placement attend, les suivants passent.
            if cle.as_ref().is_some_and(|c| prechauffe.en_vol(c)) {
                continue;
            }
            faits.push(i);
            let m2_cache_ref = assets.m2_cache.as_deref_mut();
            let resultat = placements::spawn_placement(
                &mut commands,
                &asset_server,
                &models_dir,
                Some(&mut assets.wmo_cache),
                m2_cache_ref,
                &mut assets.meshes,
                &mut assets.materials,
                &mut assets.images,
                p,
                origin.x,
                origin.y,
                *mode,
                render_layers.clone(),
            );
            // Sonde : poteaux de panneau et fontaine manquants a Hurlevent, on trace chaque placement.
            let modele = p.model.to_ascii_uppercase();
            if modele.contains("SIGNPOST") || modele.contains("SIGNPOINTER") || modele.contains("FOUNTAIN") {
                info!(
                    "[panneau] modele={} kind={} pos={:?} rot={:?} echelle={} -> {}",
                    p.model,
                    p.kind,
                    p.pos,
                    p.rot,
                    p.scale,
                    if resultat.is_some() { "spawne" } else { "NON spawne" }
                );
            }
            if let Some(e) = resultat {
                rattacher_si_parent_vivant(&mut commands, racine_wmo.unwrap_or(parent), e);
            }
        }
        let mut index = 0usize;
        spawn_queue.remaining.retain(|_| {
            let garder = !faits.contains(&index);
            index += 1;
            garder
        });
        if spawn_queue.remaining.is_empty() {
            if let Some(tile) = spawn_queue.tile {
                info!("tile ({}, {}): finished spawning placements", tile.0, tile.1);
            }
            spawn_queue.tile = None;
            spawn_queue.parent = None;
        }
    }

    // TSK-913 : reclassement termine -> le maillage du terrain est echange en place (et le collider
    // ajoute ou retire) ; la tuile a pu etre dechargee entre-temps, le resultat est alors ignore.
    if let Some(r) = streamed.reclassement.as_mut() {
        if let Some(resultat) = check_ready(&mut r.tache) {
            let (tuile, niveau) = (r.tuile, r.niveau);
            streamed.reclassement = None;
            if let Some((mesh, collider)) = resultat.filter(|_| streamed.loaded.contains_key(&tuile)) {
                for (entite, terrain) in &terrains_q {
                    if terrain.tuile != tuile {
                        continue;
                    }
                    let mut cmd = commands.entity(entite);
                    cmd.insert(Mesh3d(assets.meshes.add(mesh.clone())));
                    match collider.clone().filter(|_| terrain.with_collider) {
                        Some(c) => {
                            cmd.insert((RigidBody::Static, c));
                        }
                        None => {
                            cmd.remove::<Collider>();
                        }
                    }
                }
                streamed.niveaux.insert(tuile, niveau);
                info!("tile ({}, {}): terrain reclasse en {niveau:?}", tuile.0, tuile.1);
            }
        }
    }

    // Chargement en vol termine : la tuile rejoint les prechargees et ses modeles partent en
    // preparation tout de suite, meme si elle ne peut pas encore etre posee.
    if let Some(en_cours) = streamed.en_cours.as_mut() {
        if let Some(chargee) = check_ready(&mut en_cours.tache) {
            let tile = en_cours.tuile;
            streamed.en_cours = None;
            if let Some(mpq) = mpq_monte(&assets) {
                prechauffe.lancer(
                    &mpq,
                    chargee.cotes.iter().flat_map(|c| c.cles.iter().flatten()),
                    assets.m2_cache.as_deref(),
                    Some(&assets.wmo_cache),
                );
            }
            streamed.prechargees.insert(tile, chargee);
        }
    }

    // Pose de la tuile prechargée la plus proche qui est dans le rayon de vue, des que la file de
    // placements de la precedente est vide (la file ne porte qu'une tuile a la fois).
    if !file_active {
        if let Some(cam) = position_du_centre() {
            let (wx, wy) = to_world(cam.x, cam.z, origin.x, origin.y);
            let centres = centres_de(wx, wy);
            let rayon = rayon_par_joueur(rayon_de_vue, &centres);
            let a_poser = streamed
                .prechargees
                .keys()
                .filter(|t| a_portee_d_un(&centres, rayon, **t) && !streamed.loaded.contains_key(t))
                .min_by_key(|t| distance2_au_plus_proche(&centres, **t))
                .copied();
            if let Some(tile) = a_poser {
                let chargee = streamed.prechargees.remove(&tile).expect("cle prise dans la map");
                let sun = sun_direction.as_deref().map(|s| s.0).unwrap_or(Dir3::Y);
                let sans_placements = !a_portee_d_un(&centres, rayon_des_placements(), tile);
                poser_la_tuile(
                    &mut commands,
                    &asset_server,
                    &mut assets,
                    sun,
                    tile,
                    chargee,
                    &mut streamed,
                    &mut spawn_queue,
                    &mut water_volumes,
                    sans_placements,
                );
                return;
            }
        }
    }

    let timer = streamed
        .timer
        .get_or_insert_with(|| Timer::from_seconds(0.3, TimerMode::Repeating));
    if !timer.tick(time.delta()).just_finished() {
        return;
    }

    let Some(cam_translation) = position_du_centre() else {
        return;
    };
    let (wx, wy) = to_world(
        cam_translation.x,
        cam_translation.z,
        origin.x,
        origin.y,
    );
    // TSK-991 etape 4 : un centre a un joueur ; deux en ecran partage (union, rayon par joueur).
    let centres = centres_de(wx, wy);
    let radius = rayon_par_joueur(rayon_de_vue, &centres);
    // Charger la tuile la plus proche du centre (typiquement celle sous le
    // joueur) en priorité : avec une seule tuile chargée par tick, l'ordre
    // d'origine (boucle imbriquée dx/dy) pouvait laisser la tuile courante
    // sans sol/collider pendant plusieurs ticks après un déplacement rapide
    // ou un changement de caméra -- le joueur tombait alors à travers le
    // sol en attendant son tour.
    let wanted = tuiles_voulues(&centres, radius);

    // Load/unload at most one tile per tick. Doing the whole 3x3 area (or a
    // fast multi-tile camera jump) in a single frame fires off dozens of
    // concurrent async glTF scene loads (one per placement, across every
    // tile at once) which was observed to crash Bevy's IO task pool on
    // macOS ("Could not determine thread index for stack guard region").
    // Spreading loads over multiple ticks keeps concurrent load pressure at
    // roughly one tile's worth, matching what the single-tile MVP already
    // ran fine with.
    // Teleportation / saut lointain : plus AUCUNE tuile chargee n'est voulue. Les decharger une par tick
    // (0,3 s chacune) retardait de ~6 s le chargement du sol d'arrivee (20 tuiles), pendant que la file
    // de placements de l'ancienne zone continuait de se vider : l'avatar restait dans le vide (TSK-836).
    if !streamed.loaded.is_empty() && streamed.loaded.keys().all(|t| !wanted.contains(t)) {
        info!("tiles: saut lointain, dechargement immediat de {} tuile(s)", streamed.loaded.len());
        spawn_queue.tile = None;
        spawn_queue.parent = None;
        spawn_queue.remaining.clear();
        let toutes: Vec<(i32, i32)> = streamed.modeles_par_tuile.keys().copied().collect();
        streamed.despawn_all(&mut commands, &mut water_volumes);
        liberer_les_modeles(&mut streamed, &mut assets, &toutes);
        return;
    }

    // TSK-959 : une tuile posee sans placements qui rentre dans leur rayon est dechargee (elle
    // revient entiere au prochain tick) ; au meme titre qu'une tuile sortie du rayon de vue.
    let rayon_placements = rayon_des_placements();
    if let Some(tile) = streamed
        .loaded
        .keys()
        .find(|t| !wanted.contains(t) || streamed.a_recharger.contains(*t) || (streamed.sans_placements.contains(*t) && a_portee_d_un(&centres, rayon_placements, **t)))
        .copied()
    {
        streamed.a_recharger.remove(&tile);
        if let Some(entity) = streamed.loaded.remove(&tile) {
            info!(
                "tile ({}, {}): unloading (still loaded: {})",
                tile.0,
                tile.1,
                streamed.loaded.len()
            );
            // Its queued-but-not-yet-spawned placements are about to be
            // parented under an entity that's being despawned — drop them
            // rather than spawning orphaned scenes onto a dead parent.
            if spawn_queue.tile == Some(tile) {
                spawn_queue.tile = None;
                spawn_queue.parent = None;
                spawn_queue.remaining.clear();
            }
            water_volumes.remove_tile(&tile);
            streamed.niveaux.remove(&tile);
            streamed.sans_placements.remove(&tile);
            commands.entity(entity).despawn();
            // Les WMO partagés ne disparaissent qu'avec leur dernière tuile référente.
            for racine in streamed.partages.liberer_tuile(tile) {
                commands.entity(racine).despawn();
            }
            liberer_les_modeles(&mut streamed, &mut assets, &[tile]);
        }
        return;
    }

    // Precharge de la couronne : les tuiles chargees qui ne sont ni dans le rayon ni parmi les
    // cibles courantes de la couronne sont rendues (memoire bornee a `nombre_de_tuiles_a_precharger`).
    let mut couronne = couronne_a_precharger(centres[0], radius, wx, wy);
    // TSK-991 : la couronne du joueur 2 aussi (meme plafond de tuiles par joueur).
    if let (Some(c2), Some((x2, y2))) = (centres.get(1), position_2) {
        for t in couronne_a_precharger(*c2, radius, x2, y2) {
            if !couronne.contains(&t) {
                couronne.push(t);
            }
        }
    }
    streamed
        .prechargees
        .retain(|t, _| a_portee_d_un(&centres, radius, *t) || couronne.contains(t));

    // TSK-913 : une tuile posee dont le niveau ne correspond plus a sa distance est reclassee
    // (la plus proche du centre d'abord : c'est celle qu'on va fouler).
    if streamed.reclassement.is_none() {
        let candidate = streamed
            .niveaux
            .iter()
            .filter(|(t, n)| streamed.loaded.contains_key(*t) && **n != niveau_voulu_de(&centres, **t))
            .min_by_key(|(t, _)| distance2_au_plus_proche(&centres, **t))
            .map(|(t, _)| *t);
        if let (Some(tuile), Some(mpq)) = (candidate, mpq_monte(&assets)) {
            let niveau = niveau_voulu_de(&centres, tuile);
            let (continent, ox, oy) = (spawn_config.continent, origin.x, origin.y);
            let tache = AsyncComputeTaskPool::get().spawn(async move {
                crate::adt_loader::charger_le_terrain_seul(&mpq, continent, tuile.0, tuile.1, ox, oy, niveau == NiveauDeTerrain::Grossier)
            });
            streamed.reclassement = Some(ReclassementEnCours { tuile, niveau, tache });
        }
    }

    // Un seul chargement en vol : le suivant part quand celui-ci a abouti.
    if streamed.en_cours.is_some() {
        return;
    }

    // Le rayon de vue d'abord (la plus proche du centre), puis la couronne (la plus proche de la camera).
    let pas_encore = |t: &(i32, i32)| !streamed.loaded.contains_key(t) && !streamed.prechargees.contains_key(t);
    let Some(tile) = wanted
        .iter()
        .copied()
        .find(pas_encore)
        .or_else(|| couronne.iter().copied().find(pas_encore))
    else {
        return;
    };

    // Lecture MPQ/bake, parse, maillages et colliders partent sur le pool de calcul : la trame
    // courante ne paie plus ce bloc (jusqu'a plusieurs centaines de ms sur une tuile dense).
    let (tx, ty) = tile;
    let mpq = mpq_monte(&assets);
    let bake = BakeDataSource::new(data_sources.bake.objects_dir.clone());
    let mode = data_sources.mode;
    let continent = spawn_config.continent;
    let (origin_x, origin_y) = (origin.x, origin.y);
    let sources = streamed.sources_du_fouillis.clone();
    let niveau = niveau_voulu_de(&centres, tile);
    let tache = AsyncComputeTaskPool::get()
        .spawn(async move { charger_la_tuile(mpq, bake, mode, continent, tx, ty, origin_x, origin_y, sources, niveau) });
    streamed.en_cours = Some(ChargementEnCours { tuile: tile, tache });
}

/// Partie « thread principal » du chargement : upload des assets, spawn du terrain et de l'eau,
/// mise en file des placements. Ne depend plus d'aucune lecture de fichier.
/// `QUEST3D_MODELES_DORMANTS` : nombre de modeles sans tuile referente gardes en cache (48 par
/// defaut) ; `0` evince des le dechargement, une valeur enorme revient a l'ancien cache sans borne.
pub fn nombre_de_modeles_dormants() -> usize {
    static CACHE: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    // TSK-1107 : 16 sous Android (modeles et textures gardes apres le depart de leur tuile), 48 ailleurs.
    let defaut = if cfg!(target_os = "android") { 16 } else { 48 };
    *CACHE.get_or_init(|| quest3d_plateforme::env::var("QUEST3D_MODELES_DORMANTS").ok().and_then(|v| v.parse().ok()).unwrap_or(defaut))
}

/// TSK-907 : les tuiles `tiles` ne referencent plus leurs modeles ; les dormants en trop sont
/// evinces des caches (M2 et WMO).
fn liberer_les_modeles(streamed: &mut StreamedTiles, assets: &mut TileAssets, tiles: &[(i32, i32)]) {
    for tile in tiles {
        let Some((m2, wmo)) = streamed.modeles_par_tuile.remove(tile) else { continue };
        if let Some(cache) = assets.m2_cache.as_deref_mut() {
            cache.liberer(m2.iter().map(String::as_str));
        }
        assets.wmo_cache.liberer(wmo.iter().map(String::as_str));
    }
    let max = nombre_de_modeles_dormants();
    let m2 = assets.m2_cache.as_deref_mut().map(|c| c.evincer_les_dormants(max)).unwrap_or(0);
    let wmo = assets.wmo_cache.evincer_les_dormants(max);
    if m2 + wmo > 0 {
        info!(
            "TSK-907: {m2} modele(s) M2 et {wmo} WMO evinces du cache ({} M2 et {} WMO encore charges)",
            assets.m2_cache.as_deref().map(|c| c.models.len()).unwrap_or(0),
            assets.wmo_cache.nombre_de_modeles()
        );
    }
}

/// TSK-903 : une etape de pose remise a une trame ulterieure (eau, fouillis), pour que la trame
/// qui pose le sol et son collider ne porte pas aussi les uploads qui peuvent attendre.
pub(crate) enum EtapeDifferee {
    Eau { parent: Entity, surfaces: Vec<water::WaterSurface> },
    Fouillis { parent: Entity, fouillis: Vec<crate::ground_clutter::FouillisFusionne>, layers: RenderLayers },
}

/// TSK-903 : pose une etape differee par trame, dans l'ordre d'arrivee (terrain de la tuile
/// d'abord, puis son eau, puis son fouillis). Une tuile dechargee entre-temps voit ses etapes
/// abandonnees par `rattacher_si_parent_vivant`.
pub fn poser_les_etapes_differees_system(mut commands: Commands, mut assets: TileAssets, mut streamed: ResMut<StreamedTiles>) {
    let Some((tile, etape)) = streamed.differees.pop_front() else { return };
    let _chrono = crate::profil_systemes::Chrono::demarrer("poser_les_etapes_differees_system");
    match etape {
        EtapeDifferee::Eau { parent, surfaces } => {
            for surface in surfaces {
                let tint = water::water_tint(&surface.kind);
                let (famille, amplitude, vitesse) = water::parametres_de_famille(&surface.kind);
                let water_entity = commands
                    .spawn((
                        Mesh3d(assets.meshes.add(surface.mesh)),
                        MeshMaterial3d(assets.water_materials.add(water::WaterMaterial {
                            base_color: tint,
                            // Fixed "sky" reflect tint (TSK-011), same RGB as sky.rs's SKY_COLOR.
                            reflect_color: Vec4::new(0.55, 0.75, 0.92, 1.0),
                            params: Vec4::new(famille, amplitude, vitesse, 2.0),
                            ..Default::default()
                        })),
                        Transform::IDENTITY,
                        // TSK-966 (fin) : couche de l'eau, exclue de la camera de reflet.
                        crate::split_screen::water_layer(),
                    ))
                    .id();
                rattacher_si_parent_vivant(&mut commands, parent, water_entity);
            }
        }
        EtapeDifferee::Fouillis { parent, fouillis, layers } => {
            if let Some(cache) = assets.m2_cache.as_deref_mut().filter(|_| !contenu_coupe("fouillis")) {
                let n = fouillis.len();
                let crees = crate::ground_clutter::poser_les_fusions(
                    &mut commands,
                    parent,
                    fouillis,
                    cache,
                    &mut assets.meshes,
                    &mut assets.materials,
                    &mut assets.images,
                    layers,
                );
                info!("[fouillis] tuile ({}, {}) : {n} fusion(s) preparees hors trame -> {crees} maillages poses", tile.0, tile.1);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
fn poser_la_tuile(
    commands: &mut Commands,
    asset_server: &AssetServer,
    assets: &mut TileAssets,
    sun: Dir3,
    tile: (i32, i32),
    chargee: TuileChargee,
    streamed: &mut StreamedTiles,
    spawn_queue: &mut PlacementSpawnQueue,
    water_volumes: &mut water::WaterVolumes,
    sans_placements: bool,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("poser_la_tuile");
    let (tx, ty) = tile;
    if sans_placements {
        streamed.sans_placements.insert(tile);
    }
    let parent = commands
        .spawn((Transform::IDENTITY, Visibility::default(), RacineDeTuile))
        .id();

    // TSK-907 : la tuile reference ses modeles tant qu'elle est posee.
    let mut m2_de_la_tuile: Vec<String> = Vec::new();
    let mut wmo_de_la_tuile: Vec<String> = Vec::new();
    for cle in chargee.cotes.iter().flat_map(|c| c.cles.iter().flatten()) {
        match cle {
            placements::CleModele::M2(chemin, None) => m2_de_la_tuile.push(chemin.clone()),
            placements::CleModele::Wmo(chemin) => wmo_de_la_tuile.push(chemin.clone()),
            _ => {}
        }
    }
    m2_de_la_tuile.sort();
    m2_de_la_tuile.dedup();
    wmo_de_la_tuile.sort();
    wmo_de_la_tuile.dedup();
    if let Some(cache) = assets.m2_cache.as_deref_mut() {
        cache.referencer(m2_de_la_tuile.iter().map(String::as_str));
    }
    assets.wmo_cache.referencer(wmo_de_la_tuile.iter().map(String::as_str));
    streamed.modeles_par_tuile.insert(tile, (m2_de_la_tuile, wmo_de_la_tuile));

    let mut tile_placements: Vec<(DataSource, RenderLayers, placements::Placement, Option<placements::CleModele>)> = Vec::new();
    for cote in chargee.cotes {
        let CoteCharge { mode, layers, with_collider, tuile, cles, fouillis, prechauffes_m2 } = cote;
        if let Some(cache) = assets.m2_cache.as_deref_mut() {
            for (modele, p) in prechauffes_m2 {
                if !cache.est_pret(&modele, None) {
                    cache.deposer_prechauffe(&modele, Some(p));
                }
            }
        }
        if tuile.source == SourceKind::Native {
            streamed.niveaux.insert(tile, chargee.niveau);
        }
        let side_placements = spawn_tile_terrain(commands, assets, asset_server, sun, parent, tuile, layers.clone(), with_collider, Some(tile));
        if !fouillis.is_empty() {
            // TSK-903 : le fouillis (fusion de maillages, `Assets::add`) attend la trame suivante.
            streamed.differees.push_back((tile, EtapeDifferee::Fouillis { parent, fouillis, layers: layers.clone() }));
        }
        if !sans_placements {
            tile_placements.extend(side_placements.into_iter().zip(cles).map(|(p, cle)| (mode, layers.clone(), p, cle)));
        }
    }

    // TSK-903 : les maillages d'eau attendent la trame suivante ; les volumes (hauteur d'eau,
    // nage) sont poses tout de suite avec le sol.
    if !chargee.surfaces_d_eau.is_empty() && !contenu_coupe("eau") {
        streamed.differees.push_back((tile, EtapeDifferee::Eau { parent, surfaces: chargee.surfaces_d_eau }));
    }
    water_volumes.insert_tile(tile, chargee.volumes_d_eau);

    // TSK-767 : un WMO déjà instancié par une tuile voisine n'est pas remis en file.
    let mut racines: HashMap<u32, Option<Entity>> = HashMap::new();
    let mut file = Vec::with_capacity(tile_placements.len());
    let mut deja_possedes = 0usize;
    for (mode, layers, p, cle) in tile_placements {
        let wmo = p.kind.eq_ignore_ascii_case("wmo");
        if (wmo && contenu_coupe("wmo")) || (!wmo && contenu_coupe("decors")) || contenu_coupe_par_modele(&p.model) {
            continue;
        }
        let racine = match p.wmo_unique_id {
            None => None,
            Some(id) => {
                let racine = *racines.entry(id).or_insert_with(|| {
                    streamed
                        .partages
                        .referencer(id, tile, || commands.spawn((Transform::IDENTITY, Visibility::default(), RacineDeTuile)).id())
                });
                match racine {
                    Some(r) => Some(r),
                    None => {
                        deja_possedes += 1;
                        continue;
                    }
                }
            }
        };
        file.push((mode, layers, p, racine, cle));
    }
    info!(
        "tile ({tx}, {ty}): queueing {} placements to spawn (currently loaded tiles: {}, {deja_possedes} placements de WMO deja instancies par une tuile voisine ignores)",
        file.len(),
        streamed.loaded.len() + 1
    );
    spawn_queue.tile = Some(tile);
    spawn_queue.parent = Some(parent);
    spawn_queue.remaining = file;
    spawn_queue.a_trier = true;

    streamed.loaded.insert(tile, parent);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TSK-991 etape 4 ter : chaque carte ne retire que ses racines ; a un joueur (aucune racine de la
    /// carte 2), `despawn_all` retire tout, comme avant.
    #[test]
    fn tsk991_4ter_chaque_carte_ne_retire_que_ses_tuiles() {
        let mut world = World::new();
        let r1 = world.spawn(RacineDeTuile).id();
        let enfant = world.spawn(ChildOf(r1)).id();
        let r2 = world.spawn((RacineDeTuile, DeLaCarte2)).id();
        let autre = world.spawn(Transform::default()).id();
        let mut eau = water::WaterVolumes::default();
        let vider = |world: &mut World, tuiles: &mut StreamedTiles, eau: &mut water::WaterVolumes| {
            let mut file = bevy::ecs::world::CommandQueue::default();
            let mut commands = Commands::new(&mut file, world);
            tuiles.despawn_all(&mut commands, eau);
            file.apply(world);
        };
        let mut carte_1 = StreamedTiles::default();
        carte_1.marquer_posee((32, 48), r1);
        vider(&mut world, &mut carte_1, &mut eau);
        assert!(world.get_entity(r1).is_err() && world.get_entity(enfant).is_err(), "tuile de la carte 1 retiree avec ses enfants");
        assert!(world.get_entity(r2).is_ok(), "la carte 2 n'est pas touchee");
        assert!(carte_1.tuiles_posees().is_empty());
        let r1b = world.spawn(RacineDeTuile).id();
        let mut carte_2 = StreamedTiles::de_la_carte_2();
        carte_2.marquer_posee((32, 48), r2);
        vider(&mut world, &mut carte_2, &mut eau);
        assert!(world.get_entity(r2).is_err());
        assert!(world.get_entity(r1b).is_ok(), "la carte 1 n'est pas touchee");
        assert!(world.get_entity(autre).is_ok());
    }

    /// TSK-991 etape 4 : a un centre, la liste voulue est celle d'avant, dans le meme ordre (aucune
    /// regression a un joueur).
    #[test]
    fn tsk991_un_seul_centre_donne_la_liste_d_avant() {
        for (centre, radius) in [((32, 48), 2), ((10, 10), 3), ((0, 0), 1), ((5, 7), 4)] {
            let mut avant = Vec::new();
            for dx in -radius..=radius {
                for dy in -radius..=radius {
                    avant.push((centre.0 + dx, centre.1 + dy));
                }
            }
            avant.sort_by_key(|&(tx, ty): &(i32, i32)| (tx - centre.0).pow(2) + (ty - centre.1).pow(2));
            assert_eq!(tuiles_voulues(&[centre], radius), avant);
            assert_eq!(rayon_par_joueur(radius, &[centre]), radius);
            for t in &avant {
                assert_eq!(niveau_voulu_de(&[centre], *t), niveau_voulu(centre, *t));
            }
        }
    }

    /// TSK-991 etape 4 : deux joueurs, le monde se charge autour des deux (union sans doublon),
    /// au plus proche d'abord ; le rayon par joueur tient le budget d'un joueur seul.
    #[test]
    fn tsk991_l_union_des_tuiles_des_deux_joueurs() {
        let j1 = (32, 48);
        let j2 = (40, 48);
        // Ensemble (meme tuile ou voisines) : rayon entier.
        assert_eq!(rayon_par_joueur(3, &[j1, (33, 48)]), 3, "tuiles voisines : 7x8 = 56, rayon entier");
        assert_eq!(rayon_par_joueur(3, &[j1, (33, 49)]), 2, "voisines en diagonale : 64 > 56");
        // Separes : rayon reduit, union dans le budget.
        let r = rayon_par_joueur(3, &[j1, j2]);
        assert_eq!(r, 2);
        let union = tuiles_voulues(&[j1, j2], r);
        assert_eq!(union.len(), 50, "deux carres 5x5 disjoints");
        assert!(union.len() <= 56);
        assert_eq!(rayon_par_joueur(1, &[j1, j2]), 1, "jamais sous 1");
        assert!(union.contains(&j1) && union.contains(&j2) && union.contains(&(41, 49)) && union.contains(&(31, 47)));
        assert!(!union.contains(&(36, 48)), "rien entre les deux");
        // Les deux tuiles sous les joueurs d'abord.
        assert_eq!(union[..2].iter().copied().collect::<std::collections::HashSet<_>>(), [j1, j2].into_iter().collect());
        // Chevauchement : pas de doublon.
        let proches = tuiles_voulues(&[j1, (34, 48)], 2);
        let uniques: std::collections::HashSet<_> = proches.iter().collect();
        assert_eq!(uniques.len(), proches.len());
        assert_eq!(proches.len(), 5 * 7);
        // Portee et niveau au plus proche.
        assert!(a_portee_d_un(&[j1, j2], 1, (41, 47)) && !a_portee_d_un(&[j1, j2], 1, (36, 48)));
        assert_eq!(centre_le_plus_proche(&[j1, j2], (39, 50)), j2);
        assert_eq!(distance2_au_plus_proche(&[j1, j2], (39, 48)), 1);
        assert_eq!(niveau_voulu_de(&[j1, j2], j2), NiveauDeTerrain::Fin, "sous le joueur 2 : terrain fin et collider");
    }
    use bevy::ecs::world::CommandQueue;

    /// TSK-767 -- un WMO recouvrant plusieurs tuiles n'est instancie que par la premiere ; sa
    /// racine survit tant qu'une tuile le reference, et disparait avec la derniere.
    #[test]
    fn un_wmo_partage_n_est_instancie_qu_une_fois_et_vit_autant_que_ses_tuiles() {
        let mut world = World::new();
        let mut partages = WmoPartages::default();
        let (a, b) = ((29, 48), (30, 48));

        let racine = partages.referencer(7, a, || world.spawn_empty().id());
        assert!(racine.is_some(), "le premier referent instancie le WMO");
        assert!(
            partages.referencer(7, b, || panic!("la racine existe deja")).is_none(),
            "un voisin ne le re-instancie pas"
        );
        // Un autre WMO est independant.
        assert!(partages.referencer(8, b, || world.spawn_empty().id()).is_some());

        // La tuile qui l'a cree part : la racine du WMO 7 reste (b le reference encore).
        assert!(partages.liberer_tuile(a).is_empty());
        // La derniere tuile part : les deux racines sont a supprimer.
        let mut orphelines = partages.liberer_tuile(b);
        orphelines.sort();
        assert_eq!(orphelines.len(), 2);
        assert!(orphelines.contains(&racine.unwrap()));
        // Une fois libere, un rechargement le re-instancie (la racine a ete supprimee).
        assert!(partages.referencer(7, a, || world.spawn_empty().id()).is_some());
    }

    /// TSK-695 -- apres une teleportation, l'eau de l'ancienne origine ne
    /// doit plus couvrir la scene (nage et « Souffle » a pied sec).
    #[test]
    fn despawn_all_oublie_l_eau_de_l_ancienne_origine() {
        let mut world = World::new();
        let tuile = world.spawn(RacineDeTuile).id();
        let enfant = world.spawn(ChildOf(tuile)).id();
        let autre = world.spawn_empty().id();
        let mut streamed = StreamedTiles::default();
        streamed.loaded.insert((13, 27), tuile);
        let mut eau = water::WaterVolumes::default();
        eau.insert_tile(
            (13, 27),
            vec![water::WaterBox { min_x: -50.0, max_x: 50.0, min_z: -50.0, max_z: 50.0, water_y: 1313.7, kind: "water".into(), quad: None }],
        );
        assert!(eau.get_water_at(Vec3::new(0.0, 398.0, 0.0)).is_some());

        let mut queue = CommandQueue::default();
        let mut commands = Commands::new(&mut queue, &world);
        streamed.despawn_all(&mut commands, &mut eau);
        queue.apply(&mut world);

        assert!(eau.get_water_at(Vec3::new(0.0, 398.0, 0.0)).is_none());
        assert!(world.get_entity(tuile).is_err());
        assert!(world.get_entity(enfant).is_err(), "la descendance part avec la racine");
        assert!(world.get_entity(autre).is_ok(), "rien d'autre n'est supprime");
    }

    /// TSK-1200 -- un modele illisible (preparation en echec, `None`) quitte la prechauffe : le
    /// placement qui l'attendait n'est plus saute, la file de placements peut se vider.
    #[test]
    fn tsk1200_un_modele_en_echec_quitte_la_prechauffe() {
        AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::new);
        let mut prechauffe = PrechauffeModeles::default();
        let cle = placements::CleModele::M2("World\\Absent\\Absent.m2".into(), None);
        let wmo = placements::CleModele::Wmo("World\\Absent.wmo".into());
        prechauffe.en_vol.insert(cle.clone(), AsyncComputeTaskPool::get().spawn(async { ProduitPrechauffe::M2(None) }));
        prechauffe.en_vol.insert(wmo.clone(), AsyncComputeTaskPool::get().spawn(async { ProduitPrechauffe::Wmo(None) }));
        assert_eq!(prechauffe.apercu(4), (2, vec!["World\\Absent.wmo".to_string(), "World\\Absent\\Absent.m2".to_string()]));
        let debut = std::time::Instant::now();
        while prechauffe.en_vol(&cle) || prechauffe.en_vol(&wmo) {
            assert!(debut.elapsed() < std::time::Duration::from_secs(10), "preparation en echec jamais recoltee");
            prechauffe.recolter(None, None);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(prechauffe.apercu(4).0, 0);
    }

    /// TSK-1200 -- l'apercu de la file de placements signale les placements qui attendent leur modele.
    #[test]
    fn tsk1200_l_apercu_de_la_file_nomme_les_placements_en_attente() {
        AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::new);
        let placement = |modele: &str| placements::Placement {
            hash: String::new(),
            kind: "m2".into(),
            model: modele.into(),
            pos: [0.0; 3],
            rot: [0.0; 3],
            scale: 1.0,
            wmo_unique_id: None,
            name_set: 0,
        };
        let mut prechauffe = PrechauffeModeles::default();
        let lent = placements::CleModele::M2("LENT.M2".into(), None);
        prechauffe.en_vol.insert(lent.clone(), AsyncComputeTaskPool::get().spawn(async { ProduitPrechauffe::M2(None) }));
        let mut file = PlacementSpawnQueue::default();
        assert_eq!((file.tuile(), file.restants()), (None, 0));
        file.tile = Some((32, 48));
        file.remaining = vec![
            (DataSource::Mpq, RenderLayers::default(), placement("LENT.M2"), None, Some(lent)),
            (DataSource::Mpq, RenderLayers::default(), placement("PRET.M2"), None, None),
        ];
        let (en_attente, premiers) = file.apercu(&prechauffe, 8);
        assert_eq!(en_attente, 1);
        assert_eq!(premiers, vec!["LENT.M2 (prechauffe)".to_string(), "PRET.M2".to_string()]);
        assert_eq!((file.tuile(), file.restants()), (Some((32, 48)), 2));
    }
}

/// Rattache `enfant` à `parent` au moment où la commande s'exécute. Un parent
/// déchargé entre-temps (téléportation, changement de carte : la tuile part
/// avec sa descendance) laisse l'enfant orphelin, qu'on supprime ; sans cela
/// `add_child` sur un identifiant périmé faisait paniquer le client.
pub fn rattacher_si_parent_vivant(commands: &mut Commands, parent: Entity, enfant: Entity) {
    commands.queue_silenced(move |world: &mut World| {
        if let Ok(mut p) = world.get_entity_mut(parent) {
            p.add_child(enfant);
        } else if let Ok(e) = world.get_entity_mut(enfant) {
            e.despawn();
        }
    });
}

#[cfg(test)]
mod tsk1009_atlas_du_sol {
    use super::*;

    #[test]
    fn chaque_case_de_l_atlas_se_reduit_sans_toucher_sa_voisine() {
        // Deux cases 4x4 : la premiere blanche, la seconde noire.
        let mut n0 = vec![255u8; 4 * 4 * 4];
        n0.extend(std::iter::repeat_n([0u8, 0, 0, 255], 16).flatten());
        let (d, niveaux) = chaine_de_l_atlas(n0, 4, 2);
        assert_eq!(niveaux, 3, "4 -> 2 -> 1");
        assert_eq!(d.len(), (32 + 8 + 2) * 4);
        let niveau1 = &d[32 * 4..40 * 4];
        assert!(niveau1[..16].iter().all(|&v| v == 255), "case blanche intacte");
        assert_eq!(&niveau1[16..20], &[0, 0, 0, 255], "case noire intacte");
        let image = image_de_l_atlas(vec![128u8; 4 * 8 * 4], 4, 2);
        assert_eq!(image.texture_descriptor.mip_level_count, 3);
    }
}

/// TSK-1212 : `terrain.wesl` tel que le navigateur le recoit. Naga (bureau) desactive l'analyse
/// d'uniformite en etage de fragment ; Tint (Chrome) l'applique et refuse tout le module (TSK-1210 :
/// `opaque_mesh_pipeline` invalide, terrain absent). Ces tests valident le shader par naga dans ses
/// deux variantes (`VERTEX_COLORS`, `DISTANCE_FOG`) et verifient qu'aucune derivee implicite ou
/// explicite n'est appelee sous un `if`/`for`/`loop`/`while`/`switch`, directement ou par une fonction.
#[cfg(test)]
mod tsk1212_shader_du_terrain_web {
    const SOURCE: &str = include_str!("../assets/shaders/terrain.wesl");
    /// Appels qui exigent un flot uniforme en WGSL (derivees, echantillonnage a derivees implicites).
    const DERIVEES: [&str; 13] = [
        "dpdx(", "dpdy(", "fwidth(", "dpdxCoarse(", "dpdyCoarse(", "dpdxFine(", "dpdyFine(", "fwidthCoarse(",
        "fwidthFine(", "textureSample(", "textureSampleBias(", "textureSampleCompare(", "textureSampleBaseClampToEdge(",
    ];

    fn sans_commentaire(l: &str) -> &str {
        l.split("//").next().unwrap_or("")
    }

    /// Applique les `@if(NOM)` de WESL (attribut sur l'instruction suivante, bloc compris) et retire les
    /// imports, comme le ferait le compilateur WESL de Bevy pour un jeu de definitions donne.
    fn preprocesser(source: &str, definis: &[&str]) -> String {
        let lignes: Vec<&str> = source.lines().collect();
        let mut sortie = Vec::new();
        let mut i = 0;
        while i < lignes.len() {
            let l = lignes[i].trim();
            if let Some(nom) = l.strip_prefix("@if(").and_then(|r| r.strip_suffix(')')) {
                i += 1;
                if !definis.contains(&nom) {
                    // Saute l'instruction suivante : une ligne, ou un bloc jusqu'a son accolade fermante.
                    let mut profondeur = 0i32;
                    loop {
                        let s = sans_commentaire(lignes[i]);
                        profondeur += s.matches('{').count() as i32 - s.matches('}').count() as i32;
                        i += 1;
                        if profondeur <= 0 && (s.trim_end().ends_with(';') || s.trim_end().ends_with('}')) {
                            break;
                        }
                    }
                }
                continue;
            }
            if l.starts_with("import ") {
                // `import a::{ ... };` peut tenir sur plusieurs lignes.
                while !sans_commentaire(lignes[i]).trim_end().ends_with(';') {
                    i += 1;
                }
                i += 1;
                continue;
            }
            sortie.push(lignes[i]);
            i += 1;
        }
        sortie.join("\n")
    }

    const ENTETE: &str = "struct VertexOutput { @builtin(position) position: vec4<f32>, @location(0) world_position: vec4<f32>, \
        @location(1) world_normal: vec3<f32>, @location(2) uv: vec2<f32>, @location(4) color: vec4<f32> }\n\
        struct View { world_position: vec3<f32>, view_from_world: mat4x4<f32> }\n\
        @group(0) @binding(0) var<uniform> view: View;\n\
        struct DirectionalLight { direction_to_light: vec3<f32> }\n\
        struct Lights { directional_lights: array<DirectionalLight, 10>, n_directional_lights: u32 }\n\
        @group(0) @binding(1) var<uniform> lights: Lights;\n\
        struct Globals { time: f32 }\n\
        @group(0) @binding(11) var<uniform> globals: Globals;\n\
        struct Fog { base_color: vec4<f32>, mode: u32 }\n\
        @group(0) @binding(10) var<uniform> fog: Fog;\n\
        const FOG_MODE_OFF: u32 = 0u;\n\
        fn fetch_directional_shadow(i: u32, p: vec4<f32>, n: vec3<f32>, z: f32, xy: vec2<f32>) -> f32 { return 1.0; }\n\
        fn apply_fog(f: Fog, c: vec4<f32>, p: vec3<f32>, v: vec3<f32>, xy: vec2<f32>) -> vec4<f32> { return mix(c, f.base_color, 0.5); }\n";

    fn wgsl(definis: &[&str]) -> String {
        let corps = preprocesser(SOURCE, definis)
            .replace("constants::MATERIAL_BIND_GROUP", "2")
            .replace("mesh_view_bindings::", "")
            .replace("shadows::", "");
        format!("{ENTETE}{corps}")
    }

    fn valider(definis: &[&str]) -> naga::Module {
        let source = wgsl(definis);
        let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{definis:?} : {}", e.emit_to_string(&source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{definis:?} : {}", e.emit_to_string(&source)));
        module
    }

    #[test]
    fn tsk1212_le_shader_du_terrain_se_valide_dans_ses_variantes() {
        for definis in [&[][..], &["VERTEX_COLORS"], &["DISTANCE_FOG"], &["VERTEX_COLORS", "DISTANCE_FOG"]] {
            let module = valider(definis);
            // L'uniforme du shader a la taille de celui de `TerrainMaterial` (5 vec4 + 64 vec4 d'eau).
            let (_, t) = module.types.iter().find(|(_, t)| t.name.as_deref() == Some("TerrainMaterial")).expect("TerrainMaterial");
            match &t.inner {
                naga::TypeInner::Struct { span, .. } => assert_eq!(*span as usize, std::mem::size_of::<bevy::math::Vec4>() * (5 + 64)),
                autre => panic!("{autre:?}"),
            }
        }
    }

    /// Profondeur de controle de chaque ligne a l'interieur des fonctions (1 = corps de la fonction).
    fn profondeurs(source: &str) -> Vec<(usize, i32, String)> {
        let mut profondeur = 0i32;
        let mut sortie = Vec::new();
        for (n, l) in source.lines().enumerate() {
            let s = sans_commentaire(l);
            sortie.push((n + 1, profondeur, s.to_string()));
            profondeur += s.matches('{').count() as i32 - s.matches('}').count() as i32;
        }
        sortie
    }

    #[test]
    fn tsk1212_aucune_derivee_en_flot_non_uniforme() {
        for definis in [&["VERTEX_COLORS", "DISTANCE_FOG"][..], &[]] {
            let source = preprocesser(SOURCE, definis);
            let lignes = profondeurs(&source);
            // Fonctions du shader qui derivent : leurs appels sont soumis a la meme regle.
            let mut a_surveiller: Vec<String> = DERIVEES.iter().map(|s| s.to_string()).collect();
            let mut fonction_courante = String::new();
            for (_, _, l) in &lignes {
                if let Some(r) = l.trim_start().strip_prefix("fn ") {
                    fonction_courante = r.split('(').next().unwrap_or("").trim().to_string();
                }
                if a_surveiller.iter().any(|d| l.contains(d.as_str())) && !fonction_courante.is_empty() {
                    let appel = format!("{fonction_courante}(");
                    if !a_surveiller.contains(&appel) {
                        a_surveiller.push(appel);
                    }
                }
            }
            let mut fautes = Vec::new();
            for (n, p, l) in &lignes {
                if l.trim_start().starts_with("fn ") {
                    continue;
                }
                for d in &a_surveiller {
                    // `textureSample(` ne doit pas attraper `textureSampleGrad(` : le motif inclut la parenthese.
                    let appel = l.match_indices(d.as_str()).any(|(i, _)| {
                        i == 0 || !l[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_')
                    });
                    if appel && *p > 1 {
                        fautes.push(format!("ligne {n} (profondeur {p}) : {}", l.trim()));
                    }
                }
            }
            assert!(fautes.is_empty(), "{definis:?} : derivees sous un bloc de controle (refusees par Chrome) :\n{}", fautes.join("\n"));
        }
    }

    /// Le garde ci-dessus detecte bien le cas de TSK-1210 (dpdy sous `if`).
    #[test]
    fn tsk1212_le_garde_attrape_le_cas_de_tsk1210() {
        let fautif = "fn f(x: f32) -> f32 {\n    var y = 0.0;\n    if x > 0.5 {\n        y = dpdy(x);\n    }\n    return y;\n}\n";
        let lignes = profondeurs(fautif);
        assert!(lignes.iter().any(|(_, p, l)| l.contains("dpdy(") && *p > 1));
    }
}
