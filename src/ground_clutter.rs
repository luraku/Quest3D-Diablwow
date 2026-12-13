//! TSK-731 -- végétation du sol (« ground effects ») : brins d'herbe, fleurs,
//! buissons bas semés sur chaque couche de terrain.
//!
//! Chaîne du client d'origine, lue dans ses DBC (WoWDBDefs, wowdev wiki) :
//! `effectId` de la couche de terrain (`MCLY`) -> `GroundEffectTexture` (4
//! doodads pondérés, densité) -> `GroundEffectDoodad` (modèle `.m2` de
//! `World\NoDXT\Detail\`). Rien n'est posé dans l'ADT : le client sème au
//! chargement de la tuile, et ce module fait de même, de façon déterministe.
//!
//! Réglages du panneau Vidéo > Effets : `groundEffectDensity` (16 à 64, 64 par
//! défaut) règle la quantité, `groundEffectDist` (70 à 140 yards) la portée.
//!
//! Écarts assumés avec le client : le nombre de touffes par chunk est un réglage
//! propre (proportionnel à la densité du DBC, plafonné ; TSK-1451) et non le
//! décompte exact du client, qui n'est pas documenté ; la touffe n'est posée que
//! là où sa couche est celle que l'on voit (couche dominante) ; pas de vent.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};

use bevy::light::NotShadowCaster;
use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use bevy::prelude::*;
use bevy::camera::visibility::RenderLayers;
use bevy::asset::RenderAssetUsages;
use quest3d_monde::GroundClutterInstance;
use quest3d_formats::adt::{AdtTile, MapChunk};
use quest3d_formats::dbc::DbcTable;
use quest3d_mpq::MpqSet;

/// Dossier des modèles quand le DBC ne donne qu'un nom de fichier.
const DOSSIER_DES_DETAILS: &str = r"world\nodxt\detail\";
/// Valeur maximale de la CVar `groundEffectDensity`.
const DENSITE_MAX_CVAR: f32 = 64.0;
/// Plafond de touffes par couche et par chunk : garde le coût par tuile borné.
const ESSAIS_MAX_PAR_COUCHE: u32 = 50;
/// Facteur entre la densité du DBC (0 à 16) et les essais par couche et chunk.
const ESSAIS_PAR_POINT_DE_DENSITE: u32 = 7;
/// Garde-fou de touffes par tuile (533 yards de côté). Il ne doit pas jouer : le
/// semis s'arrête au premier chunk qui le dépasse, laissant les suivants chauves
/// (mesuré : une tuile dense en pose environ 9 000 ; les bornes par chunk
/// suffisent à borner le coût).
const TOUFFES_PAR_TUILE_MAX: usize = 30_000;

/// Un effet de sol : jusqu'à 4 doodads pondérés et une densité.
#[derive(Debug, Clone, PartialEq)]
pub struct EffetDuSol {
    pub doodads: [u32; 4],
    pub poids: [u32; 4],
    pub densite: u32,
}

/// Tables de végétation lues dans les DBC du client, une fois.
#[derive(Debug, Default)]
pub struct TablesDuFouillis {
    effets: HashMap<u32, EffetDuSol>,
    modeles: HashMap<u32, String>,
}

impl TablesDuFouillis {
    /// `None` si l'une des deux tables est illisible.
    pub fn depuis_dbc(ground_effect_texture: &[u8], ground_effect_doodad: &[u8]) -> Option<Self> {
        let get = DbcTable::parse(ground_effect_texture).ok()?;
        let ged = DbcTable::parse(ground_effect_doodad).ok()?;
        let mut t = Self::default();
        for i in 0..get.record_count {
            let Some(r) = get.get_row_by_index(i) else { continue };
            let doodads = [r.get_u32(1), r.get_u32(2), r.get_u32(3), r.get_u32(4)];
            // Sans doodad, l'effet ne sème rien : on ne le retient pas.
            if doodads.iter().all(|&d| d == 0) {
                continue;
            }
            t.effets.insert(
                r.get_u32(0),
                EffetDuSol {
                    doodads,
                    poids: [r.get_u32(5), r.get_u32(6), r.get_u32(7), r.get_u32(8)],
                    densite: r.get_u32(9),
                },
            );
        }
        for i in 0..ged.record_count {
            let Some(r) = ged.get_row_by_index(i) else { continue };
            let (id, nom) = (r.get_u32(0), r.get_string(1));
            if id != 0 && !nom.is_empty() {
                t.modeles.insert(id, chemin_du_modele(nom));
            }
        }
        (!t.effets.is_empty() && !t.modeles.is_empty()).then_some(t)
    }

    /// TSK-1386 : ajoute les effets de `autre` absents d'ici ; ses doodads sont renumerotes (decalage) pour ne pas
    /// rencontrer ceux d'ici.
    pub fn completer_avec(&mut self, autre: Self) {
        const DECALAGE: u32 = 1 << 24;
        for (id, mut e) in autre.effets {
            if self.effets.contains_key(&id) {
                continue;
            }
            for d in e.doodads.iter_mut().filter(|d| **d != 0) {
                if let Some(m) = autre.modeles.get(d) {
                    self.modeles.insert(*d + DECALAGE, m.clone());
                }
                *d += DECALAGE;
            }
            self.effets.insert(id, e);
        }
    }

    pub fn effet(&self, effect_id: u32) -> Option<&EffetDuSol> {
        self.effets.get(&effect_id)
    }

    pub fn modele(&self, doodad: u32) -> Option<&str> {
        self.modeles.get(&doodad).map(String::as_str)
    }
}

/// `HoFGrassyD01.mdx` -> `world\nodxt\detail\hofgrassyd01.m2` ; un nom qui porte
/// déjà un dossier garde son dossier.
pub fn chemin_du_modele(nom: &str) -> String {
    // TSK-1263 : un modele 4.4 par FileDataID n'a pas de dossier.
    if nom.starts_with("fdid:") {
        return nom.to_string();
    }
    let bas = nom.to_ascii_lowercase().replace(".mdx", ".m2").replace(".mdl", ".m2");
    if bas.contains('\\') || bas.contains('/') { bas } else { format!("{DOSSIER_DES_DETAILS}{bas}") }
}

static TABLES: OnceLock<Option<Arc<TablesDuFouillis>>> = OnceLock::new();

/// Tables du client, lues au premier appel. `None` (journalisé une fois) si les
/// DBC manquent : pas de végétation, plutôt qu'une végétation inventée.
pub fn tables(mpq: &MpqSet) -> Option<Arc<TablesDuFouillis>> {
    TABLES
        .get_or_init(|| {
            let mut lues = mpq
                .read(r"DBFilesClient\GroundEffectTexture.dbc")
                .zip(mpq.read(r"DBFilesClient\GroundEffectDoodad.dbc"))
                .and_then(|(a, b)| TablesDuFouillis::depuis_dbc(&a, &b));
            // TSK-1386 : des effets que les tuiles Retail citent manquent aux DB2 de 70961 (1113, 1125...) ; ceux des
            // tables WotLK (archives MPQ) les completent, leurs modeles (par chemin) etant lus dans le client Retail.
            if crate::personnages_hd::retail_actif() {
                let wotlk = mpq
                    .read_dans_les_archives(r"DBFilesClient\GroundEffectTexture.dbc")
                    .zip(mpq.read_dans_les_archives(r"DBFilesClient\GroundEffectDoodad.dbc"))
                    .and_then(|(a, b)| TablesDuFouillis::depuis_dbc(&a, &b));
                if let (Some(t), Some(w)) = (lues.as_mut(), wotlk) {
                    let avant = t.effets.len();
                    t.completer_avec(w);
                    info!("[fouillis] Retail : {} effets completes depuis les tables WotLK", t.effets.len() - avant);
                }
            }
            match &lues {
                Some(t) => info!("[fouillis] {} effets de sol, {} modeles de details", t.effets.len(), t.modeles.len()),
                None => warn!("[fouillis] GroundEffectTexture/GroundEffectDoodad illisibles : pas de vegetation du sol"),
            }
            lues.map(Arc::new)
        })
        .clone()
}

/// Réglages courants (CVars), lus au chargement d'une tuile.
static DENSITE: AtomicU32 = AtomicU32::new(0x4280_0000); // 64.0
static DISTANCE: AtomicU32 = AtomicU32::new(0x430C_0000); // 140.0

/// Nombre de tranches de densité : chaque touffe appartient à une tranche, et
/// la CVar ne fait que montrer ou cacher des tranches (effet immediat, sans
/// ressemer ni recharger les tuiles).
pub const TRANCHES: u8 = 4;

/// Tranche d'une touffe, deterministe d'apres sa position.
fn tranche_de(p: [f32; 3]) -> u8 {
    let h = p[0].to_bits().wrapping_mul(0x9E37_79B1) ^ p[2].to_bits().wrapping_mul(0x85EB_CA6B);
    ((h >> 13) % TRANCHES as u32) as u8
}

/// Nombre de tranches visibles pour la densite courante (au moins 1).
pub fn tranches_visibles() -> u8 {
    tranches_pour(echelle_de_densite())
}

fn tranches_pour(echelle: f32) -> u8 {
    ((echelle * TRANCHES as f32).ceil() as u8).clamp(1, TRANCHES)
}

/// Échelle de quantité, de 0,25 (curseur au minimum) à 1 (par défaut, au maximum).
pub fn echelle_de_densite() -> f32 {
    (f32::from_bits(DENSITE.load(Ordering::Relaxed)) / DENSITE_MAX_CVAR).clamp(0.0, 1.0)
}

/// Portée d'affichage en yards.
pub fn distance_d_affichage() -> f32 {
    f32::from_bits(DISTANCE.load(Ordering::Relaxed)).clamp(70.0, 140.0)
}

/// Relie `groundEffectDensity` et `groundEffectDist` au semis. Une tuile déjà
/// chargée garde sa quantité : le changement joue à partir des suivantes.
pub fn pont_cvars_fouillis_system(lua: Option<Res<crate::gui_bridge::LuaRuntime>>) {
    let Some(lua) = lua else { return };
    let Ok(engine) = lua.0.read() else { return };
    let Ok(cvars) = engine.lua.globals().get::<quest3d_lua::mlua::Table>("__QUEST3D_CVARS__") else { return };
    let lire = |nom: &str| cvars.get::<Option<String>>(nom).ok().flatten().and_then(|s| s.parse::<f32>().ok());
    if let Some(d) = lire("groundEffectDensity") {
        let d = d.clamp(16.0, DENSITE_MAX_CVAR);
        if DENSITE.swap(d.to_bits(), Ordering::Relaxed) != d.to_bits() {
            info!("[fouillis] groundEffectDensity={d} -> echelle {:.2} (immediat)", d / DENSITE_MAX_CVAR);
        }
    }
    if let Some(d) = lire("groundEffectDist") {
        let d = d.clamp(70.0, 140.0);
        if DISTANCE.swap(d.to_bits(), Ordering::Relaxed) != d.to_bits() {
            info!("[fouillis] groundEffectDist={d} yards (a partir des prochaines tuiles)");
        }
    }
}

/// Générateur déterministe (congruentiel linéaire, constantes de Numerical Recipes).
struct Graine(u32);
impl Graine {
    fn suivant(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        self.0
    }
    /// Flottant dans `[0, 1)`.
    fn flottant(&mut self) -> f32 {
        (self.suivant() >> 8) as f32 / (1u32 << 24) as f32
    }
}

/// Point du sol de scène pour `(u, v)` dans un chunk : `u` (colonne) va vers
/// l'ouest et `v` (ligne) vers le nord, chacun de 0 à 1 (comme
/// `MapChunk::triangulate`). Interpolation bilinéaire des 9x9 sommets extérieurs
/// (indice `ligne * 17 + colonne`) : les 8x8 sommets intérieurs sont ignorés.
pub fn point_du_sol(positions: &[[f32; 3]], u: f32, v: f32) -> Option<[f32; 3]> {
    if positions.len() < 145 {
        return None;
    }
    let (fu, fv) = (u.clamp(0.0, 1.0) * 8.0, v.clamp(0.0, 1.0) * 8.0);
    let (c0, r0) = ((fu as usize).min(7), (fv as usize).min(7));
    let (tu, tv) = (fu - c0 as f32, fv - r0 as f32);
    let p = |r: usize, c: usize| positions[r * 17 + c];
    let (a, b, c, d) = (p(r0, c0), p(r0, c0 + 1), p(r0 + 1, c0), p(r0 + 1, c0 + 1));
    let mut o = [0.0f32; 3];
    for k in 0..3 {
        let haut = a[k] + (b[k] - a[k]) * tu;
        let bas = c[k] + (d[k] - c[k]) * tu;
        o[k] = haut + (bas - haut) * tv;
    }
    Some(o)
}

/// Sème la végétation d'une tuile. `tile_x`/`tile_y` sont ceux de
/// `AdtTile::triangulate` ; `echelle` vient de [`echelle_de_densite`].
pub fn semer(
    adt: &AdtTile,
    tile_x: i32,
    tile_y: i32,
    origine_x: f32,
    origine_y: f32,
    tables: &TablesDuFouillis,
    echelle: f32,
) -> Vec<GroundClutterInstance> {
    let mut sortie = Vec::new();
    for chunk in &adt.chunks {
        if sortie.len() >= TOUFFES_PAR_TUILE_MAX {
            break;
        }
        semer_un_chunk(chunk, tile_x, tile_y, origine_x, origine_y, tables, echelle, &mut sortie);
    }
    sortie
}

#[allow(clippy::too_many_arguments)]
#[allow(clippy::needless_range_loop)] // TSK-1417 : l'indice est le choix rendu (zone d'un depassement connu, hors perimetre)
fn semer_un_chunk(
    chunk: &MapChunk,
    tile_x: i32,
    tile_y: i32,
    origine_x: f32,
    origine_y: f32,
    tables: &TablesDuFouillis,
    echelle: f32,
    sortie: &mut Vec<GroundClutterInstance>,
) {
    let maillage = chunk.triangulate(tile_x, tile_y, origine_x, origine_y, false);
    for (couche, l) in chunk.layers.iter().enumerate() {
        let Some(effet) = tables.effet(l.effect_id) else { continue };
        let densite = ((effet.densite.min(16) as f32) * echelle).round() as u32;
        if densite == 0 {
            continue;
        }
        let essais = (densite * ESSAIS_PAR_POINT_DE_DENSITE).clamp(3, ESSAIS_MAX_PAR_COUCHE);
        let poids_total: u32 = effet.poids.iter().sum::<u32>().max(1);
        let mut graine = Graine(
            ((tile_x as u32 & 0xFF) << 24)
                ^ ((tile_y as u32 & 0xFF) << 16)
                ^ ((chunk.index_x & 0x1F) << 8)
                ^ ((chunk.index_y & 0x1F) << 3)
                ^ (couche as u32 & 0x7),
        );
        for _ in 0..essais {
            let (u, v) = (graine.flottant(), graine.flottant());
            // Seulement là où cette couche est celle que l'on voit.
            if crate::footsteps::couche_dominante(chunk, u, v) != couche {
                continue;
            }
            // Tirage du doodad selon les poids (un poids nul compte pour 1).
            let tirage = graine.suivant() % poids_total;
            let (mut cumul, mut choix) = (0u32, 0usize);
            for i in 0..4 {
                cumul += effet.poids[i].max(1);
                if tirage < cumul {
                    choix = i;
                    break;
                }
            }
            let Some(modele) = tables.modele(effet.doodads[choix]) else { continue };
            let Some(position) = point_du_sol(&maillage.positions, u, v) else { continue };
            sortie.push(GroundClutterInstance {
                model: modele.to_string(),
                position,
                yaw: graine.flottant() * std::f32::consts::TAU,
                scale: 0.85 + graine.flottant() * 0.35,
            });
        }
    }
}

/// Côté d'un secteur de fusion, en yards de scène (un quart de tuile) : assez
/// petit pour que la portée d'affichage écarte les secteurs lointains, assez
/// grand pour garder le nombre de maillages par tuile a quelques dizaines.
const SECTEUR_YD: f32 = quest3d_formats::adt::ADT_TILE_YD / 4.0;

/// Fusionne des copies d'un maillage (position, échelle, rotation)
/// en un seul : un seul dessin pour tout un secteur au lieu d'une entité par
/// touffe. `None` si le maillage source n'a pas de sommets ou de triangles.
pub fn fusionner(source: &Mesh, copies: &[(Vec3, f32, Quat)]) -> Option<Mesh> {
    let Some(VertexAttributeValues::Float32x3(positions)) = source.attribute(Mesh::ATTRIBUTE_POSITION) else {
        return None;
    };
    let normales: Option<&Vec<[f32; 3]>> = match source.attribute(Mesh::ATTRIBUTE_NORMAL) {
        Some(VertexAttributeValues::Float32x3(n)) => Some(n),
        _ => None,
    };
    let uv: Option<&Vec<[f32; 2]>> = match source.attribute(Mesh::ATTRIBUTE_UV_0) {
        Some(VertexAttributeValues::Float32x2(u)) => Some(u),
        _ => None,
    };
    let indices: Vec<u32> = match source.indices()? {
        Indices::U16(i) => i.iter().map(|&x| x as u32).collect(),
        Indices::U32(i) => i.clone(),
    };
    if positions.is_empty() || indices.is_empty() || copies.is_empty() {
        return None;
    }
    let n = positions.len();
    let mut pos = Vec::with_capacity(n * copies.len());
    let mut nor = Vec::with_capacity(n * copies.len());
    let mut uvs = Vec::with_capacity(n * copies.len());
    let mut idx = Vec::with_capacity(indices.len() * copies.len());
    for (k, &(position, echelle, rotation)) in copies.iter().enumerate() {
        let base = (k * n) as u32;
        for i in 0..n {
            let p = position + rotation * (Vec3::from_array(positions[i]) * echelle);
            pos.push(p.to_array());
            nor.push(match normales {
                Some(ns) => (rotation * Vec3::from_array(ns[i])).to_array(),
                None => [0.0, 1.0, 0.0],
            });
            uvs.push(uv.map_or([0.0, 0.0], |u| u[i]));
        }
        idx.extend(indices.iter().map(|&i| base + i));
    }
    let mut m = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    m.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos);
    m.insert_attribute(Mesh::ATTRIBUTE_NORMAL, nor);
    m.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    m.insert_indices(Indices::U32(idx));
    Some(m)
}

/// Secteur d'une position de scène.
fn secteur(p: [f32; 3]) -> (i32, i32) {
    ((p[0] / SECTEUR_YD).floor() as i32, (p[2] / SECTEUR_YD).floor() as i32)
}

/// Secteur de végétation : sa boîte englobante, pour le masquer au-delà de la
/// portée d'affichage (`groundEffectDist`).
#[derive(Component, Debug, Clone, Copy)]
pub struct SecteurDeFouillis {
    pub centre: Vec3,
    /// Demi-diagonale de la boîte : la distance se mesure jusqu'à son bord.
    pub rayon: f32,
    /// Tranche de densite du groupe (voir [`TRANCHES`]).
    pub tranche: u8,
}

/// Boîte englobante d'un groupe de touffes, avec la marge d'un modèle (2 yards).
fn secteur_englobant(copies: &[(Vec3, f32, Quat)]) -> SecteurDeFouillis {
    let (mut mn, mut mx) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for (p, _, _) in copies {
        mn = mn.min(*p);
        mx = mx.max(*p);
    }
    SecteurDeFouillis { centre: (mn + mx) * 0.5, rayon: (mx - mn).length() * 0.5 + 2.0, tranche: 0 }
}

/// Pose la végétation d'une tuile sous `parent` : les touffes sont regroupées par
/// secteur et par modèle, chaque groupe fusionné en un seul maillage. Rend le
/// nombre d'entités créées.
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn poser_le_fouillis(
    commands: &mut Commands,
    parent: Entity,
    instances: &[GroundClutterInstance],
    cache: &mut crate::m2_loader::M2ModelCache,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
    couches: RenderLayers,
) -> usize {
    #[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
    let mut groupes: HashMap<((i32, i32), u8, &str), Vec<(Vec3, f32, Quat)>> = HashMap::new();
    // Les maillages M2 sont en Z vers le haut : on les redresse comme le fait le
    // placement des decors (`zup_rotation`), puis on tourne autour de la verticale.
    let redresse = crate::coords::zup_rotation();
    for i in instances {
        groupes
            .entry((secteur(i.position), tranche_de(i.position), i.model.as_str()))
            .or_default()
            .push((Vec3::from_array(i.position), i.scale, Quat::from_rotation_y(i.yaw) * redresse));
    }
    let mut crees = 0;
    #[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
    let mut modeles: HashMap<&str, Vec<(Handle<Mesh>, Handle<StandardMaterial>)>> = HashMap::new();
    let mut manquants = 0;
    // Une touffe se voit des deux cotes : on double la face sans toucher au
    // materiau partage avec les decors (memes modeles, autres reglages).
    let mut doubles_faces: HashMap<Handle<StandardMaterial>, Handle<StandardMaterial>> = HashMap::new();
    for ((_, tranche, modele), copies) in &groupes {
        if !modeles.contains_key(modele) {
            let parts = match cache.load_m2_model(modele, None, meshes, materials, images) {
                Some(l) if !l.parts.is_empty() => l.parts.clone(),
                Some(l) => vec![(l.mesh.clone(), l.material.clone())],
                None => {
                    manquants += 1;
                    Vec::new()
                }
            };
            let parts = parts.into_iter().map(|(m, mat)| (cache.static_variant_of(&m, meshes), mat)).collect();
            modeles.insert(modele, parts);
        }
        let secteur = SecteurDeFouillis { tranche: *tranche, ..secteur_englobant(copies) };
        for (mesh, materiau) in &modeles[modele] {
            let materiau = doubles_faces.entry(materiau.clone()).or_insert_with(|| {
                let mut m = materials.get(materiau).cloned().unwrap_or_default();
                m.double_sided = true;
                m.cull_mode = None;
                materials.add(m)
            });
            let Some(fusion) = meshes.get(mesh).and_then(|s| fusionner(s, copies)) else { continue };
            let entite = commands
                .spawn((
                    Mesh3d(meshes.add(fusion)),
                    MeshMaterial3d(materiau.clone()),
                    Transform::IDENTITY,
                    NotShadowCaster,
                    couches.clone(),
                    secteur,
                ))
                .id();
            crate::tiles::rattacher_si_parent_vivant(commands, parent, entite);
            crees += 1;
        }
    }
    if manquants > 0 {
        debug!("[fouillis] {manquants} modele(s) de detail introuvables ou illisibles");
    }
    crees
}

/// TSK-911 : une fusion prete a poser (un maillage, un secteur, un modele pour son materiau).
pub struct FouillisFusionne {
    pub secteur: SecteurDeFouillis,
    pub modele: String,
    pub mesh: Mesh,
}

/// TSK-911 : meme regroupement que `poser_le_fouillis`, mais sans `World` ni `Assets` : les touffes
/// dont `mesh_de` connait le maillage source (prechauffe du modele) sont fusionnees ici, sur le pool
/// de calcul ; les autres sont rendues telles quelles, a poser par `poser_le_fouillis`.
pub fn fusionner_le_fouillis<'a>(
    instances: &[GroundClutterInstance],
    mesh_de: impl Fn(&str) -> Option<&'a Mesh>,
) -> (Vec<FouillisFusionne>, Vec<GroundClutterInstance>) {
    #[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
    let mut groupes: HashMap<((i32, i32), u8, &str), Vec<(Vec3, f32, Quat)>> = HashMap::new();
    let mut restes = Vec::new();
    let redresse = crate::coords::zup_rotation();
    for i in instances {
        if mesh_de(&i.model).is_none() {
            restes.push(i.clone());
            continue;
        }
        groupes
            .entry((secteur(i.position), tranche_de(i.position), i.model.as_str()))
            .or_default()
            .push((Vec3::from_array(i.position), i.scale, Quat::from_rotation_y(i.yaw) * redresse));
    }
    let mut fusions = Vec::with_capacity(groupes.len());
    for ((_, tranche, modele), copies) in &groupes {
        let Some(source) = mesh_de(modele) else { continue };
        let Some(mesh) = fusionner(source, copies) else { continue };
        let secteur = SecteurDeFouillis { tranche: *tranche, ..secteur_englobant(copies) };
        fusions.push(FouillisFusionne { secteur, modele: modele.to_string(), mesh });
    }
    (fusions, restes)
}

/// TSK-911 : pose des fusions deja calculees : `Assets::add` du maillage et materiau double face du
/// modele (cache, dont la prechauffe a ete deposee) ; une entite par fusion.
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn poser_les_fusions(
    commands: &mut Commands,
    parent: Entity,
    fusions: Vec<FouillisFusionne>,
    cache: &mut crate::m2_loader::M2ModelCache,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
    couches: RenderLayers,
) -> usize {
    let mut materiaux: HashMap<String, Option<Handle<StandardMaterial>>> = HashMap::new();
    let mut crees = 0;
    for f in fusions {
        let materiau = materiaux
            .entry(f.modele.clone())
            .or_insert_with(|| {
                let charge = cache.load_m2_model(&f.modele, None, meshes, materials, images)?;
                let source = charge.parts.first().map(|(_, m)| m.clone()).unwrap_or(charge.material);
                let mut m = materials.get(&source).cloned().unwrap_or_default();
                m.double_sided = true;
                m.cull_mode = None;
                Some(materials.add(m))
            })
            .clone();
        let Some(materiau) = materiau else { continue };
        let entite = commands
            .spawn((Mesh3d(meshes.add(f.mesh)), MeshMaterial3d(materiau), Transform::IDENTITY, NotShadowCaster, couches.clone(), f.secteur))
            .id();
        crate::tiles::rattacher_si_parent_vivant(commands, parent, entite);
        crees += 1;
    }
    crees
}

/// Masque les secteurs de végétation au-delà de `groundEffectDist`, mesuré
/// jusqu'au bord de chaque secteur. Bevy a bien une portée d'affichage
/// (`VisibilityRange`), mais elle fait disparaître la couleur de ces maillages
/// (mesuré : trous bleu ciel à la place des touffes), d'où ce système.
pub fn portee_du_fouillis_system(
    camera: Query<&Transform, (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    mut secteurs: Query<(&SecteurDeFouillis, &mut Visibility)>,
    mut horloge: Local<f32>,
    mut dernier: Local<(u32, u32)>,
    time: Res<Time>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("portee_du_fouillis_system");
    *horloge += time.delta_secs();
    if *horloge < 0.25 {
        return;
    }
    *horloge = 0.0;
    let Ok(camera) = camera.single() else { return };
    let portee = distance_d_affichage();
    let tranches = tranches_visibles();
    let (mut montres, mut total) = (0u32, 0u32);
    for (secteur, mut visibilite) in &mut secteurs {
        let voulue = if secteur.tranche < tranches && distance_au_secteur(camera.translation, secteur) <= portee {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *visibilite != voulue {
            *visibilite = voulue;
        }
        total += 1;
        montres += (voulue == Visibility::Inherited) as u32;
    }
    if *dernier != (montres, total) {
        info!("[fouillis] {montres}/{total} groupes visibles ({tranches}/{TRANCHES} tranches)");
        *dernier = (montres, total);
    }
}

/// Distance de `point` au bord du secteur (0 à l'intérieur).
fn distance_au_secteur(point: Vec3, secteur: &SecteurDeFouillis) -> f32 {
    (point.distance(secteur.centre) - secteur.rayon).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_formats::adt::TextureLayer;

    fn dbc(champs: usize, lignes: &[Vec<u32>], chaines: &[&str]) -> Vec<u8> {
        let mut bloc = vec![0u8];
        let mut decalages = Vec::new();
        for c in chaines {
            decalages.push(bloc.len() as u32);
            bloc.extend_from_slice(c.as_bytes());
            bloc.push(0);
        }
        let mut o = Vec::new();
        o.extend_from_slice(b"WDBC");
        o.extend_from_slice(&(lignes.len() as u32).to_le_bytes());
        o.extend_from_slice(&(champs as u32).to_le_bytes());
        o.extend_from_slice(&((champs * 4) as u32).to_le_bytes());
        o.extend_from_slice(&(bloc.len() as u32).to_le_bytes());
        for l in lignes {
            let mut l = l.clone();
            l.resize(champs, 0);
            for v in l {
                o.extend_from_slice(&v.to_le_bytes());
            }
        }
        o.extend_from_slice(&bloc);
        let _ = decalages;
        o
    }

    #[cfg(feature = "cata")]
    /// TSK-1263 : client Cata 4.4 seul : les modeles du fouillis d'Elwynn (effets de la tuile 32_48)
    /// se resolvent par `GroundEffectDoodad` (DB2 sans nom, FileDataID 1308057) et se preparent.
    #[test]
    fn tsk1263_le_fouillis_cata_a_ses_modeles() {
        let Some(casc) = quest3d_donnees_cata::client_cata_de_test() else { return };
        let set = quest3d_donnees_cata::ouvrir(std::path::Path::new(&casc)).expect("CASC");
        assert_eq!(chemin_du_modele("fdid:189217"), "fdid:189217");
        let t = TablesDuFouillis::depuis_dbc(
            &set.read(r"DBFilesClient\GroundEffectTexture.dbc").expect("GroundEffectTexture"),
            &set.read(r"DBFilesClient\GroundEffectDoodad.dbc").expect("GroundEffectDoodad fabrique"),
        )
        .expect("tables du fouillis");
        let tuile = crate::adt_loader::load_adt_tile_from_set(&set, "Azeroth", 32, 48, 0.0, 0.0).expect("tuile");
        let mut modeles: Vec<String> = Vec::new();
        for c in tuile.ground_clutter.iter() {
            if !modeles.contains(&c.model) {
                modeles.push(c.model.clone());
            }
        }
        let rates: Vec<_> = modeles.iter().filter(|m| crate::m2_loader::prechauffer_m2(&set, m, None).is_none()).collect();
        println!("fouillis : {} effets, {} modeles ; tuile 32_48 : {} touffes, {} modeles distincts, {} non prepares {:?}",
            t.effets.len(), t.modeles.len(), tuile.ground_clutter.len(), modeles.len(), rates.len(), rates.iter().take(3).collect::<Vec<_>>());
        assert!(!tuile.ground_clutter.is_empty() && rates.is_empty());
    }

    /// Effet 900 : doodads 1 et 2 (poids 3 et 1), densité 8 ; effet 901 sans doodad.
    #[test]
    fn tsk1386_les_effets_absents_se_completent_sans_melanger_les_doodads() {
        let mut ici = tables();
        let mut autre = tables();
        autre.effets.insert(1113, EffetDuSol { doodads: [1, 0, 0, 0], poids: [1, 0, 0, 0], densite: 8 });
        autre.modeles.insert(1, "world\\nodxt\\detail\\autre.m2".into());
        let avant = ici.effets.len();
        ici.completer_avec(autre);
        assert_eq!(ici.effets.len(), avant + 1, "seul l'effet absent s'ajoute");
        let e = ici.effet(1113).unwrap();
        assert_eq!(ici.modele(e.doodads[0]), Some("world\\nodxt\\detail\\autre.m2"));
        assert_ne!(ici.modele(1), Some("world\\nodxt\\detail\\autre.m2"), "le doodad 1 d'ici reste le sien");
    }

    fn tables() -> TablesDuFouillis {
        let get = dbc(
            11,
            &[
                vec![900, 1, 2, 0, 0, 3, 1, 1, 1, 8, 5],
                vec![901, 0, 0, 0, 0, 1, 1, 1, 1, 8, 5],
            ],
            &[],
        );
        // Les noms de modèle sont des décalages dans le bloc de chaînes : le bloc
        // commence par un octet nul, puis « HoFGrassyD01.mdx » (16 + 1 octets).
        let ged = dbc(3, &[vec![1, 1, 0], vec![2, 18, 0]], &["HoFGrassyD01.mdx", "Sub\\Herbe02.mdl"]);
        TablesDuFouillis::depuis_dbc(&get, &ged).unwrap()
    }

    /// TSK-731 : un effet sans doodad n'est pas retenu, et les noms de modèle
    /// deviennent des chemins `.m2` (dossier des détails par défaut).
    #[test]
    fn les_tables_resolvent_les_modeles() {
        let t = tables();
        assert!(t.effet(901).is_none(), "effet sans doodad");
        assert_eq!(t.effet(900).map(|e| e.densite), Some(8));
        assert_eq!(t.modele(1), Some(r"world\nodxt\detail\hofgrassyd01.m2"));
        assert_eq!(t.modele(2), Some(r"sub\herbe02.m2"), "un nom avec dossier garde son dossier");
        assert_eq!(chemin_du_modele("DunGra01.mdl"), r"world\nodxt\detail\dungra01.m2");
    }

    fn chunk_a_effet(effet: u32, couches: usize) -> MapChunk {
        let mut c = MapChunk {
            layers: vec![TextureLayer::default(); couches],
            ..Default::default()
        };
        c.layers[0].effect_id = effet;
        c.alpha_maps = vec![vec![0u8; 4096]; couches.saturating_sub(1)];
        c
    }

    fn sol_plat() -> Vec<[f32; 3]> {
        (0..145).map(|i| [(i % 17) as f32, 5.0, (i / 17) as f32]).collect()
    }

    /// Le semis est déterministe, borné, et ne pose que les doodads de l'effet.
    #[test]
    fn le_semis_est_deterministe_et_borne() {
        let t = tables();
        let chunk = chunk_a_effet(900, 1);
        let mut a = Vec::new();
        let mut b = Vec::new();
        // `triangulate` demande un chunk réel : on teste `semer_un_chunk` via un
        // maillage plat en passant par `point_du_sol` (voir test suivant) et ici
        // par le décompte d'essais.
        semer_un_chunk(&chunk, 12, 20, 0.0, 0.0, &t, 1.0, &mut a);
        semer_un_chunk(&chunk, 12, 20, 0.0, 0.0, &t, 1.0, &mut b);
        assert_eq!(a, b, "meme graine, meme semis");
        assert!(!a.is_empty() && a.len() <= ESSAIS_MAX_PAR_COUCHE as usize);
        assert!(a.iter().all(|i| i.model == r"world\nodxt\detail\hofgrassyd01.m2" || i.model == r"sub\herbe02.m2"));
        // Moins de densite : moins de touffes.
        let mut peu = Vec::new();
        semer_un_chunk(&chunk, 12, 20, 0.0, 0.0, &t, 0.25, &mut peu);
        assert!(peu.len() < a.len(), "{} >= {}", peu.len(), a.len());
        // Effet inconnu : rien.
        let mut rien = Vec::new();
        semer_un_chunk(&chunk_a_effet(7, 1), 12, 20, 0.0, 0.0, &t, 1.0, &mut rien);
        assert!(rien.is_empty());
    }

    /// Une couche entièrement recouverte par la suivante ne porte pas d'herbe.
    #[test]
    fn une_couche_recouverte_ne_seme_pas() {
        let t = tables();
        let mut chunk = chunk_a_effet(900, 2);
        chunk.alpha_maps[0].iter_mut().for_each(|x| *x = 255);
        let mut sortie = Vec::new();
        semer_un_chunk(&chunk, 12, 20, 0.0, 0.0, &t, 1.0, &mut sortie);
        assert!(sortie.is_empty(), "la couche 0 est invisible sous la couche 1");
    }

    /// Interpolation bilinéaire du sol : les coins et le centre.
    #[test]
    fn le_point_du_sol_interpole() {
        let sol = sol_plat();
        assert_eq!(point_du_sol(&sol, 0.0, 0.0), Some([0.0, 5.0, 0.0]));
        assert_eq!(point_du_sol(&sol, 1.0, 1.0), Some([8.0, 5.0, 8.0]));
        let m = point_du_sol(&sol, 0.5, 0.25).unwrap();
        assert!((m[0] - 4.0).abs() < 1e-4 && (m[2] - 2.0).abs() < 1e-4, "{m:?}");
        assert_eq!(point_du_sol(&sol[..10], 0.5, 0.5), None);
    }

    /// La fusion copie le maillage a chaque position, tourne autour de Y et
    /// decale les indices.
    #[test]
    fn la_fusion_copie_tourne_et_decale_les_indices() {
        let mut src = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
        src.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
        src.insert_indices(Indices::U16(vec![0, 1, 2]));
        let m = fusionner(&src, &[(Vec3::new(10.0, 0.0, 0.0), 2.0, Quat::IDENTITY), (Vec3::new(0.0, 5.0, 0.0), 1.0, Quat::from_rotation_y(std::f32::consts::FRAC_PI_2))]).unwrap();
        assert_eq!(m.count_vertices(), 6);
        let Some(Indices::U32(idx)) = m.indices() else { panic!("indices") };
        assert_eq!(idx.as_slice(), &[0, 1, 2, 3, 4, 5]);
        let Some(VertexAttributeValues::Float32x3(p)) = m.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!("positions") };
        assert_eq!(p[0], [12.0, 0.0, 0.0], "echelle 2 puis decalage de 10");
        assert!((Vec3::from_array(p[3]) - Vec3::new(0.0, 5.0, -1.0)).length() < 1e-5, "tourne de 90 degres autour de Y : x -> -z");
        assert!(fusionner(&src, &[]).is_none());
    }

    /// La portee se mesure jusqu'au bord du secteur, pas a son centre.
    #[test]
    fn la_portee_se_mesure_au_bord_du_secteur() {
        let copies = [(Vec3::new(0.0, 0.0, 0.0), 1.0, Quat::IDENTITY), (Vec3::new(60.0, 0.0, 0.0), 1.0, Quat::IDENTITY)];
        let s = secteur_englobant(&copies);
        assert_eq!(s.centre, Vec3::new(30.0, 0.0, 0.0));
        assert!((s.rayon - 32.0).abs() < 1e-4, "{}", s.rayon);
        assert_eq!(distance_au_secteur(Vec3::new(30.0, 5.0, 0.0), &s), 0.0, "a l'interieur");
        assert!((distance_au_secteur(Vec3::new(30.0 + 132.0, 0.0, 0.0), &s) - 100.0).abs() < 1e-3);
    }

    #[test]
    fn les_secteurs_decoupent_la_tuile_en_quarts() {
        assert_eq!(secteur([0.0, 3.0, 0.0]), (0, 0));
        assert_eq!(secteur([-1.0, 0.0, 134.0]), (-1, 1));
        assert_eq!(secteur([SECTEUR_YD, 0.0, SECTEUR_YD - 0.1]), (1, 0));
    }

    /// Curseur 16..64 (pas de 8) -> echelle 0,25..1 -> 1 a 4 tranches ; jamais 0.
    #[test]
    fn la_densite_montre_des_tranches() {
        assert_eq!(tranches_pour(0.25), 1);
        assert_eq!(tranches_pour(0.375), 2);
        assert_eq!(tranches_pour(0.5), 2);
        assert_eq!(tranches_pour(0.75), 3);
        assert_eq!(tranches_pour(1.0), 4);
        assert_eq!(tranches_pour(0.0), 1);
    }

    /// Les touffes se repartissent entre les 4 tranches (aucune vide, aucune
    /// ne prend tout).
    #[test]
    fn les_touffes_se_repartissent_dans_les_tranches() {
        let mut n = [0u32; TRANCHES as usize];
        for i in 0..4000 {
            let p = [(i % 80) as f32 * 1.37, 0.0, (i / 80) as f32 * 2.11];
            n[tranche_de(p) as usize] += 1;
        }
        for c in n {
            assert!(c > 600 && c < 1400, "repartition {n:?}");
        }
    }

    #[test]
    fn l_echelle_de_densite_suit_la_cvar() {
        DENSITE.store(64.0f32.to_bits(), Ordering::Relaxed);
        assert!((echelle_de_densite() - 1.0).abs() < 1e-6);
        DENSITE.store(16.0f32.to_bits(), Ordering::Relaxed);
        assert!((echelle_de_densite() - 0.25).abs() < 1e-6);
        DENSITE.store(64.0f32.to_bits(), Ordering::Relaxed);
    }
}
