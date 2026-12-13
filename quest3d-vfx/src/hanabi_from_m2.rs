//! TSK-449 : générateur d'`EffectAsset` bevy_hanabi à partir de la table de
//! données réelle extraite des sorts WoW (chaîne DBC + émetteurs `.m2`,
//! cf. `Quest3D/assets/vfx/spell_vfx_full_table.json` produite par
//! `backend/scripts/wow_spell_vfx_table.py`).
//!
//! Portée (voir audits TSK-449/450/451) :
//! - Composition multi-couches (TSK-451) : chaque modèle `.m2` produit une
//!   couche (`VfxLayer`) par `M2ParticleEmitter` *et* par `M2RibbonEmitter`
//!   exploitable, au lieu du seul premier émetteur de particules (v1
//!   TSK-449). `SpellVfxCatalog::layers_for_spell` renvoie l'ensemble des
//!   couches à instancier pour un sort.
//! - Les clés de couleur/alpha/échelle sont réparties uniformément sur
//!   `[0:1]` (le parseur Python actuel ne conserve pas les timestamps réels
//!   du `FBlock`, seulement les valeurs) -- approximation à affiner si le
//!   rendu s'avère visuellement insuffisant.
//! - Texture (TSK-450) : le slot de texture de chaque `EffectAsset` reste
//!   nommé `ROUND_MASK_SLOT` (un seul slot par effet, cf. TSK-447), mais
//!   l'image qui y est réellement bindée au spawn (`EffectMaterial.images[0]`)
//!   est désormais la PNG convertie depuis le `texture_path` de la couche
//!   quand elle existe sur disque (`backend/scripts/wow_spell_textures.py`),
//!   avec repli sur le masque rond générique sinon.
//! - Rubans (TSK-451) : rendus via le mécanisme natif `Attribute::RIBBON_ID`
//!   de bevy_hanabi (cf. `examples/ribbon.rs` du crate) -- toutes les
//!   particules d'un effet ruban partagent le même `RIBBON_ID`, ce qui les
//!   fait fusionner en un unique quad-strip trié par âge. Chaque couche de ce
//!   catalogue est attachée à l'os `bone_N` quand la hiérarchie de la cible
//!   est disponible ; la simulation globale conserve les arêtes déjà émises
//!   dans le monde et forme une trajectoire issue du mouvement réel. Les
//!   anciens modèles sans squelette gardent une tête fixe.

use std::collections::HashMap;

use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy_hanabi::prelude::*;
use serde::{Deserialize, Serialize};

use crate::hanabi_effects::capacity_for;

#[derive(Debug, Deserialize)]
pub struct SpellVisualEntry {
    pub name: String,
    #[serde(default)]
    pub school_mask: u32,
    #[serde(default)]
    pub visual_id: u32,
    // TSK-504 : un `SpellVisualKit` peut combiner plusieurs effets
    // simultanés (ex. LeftHandEffect + RightHandEffect) -- listes plutôt
    // que valeur unique, cf. `wow_spell_visuals.py::kit_paths`.
    #[serde(default)]
    pub precast: Vec<String>,
    #[serde(default)]
    pub cast: Vec<String>,
    #[serde(default)]
    pub impact: Vec<String>,
    /// TSK-707 : kit d'état (`StateKit`, colonne 4 de `SpellVisual.dbc`), le
    /// visuel d'une aura persistante. `None` : table antérieure à la colonne.
    #[serde(default)]
    pub state: Option<Vec<String>>,
    /// TSK-1188 : `PersistentAreaKit`, le visuel d'une zone au sol.
    #[serde(default)]
    pub area: Vec<String>,
    #[serde(default)]
    pub missile: Option<String>,
    /// TSK-805 R1.C01 : nom du slot du kit de chaque chemin, par phase (`precast`, `cast`, `impact`, `state`),
    /// liste parallele a celle des chemins. Absent des tables generees avant ce champ.
    #[serde(default)]
    pub slots: HashMap<String, Vec<String>>,
    /// TSK-805 R4.C02 : vitesse du missile (yards/s) de `Spell.dbc`. Absente : sort sans vitesse, ou table
    /// generee avant ce champ.
    #[serde(default)]
    pub speed: Option<f32>,
}

/// Slot d'un `SpellVisualKit` (colonne de `SpellVisualKit.dbc`) : ou le client accroche la couche.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotDeKit {
    MainGauche,
    MainDroite,
    Poitrine,
    Tete,
    Base,
    Souffle,
    Special(u8),
    /// TSK-1188 : `WorldEffect`, pose dans le monde (zone au sol).
    Monde,
    /// Repli de l'extracteur (modele du missile pris pour cast/impact) : pas un slot du kit.
    SubstitutionMissile,
}

impl SlotDeKit {
    pub fn depuis_nom(nom: &str) -> Option<Self> {
        Some(match nom {
            "LeftHandEffect" => Self::MainGauche,
            "RightHandEffect" => Self::MainDroite,
            "ChestEffect" => Self::Poitrine,
            "HeadEffect" => Self::Tete,
            "BaseEffect" => Self::Base,
            "BreathEffect" => Self::Souffle,
            "SpecialEffect0" => Self::Special(0),
            "SpecialEffect1" => Self::Special(1),
            "SpecialEffect2" => Self::Special(2),
            "WorldEffect" => Self::Monde,
            "MissileSubstitution" => Self::SubstitutionMissile,
            _ => return None,
        })
    }
}

impl SpellVisualEntry {
    /// Chemins d'une phase avec le slot de chacun (`None` : table sans `slots`, ou nom inconnu). Une seule
    /// liste, pour que le slot ne se separe pas de son chemin quand l'appelant filtre les modeles disponibles.
    pub fn couches_de_kit(&self, phase: VfxPhase) -> Vec<(&str, Option<SlotDeKit>)> {
        let (cle, chemins): (&str, &[String]) = match phase {
            VfxPhase::Precast => ("precast", &self.precast),
            VfxPhase::Cast => ("cast", &self.cast),
            VfxPhase::Impact => ("impact", &self.impact),
            VfxPhase::Sustained => ("state", self.state.as_deref().unwrap_or(&self.impact)),
            VfxPhase::Zone => ("area", &self.area),
            VfxPhase::Missile => return self.missile.iter().map(|m| (m.as_str(), None)).collect(),
        };
        let slots = self.slots.get(cle).filter(|s| s.len() == chemins.len());
        chemins
            .iter()
            .enumerate()
            .map(|(i, c)| (c.as_str(), slots.and_then(|s| SlotDeKit::depuis_nom(&s[i]))))
            .collect()
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct M2ParticleEmitterData {
    #[serde(default)]
    pub particle_id: i32,
    #[serde(default)]
    pub bone: u32,
    #[serde(default)]
    pub texture_path: String,
    #[serde(default)]
    pub blending_type: u8,
    #[serde(default)]
    pub emitter_type: u8,
    #[serde(default = "one_u32")]
    pub texture_rows: u32,
    #[serde(default = "one_u32")]
    pub texture_cols: u32,
    #[serde(default)]
    pub position: [f32; 3],
    #[serde(default)]
    pub emission_speed: Vec<f32>,
    #[serde(default)]
    pub speed_variation: Vec<f32>,
    /// TSK-1191 : angles d'emission (vertical, horizontal) ; vides dans les anciennes tables.
    #[serde(default)]
    pub vertical_range: Vec<f32>,
    #[serde(default)]
    pub horizontal_range: Vec<f32>,
    #[serde(default)]
    pub gravity: Vec<f32>,
    #[serde(default)]
    pub lifespan: Vec<f32>,
    #[serde(default)]
    pub emission_rate: Vec<f32>,
    #[serde(default)]
    pub emission_area_length: Vec<f32>,
    #[serde(default)]
    pub emission_area_width: Vec<f32>,
    #[serde(default)]
    pub color_keys: Vec<[f32; 3]>,
    #[serde(default)]
    pub alpha_keys: Vec<f32>,
    #[serde(default)]
    pub scale_keys: Vec<f32>,
    /// Timestamps M2 natifs (ticks de séquence). Les anciennes tables ne les
    /// possèdent pas ; dans ce cas le runtime garde le placement uniforme des
    /// clés pour rester rétrocompatible.
    #[serde(default)]
    pub color_times: Vec<u32>,
    #[serde(default)]
    pub alpha_times: Vec<u32>,
    #[serde(default)]
    pub scale_times: Vec<u32>,
}

fn one_u32() -> u32 {
    1
}

#[derive(Debug, Clone, Deserialize)]
pub struct M2RibbonEmitterData {
    #[serde(default)]
    pub ribbon_id: i32,
    #[serde(default)]
    pub bone: u32,
    #[serde(default)]
    pub texture_path: String,
    #[serde(default)]
    pub position: [f32; 3],
    #[serde(default)]
    pub color_keys: Vec<[f32; 3]>,
    #[serde(default)]
    pub alpha_keys: Vec<f32>,
    #[serde(default)]
    pub height_above: Vec<f32>,
    #[serde(default)]
    pub height_below: Vec<f32>,
    #[serde(default)]
    pub edges_per_second: f32,
    #[serde(default)]
    pub edge_lifetime: f32,
    #[serde(default)]
    pub color_times: Vec<u32>,
    #[serde(default)]
    pub alpha_times: Vec<u32>,
    #[serde(default)]
    pub blending_type: Option<u8>,
}

#[derive(Debug, Deserialize)]
pub struct M2ModelVfxData {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub particle_emitters: Vec<M2ParticleEmitterData>,
    #[serde(default)]
    pub ribbon_emitters: Vec<M2RibbonEmitterData>,
}

/// TSK-504 : provenance explicite du run d'extraction ayant produit la table
/// (`ascension`/`wotlk`/`custom`, cf. `wow_spell_vfx_table.py::_resolve_mpq`)
/// -- absente des tables générées avant ce champ, d'où `#[serde(default)]`.
#[derive(Debug, Default, Deserialize)]
pub struct SpellVfxTableManifest {
    #[serde(default)]
    pub schema_version: u32,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub data_dir: String,
    #[serde(default)]
    pub spell_count: usize,
    #[serde(default)]
    pub model_count: usize,
}

#[derive(Debug, Deserialize)]
pub struct SpellVfxFullTable {
    #[serde(default)]
    pub manifest: SpellVfxTableManifest,
    pub spells: HashMap<String, SpellVisualEntry>,
    pub models: HashMap<String, M2ModelVfxData>,
}

/// Charge `spell_vfx_full_table.json` depuis le chemin donné (36 Mo -- chargé
/// une fois au démarrage, pas embarqué dans le binaire via `include_str!`).
pub fn load_spell_vfx_table(path: &str) -> Result<SpellVfxFullTable, String> {
    let bytes = quest3d_plateforme::fs::read(path).map_err(|e| format!("lecture {path} : {e}"))?;
    let table: SpellVfxFullTable =
        serde_json::from_slice(&bytes).map_err(|e| format!("parsing JSON {path} : {e}"))?;
    // TSK-504 : la provenance est loggee au chargement pour qu'un catalogue
    // regenere par erreur depuis une source moins complete (fallback WotLK)
    // ne se glisse jamais silencieusement a la place d'un catalogue Ascension.
    let m = &table.manifest;
    bevy::log::info!(
        "SpellVfxCatalog: table chargee (source={}, data_dir={}, {} sorts, {} modeles, schema v{})",
        if m.source.is_empty() { "inconnue" } else { &m.source },
        m.data_dir,
        m.spell_count,
        m.model_count,
        m.schema_version,
    );
    Ok(table)
}

/// TSK-495 : un sous-maillage d'un `.m2` de sort (`backend/scripts/
/// wow_spell_vfx_geometry_patch.py`), même shape que la sortie de
/// `wow_m2.load_m2` côté Python -- porte la géométrie réelle (piliers/rayons/
/// lames texturés) qu'`hanabi_from_m2` seul ne peut pas produire (particules
/// et rubans uniquement).
#[derive(Debug, Deserialize)]
pub struct M2MeshSubmeshData {
    #[serde(default)]
    pub verts: Vec<[f32; 3]>,
    #[serde(default)]
    pub norms: Vec<[f32; 3]>,
    #[serde(default)]
    pub uvs: Vec<[f32; 2]>,
    #[serde(default)]
    pub tris: Vec<[u32; 3]>,
    #[serde(default)]
    pub tex: Option<String>,
    #[serde(default)]
    pub blend: Option<u8>,
    /// Raw M2Material flags; absent in legacy geometry tables.
    #[serde(default)]
    pub material_flags: Option<u16>,
    /// Défilement UV continu (u_speed, v_speed) extrait de `M2TextureAnimation`.
    #[serde(default)]
    pub uv_scroll: Option<[f32; 2]>,
}

#[derive(Debug, Deserialize)]
pub struct M2ModelGeometryData {
    #[serde(default)]
    pub submeshes: Vec<M2MeshSubmeshData>,
}

/// Charge `spell_vfx_geometry_table.json` (table séparée, cf. docstring de
/// `wow_spell_vfx_geometry_patch.py` -- non fusionnée dans
/// `spell_vfx_full_table.json` qui fait déjà ~48 Mo). Absent/invalide n'est
/// pas fatal : le fichier n'existe pas encore tant que le script backend n'a
/// pas tourné, et les VFX de sorts restent exploitables via particules/rubans
/// seuls dans ce cas.
pub fn load_spell_vfx_geometry_table(path: &str) -> Result<HashMap<String, M2ModelGeometryData>, String> {
    let bytes = quest3d_plateforme::fs::read(path).map_err(|e| format!("lecture {path} : {e}"))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("parsing JSON {path} : {e}"))
}

/// Conversion Z-up (WoW/M2) -> Y-up (Bevy), même convention que le reste du
/// module pour les positions d'émetteur : (x, y, z)_wow -> (x, z, -y)_bevy.
fn wow_to_bevy(v: [f32; 3]) -> Vec3 {
    Vec3::new(v[0], v[2], -v[1])
}

/// Construit un `Mesh` Bevy à partir d'un sous-maillage extrait par
/// `wow_spell_vfx_geometry_patch.py`. Les normales sont celles du `.m2`
/// (pas de recalcul par connectivité), nécessaire pour les submeshes non
/// unlit (cf. [`alpha_mode_for_blend`]).
pub fn build_mesh_from_submesh(sm: &M2MeshSubmeshData) -> Mesh {
    let positions: Vec<[f32; 3]> = sm.verts.iter().map(|v| wow_to_bevy(*v).to_array()).collect();
    let normals: Vec<[f32; 3]> = sm.norms.iter().map(|n| wow_to_bevy(*n).to_array()).collect();
    let indices: Vec<u32> = sm.tris.iter().flat_map(|t| t.iter().copied()).collect();

    let mut mesh = bevy::render::mesh::Mesh::new(
        bevy::render::mesh::PrimitiveTopology::TriangleList,
        bevy::asset::RenderAssetUsages::default(),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    if !normals.is_empty() {
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    }
    if !sm.uvs.is_empty() {
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, sm.uvs.clone());
    }
    mesh.insert_indices(bevy::render::mesh::Indices::U32(indices));
    mesh
}

/// Traduit un `blend` brut `M2Material` (0=Opaque, 1=AlphaTesting,
/// 2=AlphaBlend, 3=Additive, 4=AddAlpha, 5=Modulate, 6=Modulate2x) en
/// `AlphaMode` Bevy et repli d’éclairage pour les anciens catalogues sans flags.
/// Les modes Additive/AddAlpha et Modulate/Modulate2x restent regroupés :
/// leur distinction exacte nécessite un matériau dédié.
fn alpha_mode_for_blend(blend: Option<u8>) -> (bevy::prelude::AlphaMode, bool) {
    use bevy::prelude::AlphaMode;
    match blend.unwrap_or(0) {
        1 => (AlphaMode::Mask(0.5), false),
        2 => (AlphaMode::Blend, false),
        3 | 4 => (AlphaMode::Add, true),
        // EGxBlend 5/6 multiply; 2x remains an approximation until the dedicated material.
        5 | 6 => (AlphaMode::Multiply, true),
        _ => (AlphaMode::Opaque, false),
    }
}

/// Construit le `StandardMaterial` d'un sous-maillage de VFX de sort.
/// `texture` est `None` quand la texture n'a pas été convertie sur disque
/// (cf. `resolve_texture`) -- le matériau reste alors blanc (mieux visible
/// qu'invisible, plutôt qu'un repli sur un masque rond hors de propos pour
/// une géométrie).
pub fn build_mesh_material(sm: &M2MeshSubmeshData, texture: Option<Handle<Image>>) -> StandardMaterial {
    let (alpha_mode, legacy_unlit) = alpha_mode_for_blend(sm.blend);
    let unlit = sm.material_flags.map_or(legacy_unlit, |flags| flags & 0x01 != 0);
    let two_sided = sm.material_flags.is_none_or(|flags| flags & 0x04 != 0);
    let disable_depth = sm.material_flags.is_some_and(|flags| flags & 0x10 != 0);
    let depth_bias = match alpha_mode {
        bevy::prelude::AlphaMode::Add | bevy::prelude::AlphaMode::Blend | bevy::prelude::AlphaMode::Multiply => {
            if disable_depth { 2.0 } else { 1.0 }
        }
        _ => if disable_depth { 1.0 } else { 0.0 },
    };
    StandardMaterial {
        base_color: Color::WHITE,
        base_color_texture: texture,
        perceptual_roughness: 0.85,
        reflectance: 0.15,
        // Legacy tables keep their unculled fallback; exported flags are authoritative.
        cull_mode: if two_sided { None } else { Some(bevy::render::render_resource::Face::Back) },
        double_sided: sm.material_flags.is_some() && two_sided,
        fog_enabled: sm.material_flags.is_none_or(|flags| flags & 0x02 == 0),
        alpha_mode,
        unlit,
        depth_bias,
        ..default()
    }
}

fn first_or(values: &[f32], default: f32) -> f32 {
    values.first().copied().unwrap_or(default)
}

/// TSK-1313 : taille maximale d'une particule d'effet de sort (metres). Le flash de
/// `Xplosion_twilight_impact` (impact de Tir des arcanes) monte a 9 m ; joue en boucle sur chaque cible,
/// il couvrait l'ecran du chasseur.
pub const TAILLE_MAX_DE_PARTICULE: f32 = 4.0;
/// TSK-1313 : duree d'emission d'un emetteur joue une fois (incantation, impact), en secondes. La piste
/// d'emission du M2 est lue sans ses temps : on emet son debit moyen pendant ce temps, puis plus rien
/// (avant : son premier debit, sans fin, toute la vie de l'instance, soit 300 particules/s pendant 3 s
/// pour la fumee de l'impact de Tir des arcanes).
pub const FENETRE_D_EMISSION_PONCTUELLE_S: f32 = 0.5;
/// TSK-1313 : plafond de particules d'un emetteur joue une fois.
pub const PARTICULES_MAX_PONCTUELLES: f32 = 64.0;

/// TSK-1313 : taille d'une cle d'echelle de particule, bornee a [0, TAILLE_MAX_DE_PARTICULE].
pub fn taille_de_particule(s: f32) -> f32 {
    s.clamp(0.0, TAILLE_MAX_DE_PARTICULE)
}

/// TSK-1313 : nombre de particules qu'un emetteur emet quand son modele est joue une fois : debit moyen de
/// sa piste (les cles a 0 des rafales comptent), pendant [`FENETRE_D_EMISSION_PONCTUELLE_S`], borne a
/// [`PARTICULES_MAX_PONCTUELLES`] et a au moins une particule.
pub fn particules_d_une_lecture(em: &M2ParticleEmitterData) -> f32 {
    let moyen = if em.emission_rate.is_empty() {
        20.0
    } else {
        em.emission_rate.iter().map(|r| r.max(0.0)).sum::<f32>() / em.emission_rate.len() as f32
    };
    (moyen * FENETRE_D_EMISSION_PONCTUELLE_S).round().clamp(1.0, PARTICULES_MAX_PONCTUELLES)
}

/// TSK-1313 : reglage du generateur d'une couche jouee une fois : `n` particules reparties sur
/// [`FENETRE_D_EMISSION_PONCTUELLE_S`], un seul cycle.
pub fn emission_ponctuelle(n: f32) -> SpawnerSettings {
    SpawnerSettings::new(n.into(), FENETRE_D_EMISSION_PONCTUELLE_S.into(), FENETRE_D_EMISSION_PONCTUELLE_S.into(), 1)
}

/// Convertit le temps natif d'une clé en paramètre de gradient. Les exports
/// historiques ne portaient pas les timestamps ; le repli uniforme conserve
/// leur rendu existant. Si les timestamps sont présents mais sur une plage
/// constante, on retombe également sur un espacement uniforme plutôt que de
/// produire un gradient dégénéré.
fn key_time(index: usize, key_count: usize, times: &[u32]) -> f32 {
    if key_count <= 1 {
        return 0.0;
    }
    if times.len() == key_count {
        let first = times[0];
        let last = *times.last().unwrap_or(&first);
        if last > first {
            return (times[index].saturating_sub(first)) as f32 / (last - first) as f32;
        }
    }
    index as f32 / (key_count - 1) as f32
}

/// Nom de fichier PNG déterministe pour un `texture_path` M2 -- doit rester
/// en phase avec `texture_png_filename` de
/// `backend/scripts/wow_spell_textures.py` (TSK-450) : minuscules, `\` -> `/`,
/// extension `.blp` retirée, puis `/` -> `__`.
pub fn texture_png_filename(texture_path: &str) -> String {
    let mut p = texture_path.replace('\\', "/").to_lowercase();
    if let Some(stripped) = p.strip_suffix(".blp") {
        p = stripped.to_string();
    }
    format!("{}.png", p.replace('/', "__"))
}

/// Construit un `EffectAsset` bevy_hanabi à partir d'un émetteur de
/// particules d'un modèle `.m2`. Retourne `None` si l'émetteur est
/// inexploitable (aucun cas connu actuellement, gardé en `Option` pour
/// homogénéité avec `build_ribbon_effect_asset`).
/// TSK-724 : le client HD a rebranche la Colere du druide (rangs 1 a 9) sur le
/// visuel moderne 23525 (missile de rubans, zero maillage). Le client d'origine
/// et le jeu `ascension` utilisent le visuel 3860 (`wrath_missile.m2`, la boule
/// jaune), que portent les autres sorts « Colere » : on lit l'entree du sort
/// 9739 pour ces rangs. Derogation voulue par l'utilisateur (2026-09-29).
pub fn visuel_d_origine(spell_id: &str) -> &str {
    match spell_id {
        "5176" | "5177" | "5178" | "5179" | "5180" | "6780" | "8905" | "9912" | "26984" | "26985"
        | "48459" | "48461" => "9739",
        autre => autre,
    }
}

pub fn build_particle_effect_asset(em: &M2ParticleEmitterData, name: &str) -> Option<EffectAsset> {
    let writer = ExprWriter::new();

    let pos = Vec3::new(em.position[0], em.position[2], -em.position[1]);
    // Conversion Z-up (WoW/M2, cf. WoWee m2_renderer_particles.cpp : direction
    // de base dir(0,0,1)) -> Y-up (Bevy) : (x, y, z)_wow -> (x, z, -y)_bevy,
    // même convention que le reste du projet pour les modèles M2 (rotation
    // MDDF/MODF, wowdev wiki ADT).
    let radius = first_or(&em.emission_area_length, 0.3).max(first_or(&em.emission_area_width, 0.3));
    let speed = first_or(&em.emission_speed, 1.0);
    let speed_var = first_or(&em.speed_variation, 0.0);
    let gravity = first_or(&em.gravity, 0.0);
    let lifetime = first_or(&em.lifespan, 1.0).max(0.05);
    let rate = first_or(&em.emission_rate, 20.0).max(1.0);

    let init_pos: BoxedModifier = match em.emitter_type {
        1 => Box::new(SetPositionCircleModifier {
            center: writer.lit(pos).expr(),
            // M2 particle planes are authored in the local XY plane; after
            // the WoW Z-up -> Bevy Y-up conversion their normal is +Y.
            axis: writer.lit(Vec3::Y).expr(),
            radius: writer.lit(radius.max(0.01)).expr(),
            dimension: ShapeDimension::Volume,
        }),
        2 => Box::new(SetPositionSphereModifier {
            center: writer.lit(pos).expr(),
            radius: writer.lit(radius.max(0.01)).expr(),
            dimension: ShapeDimension::Volume,
        }),
        _ => Box::new(SetPositionSphereModifier {
            // Type 3 (spline, marginal -- 61/17060 émetteurs observés, cf.
            // audit TSK-449) reste un volume de repli tant que les points de
            // contrôle de la spline ne sont pas exportés.
            center: writer.lit(pos).expr(),
            radius: writer.lit((radius * 0.3).max(0.01)).expr(),
            dimension: ShapeDimension::Volume,
        }),
    };

    // Vélocité : direction de base +Z du M2 (+Y ici). TSK-1191 : comme le client (WoWee
    // `m2_renderer_particles`), la direction s'ecarte de U(-1,1) x angle horizontal sur X et Y du
    // M2 et de U(-1,1) x angle vertical sur Z, puis est normalisee. Une table sans angles garde
    // l'ancien etalement de ±0,5.
    let base_speed = writer.lit(speed - speed_var * 0.5).uniform(writer.lit(speed + speed_var * 0.5));
    let vel = if em.vertical_range.is_empty() && em.horizontal_range.is_empty() {
        let spread = writer.lit(-0.5).uniform(writer.lit(0.5));
        spread.clone().vec3(base_speed, spread).expr()
    } else {
        let (v, hz) = (first_or(&em.vertical_range, 0.0), first_or(&em.horizontal_range, 0.0));
        let u = || writer.lit(-1.0).uniform(writer.lit(1.0));
        let dir = (u() * writer.lit(hz)).vec3(writer.lit(1.0) + u() * writer.lit(v), u() * writer.lit(-hz)).normalized();
        (dir * base_speed).expr()
    };
    let init_vel = SetAttributeModifier::new(Attribute::VELOCITY, vel);

    let init_age = SetAttributeModifier::new(Attribute::AGE, writer.lit(0.).expr());
    let init_lifetime = SetAttributeModifier::new(Attribute::LIFETIME, writer.lit(lifetime).expr());

    let update_accel = AccelModifier::new(writer.lit(Vec3::new(0.0, -gravity, 0.0)).expr());

    let mut gradient_color = bevy_hanabi::Gradient::new();
    let n_keys = em.color_keys.len().max(em.alpha_keys.len()).max(1);
    for i in 0..n_keys {
        let t = if i < em.color_keys.len() {
            key_time(i, em.color_keys.len(), &em.color_times)
        } else if i < em.alpha_keys.len() {
            key_time(i, em.alpha_keys.len(), &em.alpha_times)
        } else {
            key_time(i, n_keys, &[])
        };
        let rgb = em.color_keys.get(i).or_else(|| em.color_keys.last()).copied().unwrap_or([1.0, 1.0, 1.0]);
        let a = em.alpha_keys.get(i).or_else(|| em.alpha_keys.last()).copied().unwrap_or(1.0);
        // Les valeurs M2 sont déjà normalisées en sRGB [0,1]. Le précédent
        // facteur x2 blanchissait les effets et masquait les différences de
        // matériau ; l'intensité additive appartient au mode de blend, pas
        // aux données de couleur de la piste.
        gradient_color.add_key(t, Vec4::new(rgb[0], rgb[1], rgb[2], a));
    }

    let mut gradient_size = bevy_hanabi::Gradient::new();
    let n_size_keys = em.scale_keys.len().max(1);
    for i in 0..n_size_keys {
        let t = key_time(i, n_size_keys, &em.scale_times);
        let s = taille_de_particule(em.scale_keys.get(i).copied().unwrap_or(0.3));
        gradient_size.add_key(t, Vec3::splat(s));
    }

    let alpha_mode = match em.blending_type {
        0 => bevy_hanabi::AlphaMode::Opaque,
        1 => {
            // Alpha-key M2 : conserver une silhouette nette et éviter les
            // franges transparentes autour des textures découpées.
            bevy_hanabi::AlphaMode::Mask(writer.lit(0.5).expr())
        }
        2 => bevy_hanabi::AlphaMode::Blend,
        3 | 4 => bevy_hanabi::AlphaMode::Add,
        5 | 6 => bevy_hanabi::AlphaMode::Multiply,
        _ => bevy_hanabi::AlphaMode::Blend,
    };

    let sprite_grid_size = UVec2::new(em.texture_cols.clamp(1, 256), em.texture_rows.clamp(1, 256));
    let frames = sprite_grid_size.x * sprite_grid_size.y;
    // One atlas cycle over particle life until source sequence timestamps are exported.
    let sprite_index = writer.attr(Attribute::AGE).div(writer.attr(Attribute::LIFETIME))
        .mul(writer.lit(frames as f32)).cast(ScalarType::Int).rem(writer.lit(frames as i32)).expr();
    let update_sprite = SetAttributeModifier::new(Attribute::SPRITE_INDEX, sprite_index);
    let init_sprite = SetAttributeModifier::new(Attribute::SPRITE_INDEX, writer.lit(0i32).expr());
    let round_mask_slot = 0u32; // hanabi 0.20 : index du slot dans le module (TSK-1014)
    let mut module = writer.finish();
    module.add_texture_slot(crate::hanabi_effects::ROUND_MASK_SLOT, bevy_hanabi::SlotDimension::D2);

    Some(
        EffectAsset::new(capacity_for(rate, lifetime), SpawnerSettings::rate(rate.into()), module)
            .with_name(name)
            .with_alpha_mode(alpha_mode)
            .add_modifier(ModifierContext::Init, init_pos)
            .init(init_vel)
            .init(init_age)
            .init(init_lifetime)
            .init(init_sprite)
            .update(update_accel)
            .update(update_sprite)
            .render(FlipbookModifier { sprite_grid_size })
            .render(OrientModifier::new(OrientMode::FaceCameraPosition))
            .render(ColorOverLifetimeModifier::new(gradient_color))
            .render(ParticleTextureModifier {
                texture_slot: round_mask_slot,
                sample_mapping: if em.texture_path.is_empty() { ImageSampleMapping::ModulateOpacityFromR } else { ImageSampleMapping::Modulate },
            })
            .render(SizeOverLifetimeModifier { gradient: gradient_size, screen_space_size: false }),
    )
}

/// Construit un `EffectAsset` bevy_hanabi rendant un `M2RibbonEmitter` comme
/// un ruban natif Hanabi (`Attribute::RIBBON_ID`, cf. doc de module et
/// `bevy_hanabi::examples::ribbon`). Retourne `None` si le ruban n'a pas de
/// géométrie exploitable (largeur nulle des deux côtés).
pub fn build_ribbon_effect_asset(rib: &M2RibbonEmitterData, name: &str) -> Option<EffectAsset> {
    let half_width = first_or(&rib.height_above, 0.1) + first_or(&rib.height_below, 0.1);
    if half_width <= 0.0 {
        return None;
    }

    let writer = ExprWriter::new();
    let base_pos = Vec3::new(rib.position[0], rib.position[2], -rib.position[1]);

    let edges_per_second = if rib.edges_per_second > 0.0 { rib.edges_per_second } else { 15.0 };
    let edge_lifetime = if rib.edge_lifetime > 0.0 { rib.edge_lifetime } else { 0.5 };

    // Le ruban est simulé en espace global : la couche est déplacée par
    // `VfxBoneAttachment` avec l'os M2, tandis que les arêtes déjà émises
    // restent dans le monde. La trajectoire observée provient ainsi du
    // mouvement réel de l'attache, sans oscillation sinusoïdale inventée.
    let head_pos = writer.lit(base_pos);

    let init_position = SetAttributeModifier { attribute: Attribute::POSITION, value: head_pos.expr() };
    let init_age = SetAttributeModifier { attribute: Attribute::AGE, value: writer.lit(0.0).expr() };
    let init_lifetime =
        SetAttributeModifier { attribute: Attribute::LIFETIME, value: writer.lit(edge_lifetime).expr() };
    let init_size = SetAttributeModifier { attribute: Attribute::SIZE, value: writer.lit(half_width).expr() };
    let init_ribbon_id = SetAttributeModifier { attribute: Attribute::RIBBON_ID, value: writer.lit(0u32).expr() };

    let mut gradient_color = bevy_hanabi::Gradient::new();
    let n_keys = rib.color_keys.len().max(rib.alpha_keys.len()).max(1);
    for i in 0..n_keys {
        let t = if i < rib.color_keys.len() {
            key_time(i, rib.color_keys.len(), &rib.color_times)
        } else if i < rib.alpha_keys.len() {
            key_time(i, rib.alpha_keys.len(), &rib.alpha_times)
        } else {
            key_time(i, n_keys, &[])
        };
        let rgb = rib.color_keys.get(i).or_else(|| rib.color_keys.last()).copied().unwrap_or([1.0, 1.0, 1.0]);
        let a = rib.alpha_keys.get(i).or_else(|| rib.alpha_keys.last()).copied().unwrap_or(1.0);
        gradient_color.add_key(t, Vec4::new(rgb[0], rgb[1], rgb[2], a));
    }

    let alpha_mode = match rib.blending_type.unwrap_or(2) {
        0 => bevy_hanabi::AlphaMode::Opaque,
        1 => bevy_hanabi::AlphaMode::Mask(writer.lit(0.5).expr()),
        2 => bevy_hanabi::AlphaMode::Blend,
        3 | 4 => bevy_hanabi::AlphaMode::Add,
        5 | 6 => bevy_hanabi::AlphaMode::Multiply,
        _ => bevy_hanabi::AlphaMode::Blend,
    };

    let round_mask_slot = 0u32; // hanabi 0.20 : index du slot dans le module (TSK-1014)
    let mut module = writer.finish();
    module.add_texture_slot(crate::hanabi_effects::ROUND_MASK_SLOT, bevy_hanabi::SlotDimension::D2);

    let capacity = ((edges_per_second * edge_lifetime).ceil() as u32 + 4).max(8);

    Some(
        EffectAsset::new(capacity, SpawnerSettings::rate(edges_per_second.into()), module)
            .with_name(name)
            .with_alpha_mode(alpha_mode)
            .with_motion_integration(MotionIntegration::None)
            .with_simulation_space(SimulationSpace::Global)
            .init(init_position)
            .init(init_age)
            .init(init_lifetime)
            .init(init_size)
            .init(init_ribbon_id)
            .render(ColorOverLifetimeModifier::new(gradient_color))
            .render(ParticleTextureModifier {
                texture_slot: round_mask_slot,
                sample_mapping: if rib.texture_path.is_empty() { ImageSampleMapping::ModulateOpacityFromR } else { ImageSampleMapping::Modulate },
            }),
    )
}

/// Une couche GPU instanciable d'un modèle `.m2` (un émetteur de particules
/// ou un ruban) -- composition multi-couches TSK-451.
#[derive(Clone)]
pub struct VfxLayer {
    pub effect: Handle<EffectAsset>,
    /// Texture réelle (TSK-450), quand convertie sur disque -- sinon
    /// l'appelant doit replier sur `HanabiVfxAssets::round_mask()`.
    pub texture: Option<Handle<Image>>,
    /// Index d'os M2 de l'émetteur. Les modèles sans hiérarchie exportée
    /// restent attachés à la racine du sort.
    pub bone: u32,
    /// TSK-1313 : particules a emettre quand le modele est joue une fois (incantation, impact), cf.
    /// [`particules_d_une_lecture`] ; `None` pour un ruban (il suit son os, sans rafale).
    pub rafale: Option<f32>,
}

/// Sous-maillage GPU avec texture, flags et éventuelle animation UV (TSK-505).
#[derive(Clone)]
pub struct VfxMeshPart {
    /// TSK-1094 : modele `.m2` d'origine, pour que le client remplace la geometrie figee par le
    /// modele anime.
    pub modele: String,
    pub mesh: Handle<Mesh>,
    pub material: Handle<StandardMaterial>,
    pub uv_scroll: Option<[f32; 2]>,
    pub base_uvs: Vec<[f32; 2]>,
}

/// Ressource GPU : la liste des `VfxLayer` (particules + rubans) et des `VfxMeshPart` par modèle
/// `.m2` référencé par au moins un sort, construite une fois au chargement de
/// la table (pas au démarrage de l'app -- la table est volumineuse et son
/// chemin dépend de l'environnement, cf. `SpellVfxCatalog::load`).
#[derive(Resource, Default)]
pub struct SpellVfxCatalog {
    pub table: Option<SpellVfxFullTable>,
    pub model_layers: HashMap<String, Vec<VfxLayer>>,
    /// TSK-495/505 : sous-maillages (mesh, matériau, animation UV) par modèle `.m2`.
    pub model_meshes: HashMap<String, Vec<VfxMeshPart>>,
}

// Chemin (relatif à la racine du process) de l'archive unique produite par
// `backend/scripts/wow_spell_textures.py`/`wow_spell_vfx_geometry_patch.py`
// (TSK-497), qui regroupe l'ensemble des PNG de `assets/textures/vfx/` --
// montée en mémoire en un seul `quest3d_plateforme::fs::read` au lieu d'un
// `asset_server.load()` par fichier (jusqu'à ~3200 textures, cause du crash
// "Too many open files"/EMFILE constaté au démarrage). Même principe que le
// montage en mémoire des MPQ ailleurs dans le client (`quest3d_mpq::MpqSet`,
// cf. `m2_loader.rs`/`wmo_loader.rs` : un seul descripteur ouvert, textures
// décodées depuis des `Vec<u8>` en mémoire).


/// Parse l'archive `[u32 name_len LE][name][u32 data_len LE][data]*` produite
/// par `pack_texture_directory` (Python) en une seule passe.
fn load_vfx_texture_pack(path: &str) -> HashMap<String, Vec<u8>> {
    let bytes = match quest3d_plateforme::fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            bevy::log::warn!(
                "SpellVfxCatalog: archive de textures VFX introuvable ({path}: {e}) -- \
                 les couches GPU resteront limitees au masque rond generique. \
                 Lancer 'python3 backend/scripts/wow_spell_textures.py' (TSK-450/497)."
            );
            return HashMap::new();
        }
    };
    parse_vfx_texture_pack(&bytes).unwrap_or_else(|e| {
        bevy::log::warn!("Invalid VFX pack {path}: {e}");
        HashMap::new()
    })
}

pub(crate) fn parse_vfx_texture_pack(bytes: &[u8]) -> Result<HashMap<String, Vec<u8>>, String> {
    fn chunk<'a>(bytes: &mut &'a [u8]) -> Result<&'a [u8], String> {
        if bytes.len() < 4 { return Err("truncated pack length".into()); }
        let len = u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
        *bytes = &bytes[4..];
        if len > bytes.len() { return Err("truncated pack entry".into()); }
        let (head, tail) = bytes.split_at(len);
        *bytes = tail;
        Ok(head)
    }
    let mut remaining = bytes;
    let mut textures = HashMap::new();
    while !remaining.is_empty() {
        let name = std::str::from_utf8(chunk(&mut remaining)?).map_err(|e| e.to_string())?.to_owned();
        let data = chunk(&mut remaining)?;
        if name.is_empty() || !data.starts_with(b"\x89PNG\r\n\x1a\n") || textures.contains_key(&name) {
            return Err(format!("invalid/duplicate PNG entry: {name}"));
        }
        textures.insert(name, data.to_vec());
    }
    Ok(textures)
}

/// Résultat intermédiaire de [`build_spell_vfx_catalog_data`] : tout ce que
/// le chargement du catalogue peut calculer SANS toucher aux `Assets<T>`
/// (parsing JSON, décodage PNG, construction des `Mesh`/`StandardMaterial`/
/// `EffectAsset` en mémoire) -- `Send`, donc calculable sur un thread de
/// fond via `AsyncComputeTaskPool` (cf. `spell_visual::load_spell_vfx_catalog_system`)
/// pour ne plus bloquer la boucle de rendu au démarrage (~15s de gel constatés
/// avant ce découpage : JSON 48/305 Mo + décodage de ~3300 PNG).
/// [`SpellVfxCatalog::from_data`] termine le travail sur le thread principal
/// en insérant les données décodées dans les `Assets<T>` (opération rapide,
/// pas de parsing/décodage).
#[derive(Default)]
#[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
pub struct SpellVfxCatalogData {
    table: Option<SpellVfxFullTable>,
    /// Textures PNG décodées en RGBA brut, indexées par nom de fichier --
    /// seules celles réellement référencées par une couche/un sous-maillage
    /// exploitable sont décodées.
    decoded_textures: HashMap<String, (u32, u32, Vec<u8>)>,
    model_layer_specs: HashMap<String, Vec<(EffectAsset, Option<String>, u32, Option<f32>)>>,
    model_mesh_specs: HashMap<String, Vec<(Mesh, StandardMaterial, Option<String>, Option<[f32; 2]>, Vec<[f32; 2]>)>>,
}

/// TSK-570 : décode en parallèle toutes les textures que la table référence.
///
/// Le décodage se faisait à la demande dans la boucle de construction, donc
/// séquentiellement : 11,7s des 17,1s de chargement du profil `ascension`, sur
/// un seul cœur, alors que ces ~3800 PNG sont indépendants. La boucle est
/// laissée telle quelle et [`resolve_texture_spec`] reste son repli — il trouve
/// désormais l'image déjà décodée et se contente de la reconnaître.
fn predecode_referenced_textures(
    table: &SpellVfxFullTable,
    textures: &HashMap<String, Vec<u8>>,
) -> HashMap<String, (u32, u32, Vec<u8>)> {
    let mut wanted: Vec<String> = table.models.values()
        .flat_map(|m| m.particle_emitters.iter().map(|e| &e.texture_path)
            .chain(m.ribbon_emitters.iter().map(|e| &e.texture_path)))
        .filter(|path| !path.is_empty())
        .map(|path| texture_png_filename(path))
        .collect();
    wanted.sort();
    wanted.dedup();
    wanted.retain(|filename| textures.contains_key(filename));

    // `get_or_init` plutôt que `get` : cette fonction sert aussi hors application
    // Bevy (tests, outils), où aucun pool n'a été installé.
    let pool = bevy::tasks::ComputeTaskPool::get_or_init(bevy::tasks::TaskPool::default);
    pool.scope(|scope| {
        for filename in &wanted {
            scope.spawn(async move {
                let image = image::load_from_memory(textures.get(filename)?).ok()?;
                let rgba = image.to_rgba8();
                let (width, height) = rgba.dimensions();
                Some((filename.clone(), (width, height, rgba.into_raw())))
            });
        }
    }).into_iter().flatten().collect()
}

/// Décode (si besoin) la texture référencée par `texture_path` et retourne
/// son nom de fichier -- clé dans `decoded_textures`, à résoudre en
/// `Handle<Image>` plus tard par [`SpellVfxCatalog::from_data`].
fn resolve_texture_spec(
    texture_path: &str,
    textures: &HashMap<String, Vec<u8>>,
    decoded_textures: &mut HashMap<String, (u32, u32, Vec<u8>)>,
) -> Option<String> {
    if texture_path.is_empty() {
        return None;
    }
    let filename = texture_png_filename(texture_path);
    if decoded_textures.contains_key(&filename) {
        return Some(filename);
    }
    let png_bytes = textures.get(&filename)?;
    let dynamic_image = image::load_from_memory(png_bytes).ok()?;
    let rgba = dynamic_image.to_rgba8();
    let (width, height) = rgba.dimensions();
    decoded_textures.insert(filename.clone(), (width, height, rgba.into_raw()));
    Some(filename)
}

/// Calcule tout le contenu du catalogue VFX de sorts sans toucher aux
/// `Assets<T>` -- voir [`SpellVfxCatalogData`].
pub fn build_spell_vfx_catalog_data(path: &str, geometry_path: &str) -> SpellVfxCatalogData {
    let table = match load_spell_vfx_table(path) {
        Ok(t) => t,
        Err(e) => {
            bevy::log::warn!("SpellVfxCatalog: {e}");
            return SpellVfxCatalogData {
                table: None,
                decoded_textures: HashMap::new(),
                model_layer_specs: HashMap::new(),
                model_mesh_specs: HashMap::new(),
            };
        }
    };

    let pack_path = quest3d_plateforme::env::var("VFX_TEXTURES_PACK").unwrap_or_else(|_| {
        std::path::Path::new(path).parent().unwrap_or(std::path::Path::new("assets/vfx"))
            .join("vfx_textures.pak").to_string_lossy().into_owned()
    });
    let textures = load_vfx_texture_pack(&pack_path);
    build_spell_vfx_catalog_from_parts(table, load_spell_vfx_geometry_table(geometry_path), textures)
}

pub(crate) fn build_spell_vfx_catalog_from_parts(
    table: SpellVfxFullTable,
    geometry: Result<HashMap<String, M2ModelGeometryData>, String>,
    textures: HashMap<String, Vec<u8>>,
) -> SpellVfxCatalogData {
    let mut decoded_textures = predecode_referenced_textures(&table, &textures);
    #[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
    let mut model_layer_specs: HashMap<String, Vec<(EffectAsset, Option<String>, u32, Option<f32>)>> = HashMap::new();
    for (path, model) in &table.models {
        let mut layers = Vec::new();
        for (i, em) in model.particle_emitters.iter().enumerate() {
            let name = format!("{path}#p{i}");
            let texture = resolve_texture_spec(&em.texture_path, &textures, &mut decoded_textures);
            let mut emitter = em.clone();
            if texture.is_none() { emitter.texture_path.clear(); emitter.texture_rows = 1; emitter.texture_cols = 1; }
            if let Some(asset) = build_particle_effect_asset(&emitter, &name) { layers.push((asset, texture, em.bone, Some(particules_d_une_lecture(em)))); }
        }
        for (i, rib) in model.ribbon_emitters.iter().enumerate() {
            let name = format!("{path}#r{i}");
            let texture = resolve_texture_spec(&rib.texture_path, &textures, &mut decoded_textures);
            let mut ribbon = rib.clone();
            if texture.is_none() { ribbon.texture_path.clear(); }
            if let Some(asset) = build_ribbon_effect_asset(&ribbon, &name) { layers.push((asset, texture, rib.bone, None)); }
        }
        if !layers.is_empty() {
            model_layer_specs.insert(path.clone(), layers);
        }
    }

    // TSK-495 : geometrie de maillage (piliers/rayons/lames), table separee
    // produite par wow_spell_vfx_geometry_patch.py -- absente tant que ce
    // script n'a pas tourne, pas fatal (repli particules/rubans seuls).
    #[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
    let mut model_mesh_specs: HashMap<String, Vec<(Mesh, StandardMaterial, Option<String>, Option<[f32; 2]>, Vec<[f32; 2]>)>> = HashMap::new();
    match geometry {
        Ok(geometry) => {
            for (path, model) in &geometry {
                let mut parts = Vec::new();
                for sm in &model.submeshes {
                    if sm.verts.is_empty() || sm.tris.is_empty() {
                        continue;
                    }
                    let texture = sm.tex.as_deref().and_then(|t| resolve_texture_spec(t, &textures, &mut decoded_textures));
                    parts.push((
                        build_mesh_from_submesh(sm),
                        build_mesh_material(sm, None),
                        texture,
                        sm.uv_scroll,
                        sm.uvs.clone(),
                    ));
                }
                if !parts.is_empty() {
                    model_mesh_specs.insert(path.clone(), parts);
                }
            }
        }
        Err(e) => {
            bevy::log::warn!(
                "SpellVfxCatalog: geometrie de maillage indisponible ({e}) -- \
                 les VFX de sorts resteront limites aux particules/rubans. \
                 Lancer 'python3 backend/scripts/wow_spell_vfx_geometry_patch.py' (TSK-495)."
            );
        }
    }

    SpellVfxCatalogData { table: Some(table), decoded_textures, model_layer_specs, model_mesh_specs }
}

impl SpellVfxCatalog {
    /// Termine le chargement calculé par [`build_spell_vfx_catalog_data`] en
    /// insérant les données décodées dans les `Assets<T>` du monde --
    /// opération rapide (pas de parsing/décodage), donc adaptée à un système
    /// s'exécutant sur le thread principal.
    pub fn from_data(
        data: SpellVfxCatalogData,
        effects: &mut Assets<EffectAsset>,
        images: &mut Assets<Image>,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
    ) -> Self {
        let Some(table) = data.table else {
            return Self::default();
        };

        let mut image_handles: HashMap<String, Handle<Image>> = HashMap::new();
        for (filename, (width, height, rgba)) in data.decoded_textures {
            let bevy_image = Image::new(
                Extent3d { width, height, depth_or_array_layers: 1 },
                TextureDimension::D2,
                rgba,
                TextureFormat::Rgba8UnormSrgb,
                bevy::asset::RenderAssetUsages::default(),
            );
            image_handles.insert(filename, images.add(bevy_image));
        }

        let mut model_layers: HashMap<String, Vec<VfxLayer>> = HashMap::new();
        let mut n_layers = 0usize;
        for (path, specs) in data.model_layer_specs {
            let layers: Vec<VfxLayer> = specs
                .into_iter()
                .map(|(asset, texture_name, bone, rafale)| VfxLayer {
                    effect: effects.add(asset),
                    texture: texture_name.and_then(|n| image_handles.get(&n).cloned()),
                    bone,
                    rafale,
                })
                .collect();
            n_layers += layers.len();
            model_layers.insert(path, layers);
        }

        let mut model_meshes: HashMap<String, Vec<VfxMeshPart>> = HashMap::new();
        let mut n_parts = 0usize;
        for (path, specs) in data.model_mesh_specs {
            let parts: Vec<VfxMeshPart> = specs
                .into_iter()
                .map(|(mesh, mut material, texture_name, uv_scroll, base_uvs)| {
                    material.base_color_texture = texture_name.and_then(|n| image_handles.get(&n).cloned());
                    VfxMeshPart {
                        modele: path.clone(),
                        mesh: meshes.add(mesh),
                        material: materials.add(material),
                        uv_scroll,
                        base_uvs,
                    }
                })
                .collect();
            n_parts += parts.len();
            model_meshes.insert(path, parts);
        }

        bevy::log::info!(
            "SpellVfxCatalog: {} sorts, {} modeles, {} modeles avec couches GPU ({} couches), \
             {} modeles avec maillage ({} sous-maillages)",
            table.spells.len(),
            table.models.len(),
            model_layers.len(),
            n_layers,
            model_meshes.len(),
            n_parts,
        );

        Self { table: Some(table), model_layers, model_meshes }
    }

    /// Chargement synchrone (bloquant) du catalogue -- réservé aux outils de
    /// développement (`src/bin/vfx_preview.rs`) où le blocage au démarrage
    /// n'est pas gênant. Le jeu réel utilise le chargement asynchrone
    /// (`spell_visual::load_spell_vfx_catalog_system`) pour ne pas geler la
    /// boucle de rendu (cf. [`SpellVfxCatalogData`]).
    pub fn load(
        path: &str,
        effects: &mut Assets<EffectAsset>,
        images: &mut Assets<Image>,
        geometry_path: &str,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
    ) -> Self {
        let data = build_spell_vfx_catalog_data(path, geometry_path);
        Self::from_data(data, effects, images, meshes, materials)
    }

    /// Modèles `.m2` résolus pour un sort, selon la phase demandée (`phase`
    /// détermine l'ordre de préférence cast/impact/precast).
    ///
    /// TSK-502 (fix) : avant ce paramètre, la préférence était TOUJOURS
    /// cast > impact > precast, y compris quand l'appelant demandait le VFX
    /// À L'IMPACT (position de la cible). Beaucoup de sorts ont un modèle
    /// "cast" générique partagé (ex. `Spells\Magic_Cast_Hand.m2`, une simple
    /// lueur aux mains, utilisée par des dizaines de sorts) ET un modèle
    /// "impact" spécifique bien plus caractéristique (ex.
    /// `spells\moonfire_impact_base.m2` pour Éclat lunaire, avec ses
    /// textures "lunar dark" propres). Résultat : le VFX joué SUR LA CIBLE
    /// était le générique "mains qui brillent" du lanceur au lieu du visuel
    /// d'impact réel du sort -- cf. audit VFX Éclat lunaire.
    ///
    /// TSK-504 (fix) : un kit peut combiner plusieurs effets simultanés
    /// (ex. LeftHandEffect + RightHandEffect) -- tous les chemins exploitables
    /// de la phase sont désormais renvoyés, plus seulement le premier.
    pub fn model_paths_for_spell(&self, spell_id: &str, phase: VfxPhase) -> Vec<&str> {
        let Some(table) = self.table.as_ref() else { return Vec::new() };
        let spell_id = visuel_d_origine(spell_id);
        let Some(entry) = table.spells.get(spell_id) else { return Vec::new() };
        match phase {
            VfxPhase::Cast => entry.cast.iter().map(String::as_str).filter(|path| self.model_layers.contains_key(*path) || self.model_meshes.contains_key(*path)).collect(),
            VfxPhase::Impact => entry.impact.iter().map(String::as_str).filter(|path| self.model_layers.contains_key(*path) || self.model_meshes.contains_key(*path)).collect(),
            // TSK-707 : un sort sans kit d'état n'a aucun visuel persistant dans
            // le client (le pilier d'Éclat lunaire ne reste pas sur la cible).
            // Seule une table sans la colonne retombe sur l'impact.
            VfxPhase::Sustained => {
                let paths = match &entry.state {
                    Some(state) => state,
                    None => {
                        static SIGNALE: std::sync::Once = std::sync::Once::new();
                        SIGNALE.call_once(|| bevy::log::warn!(
                            "VFX: table sans kit d'état (StateKit) -- les auras rejouent le modèle d'impact (TSK-707)"));
                        &entry.impact
                    }
                };
                paths.iter().map(String::as_str).filter(|path| self.model_layers.contains_key(*path) || self.model_meshes.contains_key(*path)).collect()
            }
            VfxPhase::Precast => entry.precast.iter().map(String::as_str).filter(|path| self.model_layers.contains_key(*path) || self.model_meshes.contains_key(*path)).collect(),
            VfxPhase::Zone => entry.area.iter().map(String::as_str).filter(|path| self.model_layers.contains_key(*path) || self.model_meshes.contains_key(*path)).collect(),
            VfxPhase::Missile => {
                if let Some(ref m) = entry.missile {
                    if self.model_layers.contains_key(m.as_str()) || self.model_meshes.contains_key(m.as_str()) {
                        vec![m.as_str()]
                    } else {
                        Vec::new()
                    }
                } else {
                    Vec::new()
                }
            }
        }
    }

    /// Résout l'ensemble des couches GPU (particules + rubans) d'un sort pour
    /// la phase donnée (voir [`VfxPhase`]) -- vide si le sort n'a aucune
    /// couche exploitable pour cette phase (ni en repli).
    /// Vitesse du missile du sort d'apres `Spell.dbc`, `None` si la table n'en porte pas.
    pub fn vitesse_du_missile(&self, spell_id: &str) -> Option<f32> {
        let table = self.table.as_ref()?;
        table.spells.get(visuel_d_origine(spell_id))?.speed.filter(|v| *v > 0.0)
    }

    pub fn layers_for_spell(&self, spell_id: &str, phase: VfxPhase) -> Vec<VfxLayer> {
        self.model_paths_for_spell(spell_id, phase)
            .into_iter()
            .flat_map(|path| self.model_layers.get(path).into_iter().flatten().cloned())
            .collect()
    }

    /// TSK-495 : sous-maillages (mesh, matériau) du modèle résolu pour ce
    /// sort/phase -- en complément (pas en remplacement) de
    /// [`layers_for_spell`], cf. [`crate::spell_visual::spawn_spell_vfx_layers`].
    pub fn mesh_parts_for_spell(&self, spell_id: &str, phase: VfxPhase) -> Vec<(Handle<Mesh>, Handle<StandardMaterial>)> {
        self.detailed_mesh_parts_for_spell(spell_id, phase)
            .into_iter()
            .map(|part| (part.mesh, part.material))
            .collect()
    }

    /// TSK-505 : sous-maillages détaillés avec animation UV pour ce sort/phase.
    pub fn detailed_mesh_parts_for_spell(&self, spell_id: &str, phase: VfxPhase) -> Vec<VfxMeshPart> {
        self.model_paths_for_spell(spell_id, phase)
            .into_iter()
            .flat_map(|path| self.model_meshes.get(path).into_iter().flatten().cloned())
            .collect()
    }
}

/// Moment de jeu auquel un VFX de sort est demandé -- détermine quel modèle
/// `.m2` (cast/impact/precast) de la table est privilégié en cas de choix
/// (cf. [`SpellVfxCatalog::layers_for_spell`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VfxPhase {
    /// Effet de concentration/incantation aux mains du lanceur, pendant que
    /// la barre de cast se remplit.
    Precast,
    /// Effet joué au lanceur au moment où le sort part (fin de cast).
    Cast,
    /// Effet de projectile en vol vers la cible.
    Missile,
    /// Effet joué sur la cible (ou la zone) au moment de l'impact.
    Impact,
    /// Effet d'un VFX persistant en cours (aura, zone au sol, canalisation)
    /// une fois l'impact initial passé : kit d'état (`StateKit`) du sort, vide
    /// s'il n'en a pas ; repli sur `Impact` pour une table sans cette colonne
    /// (TSK-503, TSK-707, cf. [`SpellVfxCatalog::model_paths_for_spell`]).
    Sustained,
    /// TSK-1188 : zone au sol persistante (`PersistentAreaKit`), posee au centre de la zone.
    Zone,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TSK-805 R1.C01 : deux chemins identiques restent deux couches de slots differents (Boule de feu 133).
    #[test]
    fn deux_chemins_identiques_gardent_chacun_leur_slot() {
        let e: SpellVisualEntry = serde_json::from_value(serde_json::json!({
            "name": "Fireball",
            "precast": ["Spells\\p.m2", "Spells\\p.m2"],
            "cast": ["Spells\\c.m2"],
            "impact": ["Spells\\i.m2", "Spells\\m.m2"],
            "missile": "Spells\\m.m2",
            "slots": {"precast": ["LeftHandEffect", "RightHandEffect"], "cast": ["MissileSubstitution"], "impact": ["ChestEffect"]}
        })).unwrap();
        assert_eq!(
            e.couches_de_kit(VfxPhase::Precast),
            vec![("Spells\\p.m2", Some(SlotDeKit::MainGauche)), ("Spells\\p.m2", Some(SlotDeKit::MainDroite))]
        );
        assert_eq!(e.couches_de_kit(VfxPhase::Cast), vec![("Spells\\c.m2", Some(SlotDeKit::SubstitutionMissile))]);
        // Longueurs discordantes (table incoherente) : aucun slot invente, les chemins restent.
        assert_eq!(e.couches_de_kit(VfxPhase::Impact).iter().map(|(_, s)| *s).collect::<Vec<_>>(), vec![None, None]);
        assert_eq!(e.couches_de_kit(VfxPhase::Missile), vec![("Spells\\m.m2", None)]);
    }

    #[test]
    fn la_vitesse_du_sort_se_lit_et_son_absence_aussi() {
        let avec: SpellVisualEntry = serde_json::from_value(serde_json::json!({"name": "F", "speed": 24.0})).unwrap();
        let sans: SpellVisualEntry = serde_json::from_value(serde_json::json!({"name": "S"})).unwrap();
        assert_eq!((avec.speed, sans.speed), (Some(24.0), None));
        let mut catalogue = SpellVfxCatalog::default();
        assert_eq!(catalogue.vitesse_du_missile("133"), None, "pas de table");
        let mut spells = HashMap::new();
        spells.insert("133".to_string(), avec);
        spells.insert("585".to_string(), sans);
        catalogue.table = Some(SpellVfxFullTable { manifest: Default::default(), spells, models: HashMap::new() });
        assert_eq!(catalogue.vitesse_du_missile("133"), Some(24.0));
        assert_eq!(catalogue.vitesse_du_missile("585"), None);
    }

    #[test]
    fn une_table_sans_slots_se_lit_toujours() {
        let e: SpellVisualEntry = serde_json::from_value(serde_json::json!({"name": "Old", "cast": ["a.m2"]})).unwrap();
        assert!(e.slots.is_empty());
        assert_eq!(e.couches_de_kit(VfxPhase::Cast), vec![("a.m2", None)]);
        assert!(e.couches_de_kit(VfxPhase::Precast).is_empty());
    }

    #[test]
    fn la_colere_du_druide_reprend_le_visuel_d_origine() {
        assert_eq!(visuel_d_origine("5176"), "9739");
        assert_eq!(visuel_d_origine("48461"), "9739");
        assert_eq!(visuel_d_origine("133"), "133");
    }

    #[test]
    fn mesh_material_flags_survive_json_and_override_blend_heuristics() {
        // Same additive mesh: flags=0 must stay lit and culled, flags=7
        // must be unlit, unfogged and visible from both sides.
        for (flags, unlit, fog, double_sided) in [(0, false, true, false), (7, true, false, true)] {
            let sm: M2MeshSubmeshData = serde_json::from_value(serde_json::json!({
                "blend": 3, "material_flags": flags
            })).unwrap();
            let material = build_mesh_material(&sm, None);
            assert_eq!(material.alpha_mode, bevy::prelude::AlphaMode::Add);
            assert_eq!(material.unlit, unlit);
            assert_eq!(material.fog_enabled, fog);
            assert_eq!(material.double_sided, double_sided);
            assert_eq!(material.cull_mode.is_none(), double_sided);
        }
        // Unlit is independent of transparency (opaque emissive cards included).
        let sm: M2MeshSubmeshData = serde_json::from_str(r#"{"blend":0,"material_flags":1}"#).unwrap();
        let material = build_mesh_material(&sm, None);
        assert!(material.unlit);
        assert!(material.fog_enabled);
        assert_eq!(material.alpha_mode, bevy::prelude::AlphaMode::Opaque);
    }

    #[test]
    fn legacy_mesh_materials_keep_their_rendering_defaults() {
        for flags in [serde_json::json!({"blend":3}), serde_json::json!({"blend":3,"material_flags":null})] {
            let sm: M2MeshSubmeshData = serde_json::from_value(flags).unwrap();
            let material = build_mesh_material(&sm, None);
            assert!(material.unlit);
            assert!(material.fog_enabled);
            assert!(material.cull_mode.is_none());
            assert!(!material.double_sided);
        }
    }

    /// TSK-495 : charge un extrait réel (`spells\moonfire_impact_base.m2`,
    /// 12 submeshes, produit par `wow_spell_vfx_geometry_patch.py` sur le
    /// client Ascension) pour vérifier que le format JSON réellement émis
    /// par le backend Python désérialise et construit des `Mesh`/
    /// `StandardMaterial` exploitables (pas de panique, géométrie non vide).
    #[test]
    fn loads_real_moonfire_geometry_fixture() {
        let table = load_spell_vfx_geometry_table("tests/fixtures/moonfire_impact_geometry.json")
            .expect("fixture JSON doit parser");
        let model = table
            .get("spells\\moonfire_impact_base.m2")
            .expect("modele attendu dans la fixture");
        assert_eq!(model.submeshes.len(), 12);
        for sm in &model.submeshes {
            assert!(!sm.verts.is_empty());
            assert!(!sm.tris.is_empty());
            let mesh = build_mesh_from_submesh(sm);
            assert!(mesh.count_vertices() > 0);
            let _material = build_mesh_material(sm, None);
        }
    }

    /// TSK-504 : fixture figée couvrant le cas qui motive ce ticket -- un
    /// `SpellVisualKit` qui peuple plusieurs champs simultanément (ex.
    /// LeftHandEffect + RightHandEffect) doit restituer toutes les couches,
    /// pas seulement la première trouvée.
    #[test]
    fn multi_slot_kit_keeps_every_simultaneous_layer() {
        let data = build_spell_vfx_catalog_data(
            "tests/fixtures/spell_visual_multi_slot.json",
            "tests/fixtures/does_not_exist.json",
        );
        let mut effects = Assets::<EffectAsset>::default();
        let mut images = Assets::<Image>::default();
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let catalog = SpellVfxCatalog::from_data(data, &mut effects, &mut images, &mut meshes, &mut materials);

        let precast_layers = catalog.layers_for_spell("12345", VfxPhase::Precast);
        assert_eq!(
            precast_layers.len(),
            2,
            "les deux couches precast simultanees (main gauche + main droite) doivent etre conservees"
        );

        let cast_layers = catalog.layers_for_spell("12345", VfxPhase::Cast);
        assert_eq!(cast_layers.len(), 1);

        let impact_layers = catalog.layers_for_spell("12345", VfxPhase::Impact);
        assert!(impact_layers.is_empty(), "pas de modele impact dans la fixture");
    }

    /// TSK-504 : validation du point 3 (modèles purement géométriques) --
    /// un sort dont le kit référence un modèle .m2 sans émetteur de particules
    /// mais avec un maillage (géométrie seule) doit être résolu et restituer
    /// ses sous-maillages dans `mesh_parts_for_spell`.
    #[test]
    fn pure_geometric_model_without_particles_is_retained_in_mesh_parts() {
        let full_table_json = r#"{
            "manifest": { "schema_version": 2, "source": "test", "data_dir": "", "spell_count": 1, "model_count": 0 },
            "spells": {
                "8921": {
                    "name": "Moonfire Pure Geom Test",
                    "school_mask": 8,
                    "visual_id": 100,
                    "precast": [],
                    "cast": [],
                    "impact": ["spells\\moonfire_impact_base.m2"]
                }
            },
            "models": {}
        }"#;
        let temp_dir = quest3d_plateforme::env::temp_dir();
        let table_file = temp_dir.join("test_geom_full_table.json");
        quest3d_plateforme::fs::write(&table_file, full_table_json).expect("write temp table");

        let data = build_spell_vfx_catalog_data(
            table_file.to_str().unwrap(),
            "tests/fixtures/moonfire_impact_geometry.json",
        );
        let mut effects = Assets::<EffectAsset>::default();
        let mut images = Assets::<Image>::default();
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let catalog = SpellVfxCatalog::from_data(data, &mut effects, &mut images, &mut meshes, &mut materials);

        let layers = catalog.layers_for_spell("8921", VfxPhase::Impact);
        assert!(layers.is_empty(), "modèle sans particules donc 0 couches hanabi");

        let meshes_parts = catalog.mesh_parts_for_spell("8921", VfxPhase::Impact);
        assert_eq!(
            meshes_parts.len(),
            12,
            "les 12 sous-maillages de moonfire doivent être restitués pour le sort purement géométrique"
        );

        let _ = quest3d_plateforme::fs::remove_file(table_file);
    }

    /// TSK-707 : la phase soutenue (aura) lit le kit d'état ; vide, elle ne
    /// montre rien ; absent (table antérieure), elle retombe sur l'impact.
    #[test]
    fn sustained_reads_the_state_kit_not_the_impact() {
        let geometrie = "tests/fixtures/moonfire_impact_geometry.json";
        let catalogue = |etat: &str| {
            let table = format!(r#"{{
                "manifest": {{ "schema_version": 2, "source": "test", "data_dir": "", "spell_count": 1, "model_count": 0 }},
                "spells": {{ "8921": {{ "name": "Moonfire", "impact": ["spells\\moonfire_impact_base.m2"] {etat} }} }},
                "models": {{}}
            }}"#);
            let fichier = quest3d_plateforme::env::temp_dir().join(format!("tsk707_{}.json", etat.len()));
            quest3d_plateforme::fs::write(&fichier, table).unwrap();
            let data = build_spell_vfx_catalog_data(fichier.to_str().unwrap(), geometrie);
            let _ = quest3d_plateforme::fs::remove_file(fichier);
            SpellVfxCatalog::from_data(data, &mut Assets::default(), &mut Assets::default(),
                &mut Assets::default(), &mut Assets::default())
        };
        let aura = |c: &SpellVfxCatalog| c.mesh_parts_for_spell("8921", VfxPhase::Sustained).len();
        let sans_colonne = catalogue("");
        assert_eq!(aura(&sans_colonne), 12, "table sans colonne : repli sur l'impact");
        let sans_kit = catalogue(r#", "state": []"#);
        assert_eq!(aura(&sans_kit), 0, "pas de kit d'état : aucun visuel persistant");
        assert_eq!(sans_kit.mesh_parts_for_spell("8921", VfxPhase::Impact).len(), 12, "l'impact reste joué");
        let avec_kit = catalogue(r#", "state": ["spells\\moonfire_impact_base.m2"]"#);
        assert_eq!(aura(&avec_kit), 12, "le kit d'état est affiché");
    }

    /// TSK-505 : les clés M2 ne sont pas nécessairement régulièrement espacées.
    /// Le runtime doit respecter leurs timestamps quand ils sont disponibles,
    /// tout en gardant le repli uniforme des anciens catalogues.
    #[test]
    fn native_key_times_are_normalized_and_legacy_keys_stay_uniform() {
        assert!((key_time(1, 3, &[0, 25, 100]) - 0.25).abs() < f32::EPSILON);
        assert!((key_time(2, 3, &[10, 10, 10]) - 1.0).abs() < f32::EPSILON);
        assert!((key_time(1, 3, &[]) - 0.5).abs() < f32::EPSILON);
        assert_eq!(key_time(0, 1, &[42]), 0.0);
    }

    /// TSK-505 / Lot D : validation de la fixture ruban seul (pas de particules, pas de mesh).
    #[test]
    fn loads_ribbon_only_fixture() {
        let data = build_spell_vfx_catalog_data(
            "tests/fixtures/ribbon_only_fixture.json",
            "tests/fixtures/does_not_exist.json",
        );
        let mut effects = Assets::<EffectAsset>::default();
        let mut images = Assets::<Image>::default();
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let catalog = SpellVfxCatalog::from_data(data, &mut effects, &mut images, &mut meshes, &mut materials);

        let cast_layers = catalog.layers_for_spell("54321", VfxPhase::Cast);
        assert_eq!(cast_layers.len(), 1, "le ruban doit produire exactement 1 couche Hanabi");
        assert_eq!(cast_layers[0].bone, 3, "l'attache d'os doit être préservée");
        let mesh_parts = catalog.mesh_parts_for_spell("54321", VfxPhase::Cast);
        assert!(mesh_parts.is_empty(), "modèle ruban pur sans géométrie de maillage");
    }

    /// TSK-505 / Lot D : validation de la fixture combinée (géométrie + particules + rubans simultanés).
    #[test]
    fn loads_combined_vfx_fixture() {
        let data = build_spell_vfx_catalog_data(
            "tests/fixtures/combined_spell_vfx_fixture.json",
            "tests/fixtures/combined_geometry.json",
        );
        let mut effects = Assets::<EffectAsset>::default();
        let mut images = Assets::<Image>::default();
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let catalog = SpellVfxCatalog::from_data(data, &mut effects, &mut images, &mut meshes, &mut materials);

        let impact_layers = catalog.layers_for_spell("99999", VfxPhase::Impact);
        assert_eq!(
            impact_layers.len(),
            2,
            "doit combiner 1 couche particule (bone 0) + 1 couche ruban (bone 1)"
        );
        assert!(impact_layers.iter().any(|l| l.bone == 0));
        assert!(impact_layers.iter().any(|l| l.bone == 1));

        let mesh_parts = catalog.mesh_parts_for_spell("99999", VfxPhase::Impact);
        assert_eq!(mesh_parts.len(), 1, "le sous-maillage géométrique doit être présent");
    }

    /// TSK-1313 : les emetteurs de `Xplosion_twilight_impact` (impact de Tir des arcanes, valeurs du jeu
    /// wotlk-hd) : la fumee a 300/s ne donne plus qu'une rafale de 64 particules, le flash en rafale
    /// (cles 0,0,60,0,0) six ; une piste nulle garde une particule ; les tailles sont bornees.
    #[test]
    fn une_lecture_emet_une_rafale_bornee_et_des_particules_de_taille_bornee() {
        let em = |rate: &str, scale: &str| -> M2ParticleEmitterData {
            serde_json::from_str(&format!(r#"{{"emission_rate": {rate}, "scale_keys": {scale}, "lifespan": [1.0]}}"#)).unwrap()
        };
        let fumee = em("[300.0, 200.0, 0.0, 300.0]", "[0.0, 0.9192475, 2.069886]");
        let flash = em("[0.0, 0.0, 60.0, 0.0, 0.0]", "[5.575201, 7.57622, 8.965109]");
        assert_eq!(particules_d_une_lecture(&fumee), PARTICULES_MAX_PONCTUELLES);
        assert_eq!(particules_d_une_lecture(&flash), 6.0);
        assert_eq!(particules_d_une_lecture(&em("[0.0]", "[]")), 1.0);
        assert_eq!(particules_d_une_lecture(&em("[]", "[]")), 10.0);
        assert_eq!(taille_de_particule(8.965109), TAILLE_MAX_DE_PARTICULE);
        assert_eq!(taille_de_particule(2.069886), 2.069886);
        assert_eq!(taille_de_particule(-0.0013605753), 0.0);
        assert!(build_particle_effect_asset(&flash, "flash").is_some());
        let r = emission_ponctuelle(6.0);
        assert_eq!((r.cycle_count(), r.count().range()), (1, [6.0, 6.0]));
    }

    /// TSK-505 / Lot D : vérifie le mapping des modes de fusion M2 des rubans.
    #[test]
    fn ribbon_emitter_blending_mode_maps_to_expected_alpha_mode() {
        let mut rib = M2RibbonEmitterData {
            ribbon_id: 1,
            bone: 0,
            texture_path: "".into(),
            position: [0.0, 0.0, 0.0],
            color_keys: vec![[1.0, 1.0, 1.0]],
            alpha_keys: vec![1.0],
            height_above: vec![0.5],
            height_below: vec![0.5],
            edges_per_second: 10.0,
            edge_lifetime: 1.0,
            color_times: vec![],
            alpha_times: vec![],
            blending_type: Some(3), // Additive
        };
        let asset_add = build_ribbon_effect_asset(&rib, "test_rib_add").expect("asset build");
        assert_eq!(asset_add.alpha_mode, bevy_hanabi::AlphaMode::Add);

        rib.blending_type = Some(5); // Modulate
        let asset_mod = build_ribbon_effect_asset(&rib, "test_rib_mod").expect("asset build");
        assert_eq!(asset_mod.alpha_mode, bevy_hanabi::AlphaMode::Multiply);

        rib.blending_type = None; // Legacy fallback -> Blend
        let asset_default = build_ribbon_effect_asset(&rib, "test_rib_def").expect("asset build");
        assert_eq!(asset_default.alpha_mode, bevy_hanabi::AlphaMode::Blend);
    }

    /// TSK-505 / Lot D : vérifie l'extraction et la transmission du défilement UV continu.
    #[test]
    fn mesh_uv_scroll_extracted_and_passed_to_catalog() {
        let sm: M2MeshSubmeshData = serde_json::from_str(
            r#"{"verts":[[0.0,0.0,0.0],[1.0,0.0,0.0],[0.0,1.0,0.0]],"uvs":[[0.0,0.0],[1.0,0.0],[0.0,1.0]],"tris":[[0,1,2]],"uv_scroll":[0.5,-1.2]}"#
        ).unwrap();
        assert_eq!(sm.uv_scroll, Some([0.5, -1.2]));
        assert_eq!(sm.uvs.len(), 3);
    }

    /// TSK-497 / C02 & C03 : tests exhaustifs de robustesse de parse_vfx_texture_pack
    /// et de déduplication des textures résolues.
    #[test]
    fn texture_pack_edge_cases_and_corruptions_are_rejected() {
        // Valid PNG header for tests
        let png_header = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";

        // 1. Valid pack with 2 textures
        let mut valid_pack = Vec::new();
        for (name, data) in [("tex1.png", png_header.as_slice()), ("tex2.png", png_header.as_slice())] {
            valid_pack.extend((name.len() as u32).to_le_bytes());
            valid_pack.extend(name.as_bytes());
            valid_pack.extend((data.len() as u32).to_le_bytes());
            valid_pack.extend(data);
        }
        let parsed = parse_vfx_texture_pack(&valid_pack).expect("valid pack should parse");
        assert_eq!(parsed.len(), 2);
        assert!(parsed.contains_key("tex1.png"));
        assert!(parsed.contains_key("tex2.png"));

        // 2. Truncated pack header length (< 4 bytes)
        assert!(parse_vfx_texture_pack(&[1, 2, 3]).is_err());

        // 3. Truncated name (length says 10 bytes, only 3 provided)
        let mut trunc_name = Vec::new();
        trunc_name.extend(10u32.to_le_bytes());
        trunc_name.extend(b"abc");
        assert!(parse_vfx_texture_pack(&trunc_name).is_err());

        // 4. Non UTF-8 name
        let mut non_utf8 = Vec::new();
        non_utf8.extend(4u32.to_le_bytes());
        non_utf8.extend(b"\xff\xfe\xfd\xfc");
        non_utf8.extend(4u32.to_le_bytes());
        non_utf8.extend(b"data");
        assert!(parse_vfx_texture_pack(&non_utf8).is_err());

        // 5. Empty name
        let mut empty_name = Vec::new();
        empty_name.extend(0u32.to_le_bytes());
        empty_name.extend((png_header.len() as u32).to_le_bytes());
        empty_name.extend(png_header);
        assert!(parse_vfx_texture_pack(&empty_name).is_err());

        // 6. Corrupted PNG magic header (does not start with \x89PNG\r\n\x1a\n)
        let mut bad_magic = Vec::new();
        let name = "bad.png";
        bad_magic.extend((name.len() as u32).to_le_bytes());
        bad_magic.extend(name.as_bytes());
        let bad_data = b"GIF89a...";
        bad_magic.extend((bad_data.len() as u32).to_le_bytes());
        bad_magic.extend(bad_data);
        assert!(parse_vfx_texture_pack(&bad_magic).is_err());

        // 7. Duplicate entry name
        let mut dup_pack = Vec::new();
        for _ in 0..2 {
            let name = "duplicate.png";
            dup_pack.extend((name.len() as u32).to_le_bytes());
            dup_pack.extend(name.as_bytes());
            dup_pack.extend((png_header.len() as u32).to_le_bytes());
            dup_pack.extend(png_header);
        }
        assert!(parse_vfx_texture_pack(&dup_pack).is_err());

        // 8. Truncated entry data (data_len says 100, only 5 bytes provided)
        let mut trunc_data = Vec::new();
        let name = "trunc.png";
        trunc_data.extend((name.len() as u32).to_le_bytes());
        trunc_data.extend(name.as_bytes());
        trunc_data.extend(100u32.to_le_bytes());
        trunc_data.extend(b"short");
        assert!(parse_vfx_texture_pack(&trunc_data).is_err());
    }

    /// TSK-497 / C03 : Déduplication des textures en mémoire
    #[test]
    fn texture_spec_resolution_deduplicates_by_png_filename() {
        let mut png_bytes = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(2, 2).write_to(&mut png_bytes, image::ImageFormat::Png).unwrap();
        let png_raw = png_bytes.into_inner();

        let mut textures = HashMap::new();
        textures.insert("spells__fire1.png".to_string(), png_raw.clone());

        let mut decoded_textures = HashMap::new();

        // Première résolution -> décodage effectué et inséré dans decoded_textures
        let spec1 = resolve_texture_spec("Spells\\Fire1.blp", &textures, &mut decoded_textures);
        assert_eq!(spec1, Some("spells__fire1.png".to_string()));
        assert_eq!(decoded_textures.len(), 1);

        // Deuxième résolution avec une casse ou extension différente pointant vers le même fichier PNG
        let spec2 = resolve_texture_spec("spells/fire1.blp", &textures, &mut decoded_textures);
        assert_eq!(spec2, Some("spells__fire1.png".to_string()));
        assert_eq!(decoded_textures.len(), 1, "la texture ne doit pas être ré-insérée ni redécodée");
    }
}
