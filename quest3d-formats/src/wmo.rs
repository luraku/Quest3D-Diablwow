//! Décodeur binaire WMO Root et WMO Groups (World Map Objects) pour World of Warcraft WotLK 3.3.5a.
//! TSK-230 : Parsing des structures de bâtiments, matériaux, batches géométriques, placements doodads et trimesh de collision.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::collections::{HashMap, HashSet};
use std::io::{self, Error, ErrorKind};

// ============================================================================
// Utilitaires de décodage binaire
// ============================================================================

#[inline]
fn read_u16_le(data: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([data[offset], data[offset + 1]])
}

#[inline]
fn read_i16_le(data: &[u8], offset: usize) -> i16 {
    i16::from_le_bytes([data[offset], data[offset + 1]])
}

#[inline]
fn read_u32_le(data: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ])
}

#[inline]
fn read_i32_le(data: &[u8], offset: usize) -> i32 {
    i32::from_le_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ])
}

#[inline]
fn read_f32_le(data: &[u8], offset: usize) -> f32 {
    f32::from_le_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ])
}

#[inline]
fn read_vec3_le(data: &[u8], offset: usize) -> [f32; 3] {
    [
        read_f32_le(data, offset),
        read_f32_le(data, offset + 4),
        read_f32_le(data, offset + 8),
    ]
}

#[inline]
fn read_vec2_le(data: &[u8], offset: usize) -> [f32; 2] {
    [
        read_f32_le(data, offset),
        read_f32_le(data, offset + 4),
    ]
}

#[inline]
fn read_quat_le(data: &[u8], offset: usize) -> [f32; 4] {
    [
        read_f32_le(data, offset),
        read_f32_le(data, offset + 4),
        read_f32_le(data, offset + 8),
        read_f32_le(data, offset + 12),
    ]
}

/// Extrait une chaîne C terminée par 0 à partir d'un offset dans un bloc de chaînes.
pub fn get_c_string(slice: &[u8], offset: usize) -> &str {
    if offset >= slice.len() {
        return "";
    }
    let sub = &slice[offset..];
    let len = sub.iter().position(|&b| b == 0).unwrap_or(sub.len());
    std::str::from_utf8(&sub[..len]).unwrap_or("")
}

/// Découpe un bloc de chaînes terminées par 0 en liste de `String`.
pub fn extract_all_strings(slice: &[u8]) -> Vec<String> {
    let mut strings = Vec::new();
    let mut start = 0;
    for (i, &b) in slice.iter().enumerate() {
        if b == 0 {
            if i > start {
                if let Ok(s) = std::str::from_utf8(&slice[start..i]) {
                    if !s.is_empty() {
                        strings.push(s.to_string());
                    }
                }
            }
            start = i + 1;
        }
    }
    if start < slice.len() {
        if let Ok(s) = std::str::from_utf8(&slice[start..]) {
            if !s.is_empty() {
                strings.push(s.to_string());
            }
        }
    }
    strings
}

/// Structure d'un chunk binaire générique IFF WoW (FourCC + taille + données).
#[derive(Debug)]
pub struct WmoChunk<'a> {
    pub magic: [u8; 4],
    pub data: &'a [u8],
}

impl<'a> WmoChunk<'a> {
    pub fn magic_str(&self) -> &str {
        std::str::from_utf8(&self.magic).unwrap_or("????")
    }
}

/// Itérateur de chunks dans un flux binaire WoW IFF.
pub struct ChunkIter<'a> {
    data: &'a [u8],
    offset: usize,
}

impl<'a> ChunkIter<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, offset: 0 }
    }
}

impl<'a> Iterator for ChunkIter<'a> {
    type Item = WmoChunk<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.offset + 8 > self.data.len() {
            return None;
        }

        let magic: [u8; 4] = self.data[self.offset..self.offset + 4].try_into().ok()?;
        let size = read_u32_le(self.data, self.offset + 4) as usize;
        let start = self.offset + 8;
        let end = (start + size).min(self.data.len());
        self.offset = start + size;

        Some(WmoChunk {
            magic,
            data: &self.data[start..end],
        })
    }
}

// ============================================================================
// 1. Structures WMO Root
// ============================================================================

/// En-tête principal d'un Root WMO (`MOHD`, 64 octets).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WmoHeader {
    pub n_materials: u32,
    pub n_groups: u32,
    pub n_portals: u32,
    pub n_lights: u32,
    pub n_doodad_names: u32,
    pub n_doodad_defs: u32,
    pub n_doodad_sets: u32,
    pub ambient_color: [u8; 4],
    pub wmo_id: u32,
    pub bounding_box_min: [f32; 3],
    pub bounding_box_max: [f32; 3],
    pub flags: u32,
}

impl WmoHeader {
    pub fn parse(data: &[u8]) -> io::Result<Self> {
        if data.len() < 64 {
            return Err(Error::new(ErrorKind::InvalidData, "Chunk MOHD trop court (attendu 64 octets)"));
        }
        Ok(Self {
            n_materials: read_u32_le(data, 0),
            n_groups: read_u32_le(data, 4),
            n_portals: read_u32_le(data, 8),
            n_lights: read_u32_le(data, 12),
            n_doodad_names: read_u32_le(data, 16),
            n_doodad_defs: read_u32_le(data, 20),
            n_doodad_sets: read_u32_le(data, 24),
            ambient_color: [data[28], data[29], data[30], data[31]],
            wmo_id: read_u32_le(data, 32),
            bounding_box_min: read_vec3_le(data, 36),
            bounding_box_max: read_vec3_le(data, 48),
            flags: read_u32_le(data, 60),
        })
    }
}

/// Définition d'un matériau dans un Root WMO (`MOMT`, 64 octets par entrée).
#[derive(Debug, Clone, PartialEq)]
pub struct WmoMaterial {
    pub flags: u32,
    pub shader: u32,
    pub blend_mode: u32,
    pub texture_1_offset: u32,
    pub color_1: [u8; 4],
    pub flag_1: u32,
    pub texture_2_offset: u32,
    pub color_2: [u8; 4],
    pub flag_2: u32,
    pub color_3: [u8; 4],
    pub unknown: [u32; 5],
    pub texture_1_path: String,
    pub texture_2_path: String,
}

impl WmoMaterial {
    pub const FLAG_UNLIT: u32 = 0x01;
    pub const FLAG_UNFOGGED: u32 = 0x02;
    pub const FLAG_TWO_SIDED: u32 = 0x04;
    pub const FLAG_DARK_LIGHTMAP: u32 = 0x08;
    pub const FLAG_NIGHT_GLOW: u32 = 0x10;

    pub const BLEND_OPAQUE: u32 = 0;
    pub const BLEND_ALPHA_TEST: u32 = 1;
    pub const BLEND_ALPHA_BLEND: u32 = 2;
    pub const BLEND_ADDITIVE: u32 = 3;
    pub const BLEND_MODULATE: u32 = 4;
    pub const BLEND_MODULATE2X: u32 = 5;
    pub const BLEND_MODULATE_ADD: u32 = 6;

    pub fn is_two_sided(&self) -> bool {
        self.flags & Self::FLAG_TWO_SIDED != 0
    }

    pub fn is_unlit(&self) -> bool {
        self.flags & Self::FLAG_UNLIT != 0
    }

    pub fn is_transparent(&self) -> bool {
        self.blend_mode != Self::BLEND_OPAQUE
    }
}

/// Informations d'un groupe WMO dans le Root (`MOGI`, 32 octets par entrée).
#[derive(Debug, Clone, PartialEq)]
pub struct WmoGroupInfo {
    pub flags: u32,
    pub bounding_box_min: [f32; 3],
    pub bounding_box_max: [f32; 3],
    pub name_offset: i32,
    pub name: String,
}

impl WmoGroupInfo {
    pub const FLAG_HAS_BSP: u32 = 0x0001;
    pub const FLAG_HAS_VERTEX_COLORS: u32 = 0x0004;
    pub const FLAG_OUTDOOR: u32 = 0x0008;
    pub const FLAG_HAS_LIGHTS: u32 = 0x0200;
    pub const FLAG_HAS_DOODADS: u32 = 0x0800;
    pub const FLAG_HAS_LIQUID: u32 = 0x1000;
    pub const FLAG_INDOOR: u32 = 0x2000;
    pub const FLAG_ANTIPORTAL: u32 = 0x4000000;

    pub fn is_indoor(&self) -> bool {
        self.flags & Self::FLAG_INDOOR != 0
    }

    pub fn is_outdoor(&self) -> bool {
        self.flags & Self::FLAG_OUTDOOR != 0
    }
}

/// Définition d'un ensemble de doodads (`MODS`, 32 octets par entrée).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WmoDoodadSet {
    pub name: String,
    pub start_index: u32,
    pub count: u32,
}

/// Instance / placement d'un doodad dans le Root WMO (`MODD`, 40 octets par entrée).
#[derive(Debug, Clone, PartialEq)]
pub struct WmoDoodadPlacement {
    pub name_offset: u32,
    pub model_path: String,
    pub position: [f32; 3],
    pub rotation: [f32; 4], // Quaternion [x, y, z, w]
    pub scale: f32,
    pub color: [u8; 4], // B, G, R, A
}

/// TSK-945 : une entree `MOLT` (48 octets) : `type` (0 omni, 1 spot, 2 directionnelle, 3 ambiante),
/// `use_atten`, couleur BGRA, position locale, intensite, debut et fin d'attenuation (yards).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WmoLight {
    pub light_type: u8,
    pub use_attenuation: bool,
    pub color: [u8; 4],
    pub position: [f32; 3],
    pub intensity: f32,
    pub attenuation_start: f32,
    pub attenuation_end: f32,
}

impl WmoLight {
    pub const SIZE: usize = 48;

    fn parse(b: &[u8]) -> Self {
        Self {
            light_type: b[0],
            use_attenuation: b[1] != 0,
            color: [b[4], b[5], b[6], b[7]],
            position: [read_f32_le(b, 8), read_f32_le(b, 12), read_f32_le(b, 16)],
            intensity: read_f32_le(b, 20),
            attenuation_start: read_f32_le(b, 40),
            attenuation_end: read_f32_le(b, 44),
        }
    }

    /// Couleur lineaire `(r, g, b)` depuis le BGRA du fichier.
    pub fn rgb(&self) -> [f32; 3] {
        [self.color[2] as f32 / 255.0, self.color[1] as f32 / 255.0, self.color[0] as f32 / 255.0]
    }
}

/// Fichier WMO Root complet parsé.
#[derive(Debug, Clone, PartialEq)]
pub struct WmoRoot {
    pub version: u32,
    pub header: WmoHeader,
    /// TSK-945 : lumieres `MOLT` (coordonnees locales du modele, Z vers le haut).
    pub lights: Vec<WmoLight>,
    pub textures: Vec<String>,
    pub materials: Vec<WmoMaterial>,
    pub group_infos: Vec<WmoGroupInfo>,
    pub doodad_sets: Vec<WmoDoodadSet>,
    pub doodad_placements: Vec<WmoDoodadPlacement>,
    pub skybox_path: Option<String>,
    pub motx_raw: Vec<u8>,
    pub mogn_raw: Vec<u8>,
    pub modn_raw: Vec<u8>,
    /// TSK-1222 : FileDataID des groupes (`GFID`, Cataclysm Classic 4.4 et suivants, groupes sans nom).
    pub group_fdids: Vec<u32>,
}

impl WmoRoot {
    pub fn parse(data: &[u8]) -> io::Result<Self> {
        let mut version = 17;
        let mut header = None;
        let mut motx_raw = Vec::new();
        let mut momt_raw = Vec::new();
        let mut mogn_raw = Vec::new();
        let mut mogi_raw = Vec::new();
        let mut mods_raw = Vec::new();
        let mut modn_raw = Vec::new();
        let mut modd_raw = Vec::new();
        let mut molt_raw = Vec::new();
        let mut skybox_path = None;
        let mut gfid = Vec::new();
        let mut modi = Vec::new();

        for chunk in ChunkIter::new(data) {
            match &chunk.magic {
                b"MVER" | b"REVM" => {
                    if chunk.data.len() >= 4 {
                        version = read_u32_le(chunk.data, 0);
                    }
                }
                b"MOHD" | b"DHOM" => {
                    header = Some(WmoHeader::parse(chunk.data)?);
                }
                b"MOTX" | b"XTOM" => {
                    motx_raw = chunk.data.to_vec();
                }
                b"MOMT" | b"TMOM" => {
                    momt_raw = chunk.data.to_vec();
                }
                b"MOGN" | b"NGOM" => {
                    mogn_raw = chunk.data.to_vec();
                }
                b"MOGI" | b"IGOM" => {
                    mogi_raw = chunk.data.to_vec();
                }
                b"MODS" | b"SDOM" => {
                    mods_raw = chunk.data.to_vec();
                }
                b"MODN" | b"NDOM" => {
                    modn_raw = chunk.data.to_vec();
                }
                b"MODD" | b"DDOM" => {
                    modd_raw = chunk.data.to_vec();
                }
                b"MOLT" | b"TLOM" => {
                    molt_raw = chunk.data.to_vec();
                }
                // TSK-1222 : sans `MODN`/`MOGN` de fichiers, doodads et groupes par FileDataID.
                b"GFID" | b"DIFG" => gfid = chunk.data.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)).collect(),
                b"MODI" | b"IDOM" => modi = chunk.data.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)).collect::<Vec<u32>>(),
                b"MOSB" | b"BSOM" => {
                    let s = get_c_string(chunk.data, 0);
                    if !s.is_empty() {
                        skybox_path = Some(s.to_string());
                    }
                }
                _ => {}
            }
        }

        let header = header.ok_or_else(|| {
            Error::new(ErrorKind::InvalidData, "Chunk MOHD manquant dans le Root WMO")
        })?;

        // Extraction des noms de textures depuis MOTX
        let textures = extract_all_strings(&motx_raw);

        // Parsing des matériaux depuis MOMT (64 octets par entrée)
        let num_materials = momt_raw.len() / 64;
        let mut materials = Vec::with_capacity(num_materials);
        for i in 0..num_materials {
            let offset = i * 64;
            let mat_slice = &momt_raw[offset..offset + 64];

            let flags = read_u32_le(mat_slice, 0);
            let shader = read_u32_le(mat_slice, 4);
            let blend_mode = read_u32_le(mat_slice, 8);
            let texture_1_offset = read_u32_le(mat_slice, 12);
            let color_1 = [mat_slice[16], mat_slice[17], mat_slice[18], mat_slice[19]];
            let flag_1 = read_u32_le(mat_slice, 20);
            let texture_2_offset = read_u32_le(mat_slice, 24);
            let color_2 = [mat_slice[28], mat_slice[29], mat_slice[30], mat_slice[31]];
            let flag_2 = read_u32_le(mat_slice, 32);
            let color_3 = [mat_slice[36], mat_slice[37], mat_slice[38], mat_slice[39]];
            let unknown = [
                read_u32_le(mat_slice, 40),
                read_u32_le(mat_slice, 44),
                read_u32_le(mat_slice, 48),
                read_u32_le(mat_slice, 52),
                read_u32_le(mat_slice, 56),
            ];

            // TSK-1222 : sans `MOTX`, les champs de texture de `MOMT` sont des FileDataID (0 = aucune).
            let texture = |v: u32| match (motx_raw.is_empty(), v) {
                (true, 0) => String::new(),
                (true, f) => format!("fdid:{f}"),
                (false, o) => get_c_string(&motx_raw, o as usize).to_string(),
            };
            let texture_1_path = texture(texture_1_offset);
            let texture_2_path = texture(texture_2_offset);

            materials.push(WmoMaterial {
                flags,
                shader,
                blend_mode,
                texture_1_offset,
                color_1,
                flag_1,
                texture_2_offset,
                color_2,
                flag_2,
                color_3,
                unknown,
                texture_1_path,
                texture_2_path,
            });
        }

        // Parsing des informations de groupes MOGI (32 octets par entrée)
        let num_groups = mogi_raw.len() / 32;
        let mut group_infos = Vec::with_capacity(num_groups);
        for i in 0..num_groups {
            let offset = i * 32;
            let grp_slice = &mogi_raw[offset..offset + 32];
            let flags = read_u32_le(grp_slice, 0);
            let bounding_box_min = read_vec3_le(grp_slice, 4);
            let bounding_box_max = read_vec3_le(grp_slice, 16);
            let name_offset = read_i32_le(grp_slice, 28);
            let name = if name_offset >= 0 {
                get_c_string(&mogn_raw, name_offset as usize).to_string()
            } else {
                String::new()
            };

            group_infos.push(WmoGroupInfo {
                flags,
                bounding_box_min,
                bounding_box_max,
                name_offset,
                name,
            });
        }

        // Parsing des sets de doodads MODS (32 octets par entrée)
        let num_sets = mods_raw.len() / 32;
        let mut doodad_sets = Vec::with_capacity(num_sets);
        for i in 0..num_sets {
            let offset = i * 32;
            let set_slice = &mods_raw[offset..offset + 32];
            let name_slice = &set_slice[0..20];
            let name_end = name_slice.iter().position(|&b| b == 0).unwrap_or(20);
            let name = std::str::from_utf8(&name_slice[..name_end])
                .unwrap_or("")
                .to_string();
            let start_index = read_u32_le(set_slice, 20);
            let count = read_u32_le(set_slice, 24);

            doodad_sets.push(WmoDoodadSet {
                name,
                start_index,
                count,
            });
        }

        // Parsing des doodads MODD (40 octets par entrée)
        let num_doodads = modd_raw.len() / 40;
        let mut doodad_placements = Vec::with_capacity(num_doodads);
        for i in 0..num_doodads {
            let offset = i * 40;
            let d_slice = &modd_raw[offset..offset + 40];
            let name_offset_raw = read_u32_le(d_slice, 0);
            let name_offset = name_offset_raw & 0x00FFFFFF; // 24-bit offset
            let position = read_vec3_le(d_slice, 4);
            let rotation = read_quat_le(d_slice, 16);
            let scale = read_f32_le(d_slice, 32);
            let color = [d_slice[36], d_slice[37], d_slice[38], d_slice[39]];

            // TSK-1222 : sans `MODN`, `name_offset` indexe `MODI` (FileDataID du modele).
            let model_path = match modi.get(name_offset as usize) {
                Some(f) if modn_raw.is_empty() => format!("fdid:{f}"),
                _ => get_c_string(&modn_raw, name_offset as usize).to_string(),
            };

            doodad_placements.push(WmoDoodadPlacement {
                name_offset,
                model_path,
                position,
                rotation,
                scale,
                color,
            });
        }

        let lights = molt_raw.as_chunks::<{ WmoLight::SIZE }>().0.iter().map(|c| WmoLight::parse(c)).collect();

        Ok(Self {
            version,
            header,
            lights,
            textures,
            materials,
            group_infos,
            doodad_sets,
            doodad_placements,
            skybox_path,
            motx_raw,
            mogn_raw,
            modn_raw,
            group_fdids: gfid,
        })
    }

    /// TSK-1222 : le fichier du groupe `i` : `fdid:<n>` par `GFID` s'il existe, sinon le nom derive de la racine.
    pub fn chemin_du_groupe(&self, root_path: &str, i: usize) -> String {
        match self.group_fdids.get(i) {
            Some(&f) if f != 0 => format!("fdid:{f}"),
            _ => Self::group_filename(root_path, i),
        }
    }

    /// Génère le chemin relatif MPQ du fichier groupe correspondant à l'index `group_index`.
    /// Exemple : `"World\\wmo\\Azeroth\\Buildings\\Stormwind\\Stormwind.wmo"` -> `"World\\wmo\\Azeroth\\Buildings\\Stormwind\\Stormwind_000.wmo"`
    pub fn group_filename(root_path: &str, group_index: usize) -> String {
        let ext_len = if root_path.ends_with(".wmo") || root_path.ends_with(".WMO") {
            4
        } else {
            0
        };
        let base = &root_path[..root_path.len() - ext_len];
        format!("{}_{:03}.wmo", base, group_index)
    }

    /// Renvoie les doodads appartenant à un set donné.
    pub fn get_doodads_for_set(&self, set_index: usize) -> &[WmoDoodadPlacement] {
        if let Some(set) = self.doodad_sets.get(set_index) {
            let start = set.start_index as usize;
            let end = (start + set.count as usize).min(self.doodad_placements.len());
            if start <= end {
                return &self.doodad_placements[start..end];
            }
        }
        &[]
    }
}

// ============================================================================
// 2. Structures WMO Group (`_000.wmo` à `_NNN.wmo`)
// ============================================================================

/// En-tête d'un WMO Group (`MOGP`, 68 octets).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WmoGroupHeader {
    pub group_name_offset: u32,
    pub desc_group_name_offset: u32,
    pub flags: u32,
    pub bounding_box_min: [f32; 3],
    pub bounding_box_max: [f32; 3],
    pub portal_start: u16,
    pub portal_count: u16,
    pub trans_batch_count: u16,
    pub int_batch_count: u16,
    pub ext_batch_count: u16,
    pub padding_or_batch_c: u16,
    pub fog_index: [u8; 4],
    pub liquid_type: u32,
    pub wmo_group_id: u32,
    pub flags2: u32,
    pub unused: u32,
}

impl WmoGroupHeader {
    pub fn parse(data: &[u8]) -> io::Result<Self> {
        if data.len() < 68 {
            return Err(Error::new(ErrorKind::InvalidData, "Header MOGP trop court (attendu 68 octets)"));
        }
        Ok(Self {
            group_name_offset: read_u32_le(data, 0),
            desc_group_name_offset: read_u32_le(data, 4),
            flags: read_u32_le(data, 8),
            bounding_box_min: read_vec3_le(data, 12),
            bounding_box_max: read_vec3_le(data, 24),
            portal_start: read_u16_le(data, 36),
            portal_count: read_u16_le(data, 38),
            trans_batch_count: read_u16_le(data, 40),
            int_batch_count: read_u16_le(data, 42),
            ext_batch_count: read_u16_le(data, 44),
            padding_or_batch_c: read_u16_le(data, 46),
            fog_index: [data[48], data[49], data[50], data[51]],
            liquid_type: read_u32_le(data, 52),
            wmo_group_id: read_u32_le(data, 56),
            flags2: read_u32_le(data, 60),
            unused: read_u32_le(data, 64),
        })
    }

    pub fn is_indoor(&self) -> bool {
        self.flags & WmoGroupInfo::FLAG_INDOOR != 0
    }

    pub fn is_outdoor(&self) -> bool {
        self.flags & WmoGroupInfo::FLAG_OUTDOOR != 0
    }
}

/// Flags et matériau d'un triangle de polygone (`MOPY`, 2 octets par face).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WmoPolygonFlags {
    pub flags: u8,
    pub material_id: u8,
}

impl WmoPolygonFlags {
    pub const FLAG_UNK01: u8 = 0x01;
    pub const FLAG_NO_CAM_COLLIDE: u8 = 0x02;
    pub const FLAG_DETAIL: u8 = 0x04;
    pub const FLAG_COLLISION: u8 = 0x08;
    pub const FLAG_HINT: u8 = 0x10;
    pub const FLAG_RENDER: u8 = 0x20;
    pub const FLAG_WALL_SURFACE: u8 = 0x40;
    pub const FLAG_COLLIDE_HIT: u8 = 0x80;

    /// Détermine si ce triangle participe à la collision physique du monde.
    #[inline]
    pub fn is_collision(&self) -> bool {
        (self.flags & Self::FLAG_COLLISION != 0)
            || (self.is_render() && !self.is_detail())
            || self.material_id == 0xFF
    }

    #[inline]
    pub fn is_render(&self) -> bool {
        self.flags & Self::FLAG_RENDER != 0
    }

    #[inline]
    pub fn is_detail(&self) -> bool {
        self.flags & Self::FLAG_DETAIL != 0
    }

    #[inline]
    pub fn no_cam_collide(&self) -> bool {
        self.flags & Self::FLAG_NO_CAM_COLLIDE != 0
    }
}

/// Définition d'un batch de rendu géométrique (`MOBA`, 24 octets par entrée).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WmoRenderBatch {
    pub bounding_box_min: [i16; 3],
    pub bounding_box_max: [i16; 3],
    pub start_index: u32,
    pub index_count: u16,
    pub first_vertex: u16,
    pub last_vertex: u16,
    pub flags: u8,
    pub material_id: u8,
}

impl WmoRenderBatch {
    pub fn parse(data: &[u8]) -> io::Result<Self> {
        if data.len() < 24 {
            return Err(Error::new(ErrorKind::InvalidData, "Batch MOBA trop court (attendu 24 octets)"));
        }
        Ok(Self {
            bounding_box_min: [
                read_i16_le(data, 0),
                read_i16_le(data, 2),
                read_i16_le(data, 4),
            ],
            bounding_box_max: [
                read_i16_le(data, 6),
                read_i16_le(data, 8),
                read_i16_le(data, 10),
            ],
            start_index: read_u32_le(data, 12),
            index_count: read_u16_le(data, 16),
            first_vertex: read_u16_le(data, 18),
            last_vertex: read_u16_le(data, 20),
            flags: data[22],
            material_id: data[23],
        })
    }
}

/// Nœud de l'arbre BSP de collision (`MOBN`, 16 octets par entrée).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WmoBspNode {
    pub flags: u16,
    pub neg_child: i16,
    pub pos_child: i16,
    pub num_faces: u16,
    pub face_start: u32,
    pub plane_dist: f32,
}

impl WmoBspNode {
    pub const FLAG_X_PLANE: u16 = 0x00;
    pub const FLAG_Y_PLANE: u16 = 0x01;
    pub const FLAG_Z_PLANE: u16 = 0x02;
    pub const FLAG_LEAF: u16 = 0x04;

    #[inline]
    pub fn is_leaf(&self) -> bool {
        self.flags & Self::FLAG_LEAF != 0
    }

    #[inline]
    pub fn plane_axis(&self) -> u16 {
        self.flags & 0x03
    }
}

/// Fichier WMO Group complet (`<name>_NNN.wmo`).
#[derive(Debug, Clone, PartialEq)]
pub struct WmoGroup {
    pub version: u32,
    pub header: WmoGroupHeader,
    pub polygons: Vec<WmoPolygonFlags>,
    pub indices: Vec<u16>,
    pub vertices: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub extra_uvs: Vec<Vec<[f32; 2]>>,
    pub batches: Vec<WmoRenderBatch>,
    pub vertex_colors: Vec<[u8; 4]>,
    pub bsp_nodes: Vec<WmoBspNode>,
    pub bsp_face_indices: Vec<u16>,
    pub doodad_references: Vec<u16>,
}

impl WmoGroup {
    pub fn parse(data: &[u8]) -> io::Result<Self> {
        let mut version = 17;
        let mut header = None;
        let mut polygons = Vec::new();
        let mut indices = Vec::new();
        let mut vertices = Vec::new();
        let mut normals = Vec::new();
        let mut uvs = Vec::new();
        let mut extra_uvs = Vec::new();
        let mut batches = Vec::new();
        let mut vertex_colors = Vec::new();
        let mut bsp_nodes = Vec::new();
        let mut bsp_face_indices = Vec::new();
        let mut doodad_references = Vec::new();

        // Fonction auxiliaire pour traiter un chunk de sous-groupe
        let mut process_chunk = |magic: &[u8; 4], chunk_data: &[u8]| -> io::Result<()> {
            match magic {
                b"MVER" | b"REVM" => {
                    if chunk_data.len() >= 4 {
                        version = read_u32_le(chunk_data, 0);
                    }
                }
                b"MOPY" | b"YPOM" => {
                    let n = chunk_data.len() / 2;
                    polygons = Vec::with_capacity(n);
                    for i in 0..n {
                        polygons.push(WmoPolygonFlags {
                            flags: chunk_data[2 * i],
                            material_id: chunk_data[2 * i + 1],
                        });
                    }
                }
                b"MOVI" | b"IVOM" => {
                    let n = chunk_data.len() / 2;
                    indices = Vec::with_capacity(n);
                    for i in 0..n {
                        indices.push(read_u16_le(chunk_data, 2 * i));
                    }
                }
                b"MOVT" | b"TVOM" => {
                    let n = chunk_data.len() / 12;
                    vertices = Vec::with_capacity(n);
                    for i in 0..n {
                        vertices.push(read_vec3_le(chunk_data, 12 * i));
                    }
                }
                b"MONR" | b"RNOM" => {
                    let n = chunk_data.len() / 12;
                    normals = Vec::with_capacity(n);
                    for i in 0..n {
                        normals.push(read_vec3_le(chunk_data, 12 * i));
                    }
                }
                b"MOTV" | b"VTOM" => {
                    let n = chunk_data.len() / 8;
                    let mut uv_set = Vec::with_capacity(n);
                    for i in 0..n {
                        uv_set.push(read_vec2_le(chunk_data, 8 * i));
                    }
                    if uvs.is_empty() {
                        uvs = uv_set;
                    } else {
                        extra_uvs.push(uv_set);
                    }
                }
                b"MOBA" | b"ABOM" => {
                    let n = chunk_data.len() / 24;
                    batches = Vec::with_capacity(n);
                    for i in 0..n {
                        batches.push(WmoRenderBatch::parse(&chunk_data[24 * i..24 * (i + 1)])?);
                    }
                }
                b"MOCV" | b"VCOM" => {
                    let n = chunk_data.len() / 4;
                    vertex_colors = Vec::with_capacity(n);
                    for i in 0..n {
                        vertex_colors.push([
                            chunk_data[4 * i],
                            chunk_data[4 * i + 1],
                            chunk_data[4 * i + 2],
                            chunk_data[4 * i + 3],
                        ]);
                    }
                }
                b"MOBN" | b"NBOM" => {
                    let n = chunk_data.len() / 16;
                    bsp_nodes = Vec::with_capacity(n);
                    for i in 0..n {
                        let offset = 16 * i;
                        let n_slice = &chunk_data[offset..offset + 16];
                        bsp_nodes.push(WmoBspNode {
                            flags: read_u16_le(n_slice, 0),
                            neg_child: read_i16_le(n_slice, 2),
                            pos_child: read_i16_le(n_slice, 4),
                            num_faces: read_u16_le(n_slice, 6),
                            face_start: read_u32_le(n_slice, 8),
                            plane_dist: read_f32_le(n_slice, 12),
                        });
                    }
                }
                b"MOBR" | b"RBOM" => {
                    let n = chunk_data.len() / 2;
                    bsp_face_indices = Vec::with_capacity(n);
                    for i in 0..n {
                        bsp_face_indices.push(read_u16_le(chunk_data, 2 * i));
                    }
                }
                b"MODR" | b"RDOM" => {
                    let n = chunk_data.len() / 2;
                    doodad_references = Vec::with_capacity(n);
                    for i in 0..n {
                        doodad_references.push(read_u16_le(chunk_data, 2 * i));
                    }
                }
                _ => {}
            }
            Ok(())
        };

        // Parcours des chunks au niveau racine
        for chunk in ChunkIter::new(data) {
            if &chunk.magic == b"MOGP" || &chunk.magic == b"PGOM" {
                if chunk.data.len() >= 68 {
                    header = Some(WmoGroupHeader::parse(&chunk.data[0..68])?);
                    // Dans les fichiers WMO Blizzard, les sous-chunks sont empaquetés à l'intérieur du MOGP après les 68 octets
                    let sub_data = &chunk.data[68..];
                    for sub_chunk in ChunkIter::new(sub_data) {
                        process_chunk(&sub_chunk.magic, sub_chunk.data)?;
                    }
                }
            } else {
                process_chunk(&chunk.magic, chunk.data)?;
            }
        }

        let header = header.ok_or_else(|| {
            Error::new(ErrorKind::InvalidData, "Chunk MOGP manquant dans le WMO Group")
        })?;

        Ok(Self {
            version,
            header,
            polygons,
            indices,
            vertices,
            normals,
            uvs,
            extra_uvs,
            batches,
            vertex_colors,
            bsp_nodes,
            bsp_face_indices,
            doodad_references,
        })
    }

    // ========================================================================
    // 3. Fonctions d'assemblage géométrique & collision
    // ========================================================================

    /// Extrait le trimesh de collision exact depuis `MOVT` + `MOVI` + `MOPY`.
    /// Filtre les triangles non collisionnables et réindexe proprement les sommets.
    pub fn extract_collision_trimesh(&self) -> WmoCollisionTrimesh {
        let n_triangles = if !self.polygons.is_empty() {
            self.polygons.len()
        } else {
            self.indices.len() / 3
        };

        let mut used_vertex_map = HashMap::with_capacity(self.vertices.len());
        let mut out_vertices = Vec::new();
        let mut out_indices = Vec::new();
        let mut out_flags = Vec::new();

        for i in 0..n_triangles {
            let poly_flag = self.polygons.get(i).copied().unwrap_or(WmoPolygonFlags {
                flags: WmoPolygonFlags::FLAG_COLLISION | WmoPolygonFlags::FLAG_RENDER,
                material_id: 0,
            });

            if !poly_flag.is_collision() {
                continue;
            }

            let idx_base = i * 3;
            if idx_base + 2 >= self.indices.len() {
                break;
            }

            let i0 = self.indices[idx_base] as usize;
            let i1 = self.indices[idx_base + 1] as usize;
            let i2 = self.indices[idx_base + 2] as usize;

            if i0 >= self.vertices.len() || i1 >= self.vertices.len() || i2 >= self.vertices.len() {
                continue;
            }

            let mut get_or_insert_vertex = |orig_idx: usize| -> u32 {
                if let Some(&new_idx) = used_vertex_map.get(&orig_idx) {
                    new_idx
                } else {
                    let new_idx = out_vertices.len() as u32;
                    out_vertices.push(self.vertices[orig_idx]);
                    used_vertex_map.insert(orig_idx, new_idx);
                    new_idx
                }
            };

            let v0 = get_or_insert_vertex(i0);
            let v1 = get_or_insert_vertex(i1);
            let v2 = get_or_insert_vertex(i2);

            out_indices.push([v0, v1, v2]);
            out_flags.push(poly_flag);
        }

        WmoCollisionTrimesh {
            vertices: out_vertices,
            indices: out_indices,
            triangle_flags: out_flags,
        }
    }

    /// Extrait le trimesh de collision à partir des feuilles de l'arbre BSP (`MOBN` + `MOBR`).
    pub fn extract_bsp_collision_trimesh(&self) -> WmoCollisionTrimesh {
        if self.bsp_nodes.is_empty() {
            return self.extract_collision_trimesh();
        }

        let mut leaf_faces = HashSet::new();
        for node in &self.bsp_nodes {
            if node.is_leaf() && node.num_faces > 0 {
                let start = node.face_start as usize;
                let count = node.num_faces as usize;
                for face_offset in 0..count {
                    if start + face_offset < self.bsp_face_indices.len() {
                        let face_idx = self.bsp_face_indices[start + face_offset];
                        leaf_faces.insert(face_idx as usize);
                    }
                }
            }
        }

        let mut used_vertex_map = HashMap::with_capacity(self.vertices.len());
        let mut out_vertices = Vec::new();
        let mut out_indices = Vec::new();
        let mut out_flags = Vec::new();

        for &face_idx in &leaf_faces {
            let poly_flag = self.polygons.get(face_idx).copied().unwrap_or(WmoPolygonFlags {
                flags: WmoPolygonFlags::FLAG_COLLISION | WmoPolygonFlags::FLAG_RENDER,
                material_id: 0,
            });

            if !poly_flag.is_collision() {
                continue;
            }

            let idx_base = face_idx * 3;
            if idx_base + 2 >= self.indices.len() {
                continue;
            }

            let i0 = self.indices[idx_base] as usize;
            let i1 = self.indices[idx_base + 1] as usize;
            let i2 = self.indices[idx_base + 2] as usize;

            if i0 >= self.vertices.len() || i1 >= self.vertices.len() || i2 >= self.vertices.len() {
                continue;
            }

            let mut get_or_insert_vertex = |orig_idx: usize| -> u32 {
                if let Some(&new_idx) = used_vertex_map.get(&orig_idx) {
                    new_idx
                } else {
                    let new_idx = out_vertices.len() as u32;
                    out_vertices.push(self.vertices[orig_idx]);
                    used_vertex_map.insert(orig_idx, new_idx);
                    new_idx
                }
            };

            let v0 = get_or_insert_vertex(i0);
            let v1 = get_or_insert_vertex(i1);
            let v2 = get_or_insert_vertex(i2);

            out_indices.push([v0, v1, v2]);
            out_flags.push(poly_flag);
        }

        WmoCollisionTrimesh {
            vertices: out_vertices,
            indices: out_indices,
            triangle_flags: out_flags,
        }
    }

    /// Génère les sous-maillages géométriques par render batch `MOBA` pour la construction de Meshes.
    /// Associe automatiquement chaque batch au matériau correspondant dans le Root WMO.
    pub fn build_batch_geometries(&self, root: &WmoRoot) -> Vec<WmoBatchGeometry> {
        let mut results = Vec::with_capacity(self.batches.len());

        for batch in &self.batches {
            // TSK-319 (portage Quest3Debug, ex-TSK-008/DEC-013) : un batch avec
            // material_id == 0xFF (ou hors plage de `root.materials`) est
            // purement collision/BSP -- jamais censé être rendu visuellement
            // (cf. `WmoTriangle::is_collision`, même convention `0xFF`).
            // L'ancien code le rendait quand même avec un matériau de repli
            // (texture vide -> panneau plat blanc/gris opaque flottant, absent
            // du bake). On l'ignore désormais comme fait le bake.
            if batch.material_id == 0xFF || root.materials.get(batch.material_id as usize).is_none() {
                continue;
            }
            let start = batch.start_index as usize;
            let count = batch.index_count as usize;
            if start + count > self.indices.len() {
                continue;
            }

            let slice_indices = &self.indices[start..start + count];
            let mut used_vertex_map = HashMap::with_capacity(count);
            let mut out_indices = Vec::with_capacity(count);
            let mut out_vertices = Vec::new();
            let mut out_normals = Vec::new();
            let mut out_uvs = Vec::new();
            let mut out_colors = if !self.vertex_colors.is_empty() {
                Some(Vec::new())
            } else {
                None
            };

            for &idx in slice_indices {
                let orig_idx = idx as usize;
                if orig_idx >= self.vertices.len() {
                    continue;
                }

                let new_idx = if let Some(&ni) = used_vertex_map.get(&orig_idx) {
                    ni
                } else {
                    let ni = out_vertices.len() as u32;
                    out_vertices.push(self.vertices[orig_idx]);

                    if orig_idx < self.normals.len() {
                        out_normals.push(self.normals[orig_idx]);
                    } else {
                        out_normals.push([0.0, 1.0, 0.0]);
                    }

                    if orig_idx < self.uvs.len() {
                        out_uvs.push(self.uvs[orig_idx]);
                    } else {
                        out_uvs.push([0.0, 0.0]);
                    }

                    if let Some(ref mut c_vec) = out_colors {
                        if orig_idx < self.vertex_colors.len() {
                            let c = self.vertex_colors[orig_idx];
                            c_vec.push([
                                c[2] as f32 / 255.0, // R (depuis BGRA)
                                c[1] as f32 / 255.0, // G
                                c[0] as f32 / 255.0, // B
                                c[3] as f32 / 255.0, // A
                            ]);
                        } else {
                            c_vec.push([1.0, 1.0, 1.0, 1.0]);
                        }
                    }

                    used_vertex_map.insert(orig_idx, ni);
                    ni
                };

                out_indices.push(new_idx);
            }

            let mat_id = batch.material_id as usize;
            let (blend_mode, texture_path, is_two_sided, is_unlit) = if let Some(mat) = root.materials.get(mat_id) {
                (mat.blend_mode, mat.texture_1_path.clone(), mat.is_two_sided(), mat.is_unlit())
            } else {
                (0, String::new(), false, false)
            };

            results.push(WmoBatchGeometry {
                material_id: mat_id,
                blend_mode,
                texture_path,
                is_two_sided,
                is_unlit,
                indices: out_indices,
                vertices: out_vertices,
                normals: out_normals,
                uvs: out_uvs,
                colors: out_colors,
            });
        }

        results
    }
}

/// Représente un sous-maillage découpé par batch de matériau pour la création de mesh graphique.
#[derive(Debug, Clone, PartialEq)]
pub struct WmoBatchGeometry {
    pub material_id: usize,
    pub blend_mode: u32,
    pub texture_path: String,
    pub is_two_sided: bool,
    pub is_unlit: bool,
    pub indices: Vec<u32>,
    pub vertices: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub colors: Option<Vec<[f32; 4]>>,
}

/// Trimesh de collision physique prêt pour le moteur physique ou raycasting.
#[derive(Debug, Clone, PartialEq)]
pub struct WmoCollisionTrimesh {
    pub vertices: Vec<[f32; 3]>,
    pub indices: Vec<[u32; 3]>,
    pub triangle_flags: Vec<WmoPolygonFlags>,
}

impl WmoCollisionTrimesh {
    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }

    pub fn triangle_count(&self) -> usize {
        self.indices.len()
    }

    pub fn vertex_count(&self) -> usize {
        self.vertices.len()
    }
}

// ============================================================================
// Tests unitaires
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use quest3d_mpq::MpqSet;

    #[test]
    fn test_parse_synthetic_root_wmo() {
        let mut buffer = Vec::new();

        // 1. MVER
        buffer.extend_from_slice(b"MVER");
        buffer.extend_from_slice(&4u32.to_le_bytes());
        buffer.extend_from_slice(&17u32.to_le_bytes());

        // 2. MOHD (64 bytes)
        buffer.extend_from_slice(b"MOHD");
        buffer.extend_from_slice(&64u32.to_le_bytes());
        let mut mohd = [0u8; 64];
        mohd[0..4].copy_from_slice(&1u32.to_le_bytes()); // n_materials = 1
        mohd[4..8].copy_from_slice(&1u32.to_le_bytes()); // n_groups = 1
        mohd[20..24].copy_from_slice(&1u32.to_le_bytes()); // n_doodads = 1
        mohd[24..28].copy_from_slice(&1u32.to_le_bytes()); // n_doodad_sets = 1
        mohd[32..36].copy_from_slice(&42u32.to_le_bytes()); // wmo_id = 42
        // BBox [-10, -10, 0] to [10, 10, 20]
        mohd[36..40].copy_from_slice(&(-10.0f32).to_le_bytes());
        mohd[40..44].copy_from_slice(&(-10.0f32).to_le_bytes());
        mohd[44..48].copy_from_slice(&(0.0f32).to_le_bytes());
        mohd[48..52].copy_from_slice(&(10.0f32).to_le_bytes());
        mohd[52..56].copy_from_slice(&(10.0f32).to_le_bytes());
        mohd[56..60].copy_from_slice(&(20.0f32).to_le_bytes());
        buffer.extend_from_slice(&mohd);

        // 3. MOTX
        let tex_str = b"Textures\\StoneWall.blp\0";
        buffer.extend_from_slice(b"MOTX");
        buffer.extend_from_slice(&(tex_str.len() as u32).to_le_bytes());
        buffer.extend_from_slice(tex_str);

        // 4. MOMT (64 bytes)
        buffer.extend_from_slice(b"MOMT");
        buffer.extend_from_slice(&64u32.to_le_bytes());
        let mut momt = [0u8; 64];
        momt[0..4].copy_from_slice(&WmoMaterial::FLAG_TWO_SIDED.to_le_bytes());
        momt[8..12].copy_from_slice(&WmoMaterial::BLEND_OPAQUE.to_le_bytes());
        momt[12..16].copy_from_slice(&0u32.to_le_bytes()); // texture 1 offset 0
        buffer.extend_from_slice(&momt);

        // 5. MOGN
        let group_name = b"MainHall\0";
        buffer.extend_from_slice(b"MOGN");
        buffer.extend_from_slice(&(group_name.len() as u32).to_le_bytes());
        buffer.extend_from_slice(group_name);

        // 6. MOGI (32 bytes)
        buffer.extend_from_slice(b"MOGI");
        buffer.extend_from_slice(&32u32.to_le_bytes());
        let mut mogi = [0u8; 32];
        mogi[0..4].copy_from_slice(&WmoGroupInfo::FLAG_INDOOR.to_le_bytes());
        mogi[28..32].copy_from_slice(&0i32.to_le_bytes()); // name_offset = 0 ("MainHall")
        buffer.extend_from_slice(&mogi);

        // 7. MODN
        let doodad_model = b"World\\Generic\\Doodads\\Chair.m2\0";
        buffer.extend_from_slice(b"MODN");
        buffer.extend_from_slice(&(doodad_model.len() as u32).to_le_bytes());
        buffer.extend_from_slice(doodad_model);

        // 8. MODS (32 bytes)
        buffer.extend_from_slice(b"MODS");
        buffer.extend_from_slice(&32u32.to_le_bytes());
        let mut mods = [0u8; 32];
        mods[0..7].copy_from_slice(b"Default");
        mods[20..24].copy_from_slice(&0u32.to_le_bytes()); // start 0
        mods[24..28].copy_from_slice(&1u32.to_le_bytes()); // count 1
        buffer.extend_from_slice(&mods);

        // 9. MODD (40 bytes)
        buffer.extend_from_slice(b"MODD");
        buffer.extend_from_slice(&40u32.to_le_bytes());
        let mut modd = [0u8; 40];
        modd[0..4].copy_from_slice(&0u32.to_le_bytes()); // name_offset = 0
        modd[4..8].copy_from_slice(&(1.0f32).to_le_bytes()); // pos X
        modd[8..12].copy_from_slice(&(2.0f32).to_le_bytes()); // pos Y
        modd[12..16].copy_from_slice(&(3.0f32).to_le_bytes()); // pos Z
        modd[16..20].copy_from_slice(&(0.0f32).to_le_bytes()); // quat X
        modd[20..24].copy_from_slice(&(0.0f32).to_le_bytes()); // quat Y
        modd[24..28].copy_from_slice(&(0.0f32).to_le_bytes()); // quat Z
        modd[28..32].copy_from_slice(&(1.0f32).to_le_bytes()); // quat W
        modd[32..36].copy_from_slice(&(1.0f32).to_le_bytes()); // scale
        buffer.extend_from_slice(&modd);

        let root = WmoRoot::parse(&buffer).expect("Parsing Root WMO synthétique");
        assert_eq!(root.version, 17);
        assert_eq!(root.header.n_materials, 1);
        assert_eq!(root.header.n_groups, 1);
        assert_eq!(root.header.wmo_id, 42);
        assert_eq!(root.materials.len(), 1);
        assert_eq!(root.materials[0].texture_1_path, "Textures\\StoneWall.blp");
        assert!(root.materials[0].is_two_sided());
        assert_eq!(root.group_infos.len(), 1);
        assert_eq!(root.group_infos[0].name, "MainHall");
        assert!(root.group_infos[0].is_indoor());
        assert_eq!(root.doodad_sets.len(), 1);
        assert_eq!(root.doodad_sets[0].name, "Default");
        assert_eq!(root.doodad_placements.len(), 1);
        assert_eq!(root.doodad_placements[0].model_path, "World\\Generic\\Doodads\\Chair.m2");
        assert_eq!(root.doodad_placements[0].position, [1.0, 2.0, 3.0]);

        assert_eq!(
            WmoRoot::group_filename("World\\wmo\\Buildings\\Castle.wmo", 3),
            "World\\wmo\\Buildings\\Castle_003.wmo"
        );
    }

    #[test]
    fn test_parse_synthetic_group_wmo_and_extract_collision() {
        let mut buffer = Vec::new();

        // 1. MVER
        buffer.extend_from_slice(b"MVER");
        buffer.extend_from_slice(&4u32.to_le_bytes());
        buffer.extend_from_slice(&17u32.to_le_bytes());

        // Contenu du sous-chunk MOGP
        let mut mogp_body = Vec::new();

        // MOGP Header (68 bytes)
        let mut header = [0u8; 68];
        header[8..12].copy_from_slice(&WmoGroupInfo::FLAG_INDOOR.to_le_bytes());
        mogp_body.extend_from_slice(&header);

        // MOPY (2 triangles : 1 avec collision, 1 sans collision / détail)
        mogp_body.extend_from_slice(b"MOPY");
        mogp_body.extend_from_slice(&4u32.to_le_bytes());
        mogp_body.push(WmoPolygonFlags::FLAG_COLLISION | WmoPolygonFlags::FLAG_RENDER); // Triangle 0: Collision
        mogp_body.push(0); // mat 0
        mogp_body.push(WmoPolygonFlags::FLAG_DETAIL); // Triangle 1: Pas de collision
        mogp_body.push(0); // mat 0

        // MOVI (6 indices = 2 triangles)
        mogp_body.extend_from_slice(b"MOVI");
        mogp_body.extend_from_slice(&12u32.to_le_bytes());
        // Triangle 0: sommets 0, 1, 2
        mogp_body.extend_from_slice(&0u16.to_le_bytes());
        mogp_body.extend_from_slice(&1u16.to_le_bytes());
        mogp_body.extend_from_slice(&2u16.to_le_bytes());
        // Triangle 1: sommets 2, 3, 0
        mogp_body.extend_from_slice(&2u16.to_le_bytes());
        mogp_body.extend_from_slice(&3u16.to_le_bytes());
        mogp_body.extend_from_slice(&0u16.to_le_bytes());

        // MOVT (4 sommets)
        mogp_body.extend_from_slice(b"MOVT");
        mogp_body.extend_from_slice(&48u32.to_le_bytes());
        // V0: [0, 0, 0]
        mogp_body.extend_from_slice(&0.0f32.to_le_bytes());
        mogp_body.extend_from_slice(&0.0f32.to_le_bytes());
        mogp_body.extend_from_slice(&0.0f32.to_le_bytes());
        // V1: [10, 0, 0]
        mogp_body.extend_from_slice(&10.0f32.to_le_bytes());
        mogp_body.extend_from_slice(&0.0f32.to_le_bytes());
        mogp_body.extend_from_slice(&0.0f32.to_le_bytes());
        // V2: [10, 10, 0]
        mogp_body.extend_from_slice(&10.0f32.to_le_bytes());
        mogp_body.extend_from_slice(&10.0f32.to_le_bytes());
        mogp_body.extend_from_slice(&0.0f32.to_le_bytes());
        // V3: [0, 10, 0]
        mogp_body.extend_from_slice(&0.0f32.to_le_bytes());
        mogp_body.extend_from_slice(&10.0f32.to_le_bytes());
        mogp_body.extend_from_slice(&0.0f32.to_le_bytes());

        // MONR (4 normales)
        mogp_body.extend_from_slice(b"MONR");
        mogp_body.extend_from_slice(&48u32.to_le_bytes());
        for _ in 0..4 {
            mogp_body.extend_from_slice(&0.0f32.to_le_bytes());
            mogp_body.extend_from_slice(&0.0f32.to_le_bytes());
            mogp_body.extend_from_slice(&1.0f32.to_le_bytes());
        }

        // MOTV (4 UVs)
        mogp_body.extend_from_slice(b"MOTV");
        mogp_body.extend_from_slice(&32u32.to_le_bytes());
        for _ in 0..4 {
            mogp_body.extend_from_slice(&0.0f32.to_le_bytes());
            mogp_body.extend_from_slice(&1.0f32.to_le_bytes());
        }

        // MOBA (1 batch de rendu englobant les 2 triangles)
        mogp_body.extend_from_slice(b"MOBA");
        mogp_body.extend_from_slice(&24u32.to_le_bytes());
        let mut moba = [0u8; 24];
        moba[12..16].copy_from_slice(&0u32.to_le_bytes()); // start_index = 0
        moba[16..18].copy_from_slice(&6u16.to_le_bytes()); // index_count = 6
        moba[18..20].copy_from_slice(&0u16.to_le_bytes()); // first_vertex = 0
        moba[20..22].copy_from_slice(&3u16.to_le_bytes()); // last_vertex = 3
        moba[23] = 0; // material_id = 0
        mogp_body.extend_from_slice(&moba);

        // Assemblage final du chunk MOGP englobant
        buffer.extend_from_slice(b"MOGP");
        buffer.extend_from_slice(&(mogp_body.len() as u32).to_le_bytes());
        buffer.extend_from_slice(&mogp_body);

        let group = WmoGroup::parse(&buffer).expect("Parsing WMO Group synthétique");
        assert_eq!(group.version, 17);
        assert_eq!(group.vertices.len(), 4);
        assert_eq!(group.indices.len(), 6);
        assert_eq!(group.polygons.len(), 2);
        assert_eq!(group.batches.len(), 1);

        // Extraction du trimesh de collision : seul le triangle 0 doit être extrait (3 sommets)
        let trimesh = group.extract_collision_trimesh();
        assert_eq!(trimesh.triangle_count(), 1);
        assert_eq!(trimesh.vertex_count(), 3);
        assert_eq!(trimesh.indices[0], [0, 1, 2]);
    }

    /// TSK-319 (portage Quest3Debug, ex-TSK-008) : un batch MOBA avec
    /// `material_id == 0xFF` (ou tout autre index hors plage de
    /// `WmoRoot::materials`) est un batch collision/BSP -- jamais censé être
    /// rendu. `build_batch_geometries` doit l'ignorer plutôt que produire un
    /// batch avec matériau de repli (texture vide, panneau plat blanc
    /// visible en jeu).
    #[test]
    fn test_build_batch_geometries_skips_collision_only_material_id() {
        let mut buffer = Vec::new();
        buffer.extend_from_slice(b"MVER");
        buffer.extend_from_slice(&4u32.to_le_bytes());
        buffer.extend_from_slice(&17u32.to_le_bytes());

        let mut mogp_body = Vec::new();
        let mut header = [0u8; 68];
        header[8..12].copy_from_slice(&WmoGroupInfo::FLAG_INDOOR.to_le_bytes());
        mogp_body.extend_from_slice(&header);

        mogp_body.extend_from_slice(b"MOPY");
        mogp_body.extend_from_slice(&4u32.to_le_bytes());
        mogp_body.push(WmoPolygonFlags::FLAG_COLLISION | WmoPolygonFlags::FLAG_RENDER);
        mogp_body.push(0);
        mogp_body.push(WmoPolygonFlags::FLAG_COLLISION | WmoPolygonFlags::FLAG_RENDER);
        mogp_body.push(0xFF);

        mogp_body.extend_from_slice(b"MOVI");
        mogp_body.extend_from_slice(&12u32.to_le_bytes());
        mogp_body.extend_from_slice(&0u16.to_le_bytes());
        mogp_body.extend_from_slice(&1u16.to_le_bytes());
        mogp_body.extend_from_slice(&2u16.to_le_bytes());
        mogp_body.extend_from_slice(&2u16.to_le_bytes());
        mogp_body.extend_from_slice(&3u16.to_le_bytes());
        mogp_body.extend_from_slice(&0u16.to_le_bytes());

        mogp_body.extend_from_slice(b"MOVT");
        mogp_body.extend_from_slice(&48u32.to_le_bytes());
        for v in [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [0.0, 10.0, 0.0]] {
            for c in v {
                mogp_body.extend_from_slice(&(c as f32).to_le_bytes());
            }
        }

        mogp_body.extend_from_slice(b"MONR");
        mogp_body.extend_from_slice(&48u32.to_le_bytes());
        for _ in 0..4 {
            mogp_body.extend_from_slice(&0.0f32.to_le_bytes());
            mogp_body.extend_from_slice(&0.0f32.to_le_bytes());
            mogp_body.extend_from_slice(&1.0f32.to_le_bytes());
        }

        mogp_body.extend_from_slice(b"MOTV");
        mogp_body.extend_from_slice(&32u32.to_le_bytes());
        for _ in 0..4 {
            mogp_body.extend_from_slice(&0.0f32.to_le_bytes());
            mogp_body.extend_from_slice(&1.0f32.to_le_bytes());
        }

        mogp_body.extend_from_slice(b"MOBA");
        mogp_body.extend_from_slice(&48u32.to_le_bytes());
        let mut moba0 = [0u8; 24];
        moba0[12..16].copy_from_slice(&0u32.to_le_bytes());
        moba0[16..18].copy_from_slice(&3u16.to_le_bytes());
        moba0[18..20].copy_from_slice(&0u16.to_le_bytes());
        moba0[20..22].copy_from_slice(&2u16.to_le_bytes());
        moba0[23] = 0;
        mogp_body.extend_from_slice(&moba0);
        let mut moba1 = [0u8; 24];
        moba1[12..16].copy_from_slice(&3u32.to_le_bytes());
        moba1[16..18].copy_from_slice(&3u16.to_le_bytes());
        moba1[18..20].copy_from_slice(&2u16.to_le_bytes());
        moba1[20..22].copy_from_slice(&3u16.to_le_bytes());
        moba1[23] = 0xFF;
        mogp_body.extend_from_slice(&moba1);

        buffer.extend_from_slice(b"MOGP");
        buffer.extend_from_slice(&(mogp_body.len() as u32).to_le_bytes());
        buffer.extend_from_slice(&mogp_body);

        let group = WmoGroup::parse(&buffer).expect("Parsing WMO Group synthétique");
        assert_eq!(group.batches.len(), 2);

        // TSK-945 : une entree MOLT (type omni, BGRA, position, intensite, attenuation).
        let mut molt = vec![0u8, 1, 0, 0, 40, 160, 255, 255];
        for v in [1.0f32, 2.0, 3.0, 1.5] {
            molt.extend_from_slice(&v.to_le_bytes());
        }
        molt.extend_from_slice(&[0u8; 16]);
        for v in [0.0f32, 12.0] {
            molt.extend_from_slice(&v.to_le_bytes());
        }
        let l = WmoLight::parse(&molt);
        assert_eq!(l.position, [1.0, 2.0, 3.0]);
        assert_eq!(l.intensity, 1.5);
        assert_eq!(l.attenuation_end, 12.0);
        assert!(l.use_attenuation);
        assert_eq!(l.rgb(), [1.0, 160.0 / 255.0, 40.0 / 255.0]);

        let root = WmoRoot {
            version: 17,
            lights: Vec::new(),
            header: WmoHeader { n_materials: 1, n_groups: 1, n_portals: 0, n_lights: 0, n_doodad_names: 0, n_doodad_defs: 0, n_doodad_sets: 0, ambient_color: [0; 4], wmo_id: 0, bounding_box_min: [0.0; 3], bounding_box_max: [0.0; 3], flags: 0 },
            textures: Vec::new(),
            materials: vec![WmoMaterial {
                flags: 0,
                shader: 0,
                blend_mode: 0,
                texture_1_offset: 0,
                color_1: [255, 255, 255, 255],
                flag_1: 0,
                texture_2_offset: 0,
                color_2: [0; 4],
                flag_2: 0,
                color_3: [0; 4],
                unknown: [0; 5],
                texture_1_path: "some_texture.blp".to_string(),
                texture_2_path: String::new(),
            }],
            group_infos: Vec::new(),
            group_fdids: Vec::new(),
            doodad_sets: Vec::new(),
            doodad_placements: Vec::new(),
            skybox_path: None,
            motx_raw: Vec::new(),
            mogn_raw: Vec::new(),
            modn_raw: Vec::new(),
        };

        let batches = group.build_batch_geometries(&root);
        assert_eq!(batches.len(), 1, "le batch collision-only (material_id=0xFF) ne doit pas être rendu");
        assert_eq!(batches[0].material_id, 0);
        assert_eq!(batches[0].texture_path, "some_texture.blp");
    }

    #[test]
    fn test_read_real_wotlk_wmo() {
        let wotlk_data = quest3d_mpq::chemin_du_client_de_test();
        let wotlk_enus = quest3d_mpq::chemin_enus_du_client_de_test();

        if !Path::new(wotlk_data).existe() {
            eprintln!("Dossier WotLK non trouvé sur ce poste, test réel ignoré");
            return;
        }

        let mpq_set = MpqSet::open(wotlk_data, &[wotlk_enus]).expect("Ouverture MpqSet WotLK");
        assert!(mpq_set.archive_count() > 0);

        // Liste de modèles WMO réels majeurs à tester
        let test_wmos = [
            r"World\wmo\Azeroth\Buildings\Stormwind\Stormwind.wmo",
            r"World\wmo\Azeroth\Buildings\Goldshire_Inn\Goldshire_Inn.wmo",
            r"World\wmo\Azeroth\Buildings\Human_Barracks\Barracks.wmo",
            r"World\wmo\Dungeon\AZ_Subway\Subway.wmo",
        ];

        let mut found_any = false;
        for wmo_path in &test_wmos {
            if let Some(root_bytes) = mpq_set.read(wmo_path) {
                found_any = true;
                println!("Lecture réussie de WMO Root : {} ({} octets)", wmo_path, root_bytes.len());

                let root = WmoRoot::parse(&root_bytes).expect("Parsing WmoRoot");
                println!(
                    "  -> WmoRoot : {} matériaux, {} groupes, {} doodads, {} doodad sets",
                    root.materials.len(),
                    root.group_infos.len(),
                    root.doodad_placements.len(),
                    root.doodad_sets.len()
                );

                assert_eq!(root.group_infos.len(), root.header.n_groups as usize);
                assert_eq!(root.materials.len(), root.header.n_materials as usize);

                // Test de lecture du premier groupe _000.wmo
                let group_0_path = WmoRoot::group_filename(wmo_path, 0);
                if let Some(group_bytes) = mpq_set.read(&group_0_path) {
                    println!("Lecture réussie de WMO Group : {} ({} octets)", group_0_path, group_bytes.len());
                    let group = WmoGroup::parse(&group_bytes).expect("Parsing WmoGroup");
                    println!(
                        "  -> WmoGroup 0 : {} sommets, {} indices, {} batches, {} nœuds BSP",
                        group.vertices.len(),
                        group.indices.len(),
                        group.batches.len(),
                        group.bsp_nodes.len()
                    );

                    assert!(!group.vertices.is_empty(), "Le groupe WMO doit contenir des sommets");
                    assert!(!group.indices.is_empty(), "Le groupe WMO doit contenir des indices");

                    // Test de génération des batch geometries
                    let batches_geo = group.build_batch_geometries(&root);
                    println!("  -> {} sous-maillages graphiques générés", batches_geo.len());
                    assert_eq!(batches_geo.len(), group.batches.len());

                    // Test d'extraction du trimesh de collision
                    let collision_trimesh = group.extract_collision_trimesh();
                    println!(
                        "  -> Trimesh collision extrait : {} triangles, {} sommets",
                        collision_trimesh.triangle_count(),
                        collision_trimesh.vertex_count()
                    );
                    assert!(collision_trimesh.triangle_count() > 0, "Un bâtiment doit avoir une collision");

                    // Test d'extraction BSP
                    let bsp_trimesh = group.extract_bsp_collision_trimesh();
                    println!(
                        "  -> Trimesh BSP extrait : {} triangles, {} sommets",
                        bsp_trimesh.triangle_count(),
                        bsp_trimesh.vertex_count()
                    );
                }
            }
        }

        assert!(found_any, "Au moins un WMO réel doit être trouvé dans les archives MPQ");
    }
}

#[cfg(test)]
mod tests_tsk1222 {
    use super::WmoRoot;

    fn bloc(o: &mut Vec<u8>, id: &[u8; 4], corps: &[u8]) {
        o.extend_from_slice(id);
        o.extend_from_slice(&(corps.len() as u32).to_le_bytes());
        o.extend_from_slice(corps);
    }

    /// Disposition relevee sur les WMO de Cataclysm Classic 4.4.2 (ex. FileDataID 107202) : ni `MOTX` ni
    /// `MODN`, textures de `MOMT`, doodads `MODI` et groupes `GFID` par FileDataID.
    #[test]
    fn textures_doodads_et_groupes_par_file_data_id() {
        let mut o = Vec::new();
        bloc(&mut o, b"MVER", &17u32.to_le_bytes());
        let mut mohd = vec![0u8; 64];
        mohd[4..8].copy_from_slice(&2u32.to_le_bytes()); // n_groups
        bloc(&mut o, b"MOHD", &mohd);
        let mut momt = vec![0u8; 64];
        momt[12..16].copy_from_slice(&187115u32.to_le_bytes());
        bloc(&mut o, b"MOMT", &momt);
        let mut modd = vec![0u8; 40];
        modd[0..4].copy_from_slice(&1u32.to_le_bytes()); // indice 1 dans MODI
        bloc(&mut o, b"MODD", &modd);
        bloc(&mut o, b"MODI", &[11u32, 195951].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
        bloc(&mut o, b"GFID", &[107203u32, 0].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
        let r = WmoRoot::parse(&o).unwrap();
        assert_eq!(r.materials[0].texture_1_path, "fdid:187115");
        assert_eq!(r.materials[0].texture_2_path, "", "0 = pas de texture");
        assert_eq!(r.doodad_placements[0].model_path, "fdid:195951");
        assert_eq!(r.chemin_du_groupe("fdid:107202", 0), "fdid:107203");
        assert_eq!(r.chemin_du_groupe("World\\wmo\\A.wmo", 1), "World\\wmo\\A_001.wmo", "GFID nul : nom derive");
    }
}
