use quest3d_formats::blp::BlpImage;
use quest3d_mpq::MpqSet;
use serde::{Deserialize, Serialize};

use crate::indices::{CharSectionsIndex, ItemDisplayInfoIndex};
use crate::types::{CharacterAppearance, EquipmentDisplays, Personnalisation};

pub const CANVAS_WIDTH: u32 = 512;
pub const CANVAS_HEIGHT: u32 = 512;

/// Définition d'une région rectangulaire dans l'atlas 512x512
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtlasRegion {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

pub const REGION_ARM_UPPER: AtlasRegion = AtlasRegion { x: 0, y: 0, w: 256, h: 128 };
pub const REGION_ARM_LOWER: AtlasRegion = AtlasRegion { x: 0, y: 128, w: 256, h: 128 };
pub const REGION_HAND: AtlasRegion = AtlasRegion { x: 0, y: 256, w: 256, h: 64 };
pub const REGION_FACE_UPPER: AtlasRegion = AtlasRegion { x: 0, y: 320, w: 256, h: 64 };
pub const REGION_FACE_LOWER: AtlasRegion = AtlasRegion { x: 0, y: 384, w: 256, h: 128 };
pub const REGION_TORSO_UPPER: AtlasRegion = AtlasRegion { x: 256, y: 0, w: 256, h: 128 };
pub const REGION_TORSO_LOWER: AtlasRegion = AtlasRegion { x: 256, y: 128, w: 256, h: 64 };
pub const REGION_LEG_UPPER: AtlasRegion = AtlasRegion { x: 256, y: 192, w: 256, h: 128 };
pub const REGION_LEG_LOWER: AtlasRegion = AtlasRegion { x: 256, y: 320, w: 256, h: 128 };
pub const REGION_FOOT: AtlasRegion = AtlasRegion { x: 256, y: 448, w: 256, h: 64 };

pub const ITEM_COMPONENT_DIRS: [&str; 8] = [
    "ArmUpperTexture",
    "ArmLowerTexture",
    "HandTexture",
    "TorsoUpperTexture",
    "TorsoLowerTexture",
    "LegUpperTexture",
    "LegLowerTexture",
    "FootTexture",
];

pub const ITEM_REGIONS: [AtlasRegion; 8] = [
    REGION_ARM_UPPER,
    REGION_ARM_LOWER,
    REGION_HAND,
    REGION_TORSO_UPPER,
    REGION_TORSO_LOWER,
    REGION_LEG_UPPER,
    REGION_LEG_LOWER,
    REGION_FOOT,
];

fn underwear_region_for_path(path: &str) -> Option<AtlasRegion> {
    let lower = path.to_ascii_lowercase();
    if lower.contains("pelvis") {
        Some(REGION_LEG_UPPER)
    } else if lower.contains("torso") {
        Some(REGION_TORSO_UPPER)
    } else {
        None
    }
}

/// Décode un fichier BLP en buffer RGBA8 (largeur * hauteur * 4 octets)
fn decode_blp_image(bytes: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    BlpImage::parse(bytes).ok().map(|img| {
        let rgba = img.decode_rgba8();
        (rgba, img.width, img.height)
    })
}

fn strip_magenta_key(rgba: &mut [u8]) {
    for px in rgba.as_chunks_mut::<4>().0 {
        let (r, g, b) = (px[0] as i32, px[1] as i32, px[2] as i32);
        let is_magenta = r >= 170 && b >= 170 && g <= 120 && r >= g + 70 && b >= g + 70 && (r - b).abs() <= 96;
        if is_magenta {
            px[3] = 0;
        }
    }
}

/// Fusionne (alpha compositing) une image source sur un rectangle de l'image de destination.
pub fn blend_texture_rect(
    dst: &mut [u8],
    dst_w: u32,
    dst_h: u32,
    src: &[u8],
    src_w: u32,
    src_h: u32,
    rect: AtlasRegion,
) {
    if src_w == 0 || src_h == 0 || rect.w == 0 || rect.h == 0 {
        return;
    }

    let end_x = (rect.x + rect.w).min(dst_w);
    let end_y = (rect.y + rect.h).min(dst_h);

    for dy in rect.y..end_y {
        let sy = ((dy - rect.y) * src_h / rect.h).min(src_h - 1);
        for dx in rect.x..end_x {
            let sx = ((dx - rect.x) * src_w / rect.w).min(src_w - 1);

            let src_idx = ((sy * src_w + sx) * 4) as usize;
            let dst_idx = ((dy * dst_w + dx) * 4) as usize;

            if src_idx + 3 >= src.len() || dst_idx + 3 >= dst.len() {
                continue;
            }

            let sr = src[src_idx] as f32;
            let sg = src[src_idx + 1] as f32;
            let sb = src[src_idx + 2] as f32;
            let sa = src[src_idx + 3] as f32 / 255.0;

            if sa <= 0.001 {
                continue;
            }

            if sa >= 0.999 {
                dst[dst_idx] = src[src_idx];
                dst[dst_idx + 1] = src[src_idx + 1];
                dst[dst_idx + 2] = src[src_idx + 2];
                dst[dst_idx + 3] = 255;
                continue;
            }

            let dr = dst[dst_idx] as f32;
            let dg = dst[dst_idx + 1] as f32;
            let db = dst[dst_idx + 2] as f32;
            let da = dst[dst_idx + 3] as f32 / 255.0;

            let out_a = sa + da * (1.0 - sa);
            if out_a > 0.0001 {
                let out_r = ((sr * sa + dr * da * (1.0 - sa)) / out_a).round().clamp(0.0, 255.0) as u8;
                let out_g = ((sg * sa + dg * da * (1.0 - sa)) / out_a).round().clamp(0.0, 255.0) as u8;
                let out_b = ((sb * sa + db * da * (1.0 - sa)) / out_a).round().clamp(0.0, 255.0) as u8;
                let out_alpha = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;

                dst[dst_idx] = out_r;
                dst[dst_idx + 1] = out_g;
                dst[dst_idx + 2] = out_b;
                dst[dst_idx + 3] = out_alpha;
            }
        }
    }
}

/// Buffer RGBA 512x512 brut représentant l'atlas de texture d'un personnage
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RawRgbaAtlas {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl Default for RawRgbaAtlas {
    fn default() -> Self {
        Self::new(CANVAS_WIDTH, CANVAS_HEIGHT)
    }
}

impl RawRgbaAtlas {
    pub fn new(width: u32, height: u32) -> Self {
        let size = (width * height * 4) as usize;
        Self {
            width,
            height,
            data: vec![0u8; size],
        }
    }

    pub fn blit_rect(&mut self, src_rgba: &[u8], src_w: u32, src_h: u32, region: AtlasRegion) {
        blend_texture_rect(&mut self.data, self.width, self.height, src_rgba, src_w, src_h, region);
    }
}

pub fn composite_player_atlas(
    mpq: &MpqSet,
    char_sections: &CharSectionsIndex,
    item_display: &ItemDisplayInfoIndex,
    appearance: &CharacterAppearance,
    equipped_displays: &EquipmentDisplays,
) -> Option<RawRgbaAtlas> {
    let resolved = char_sections.resolve(appearance.personnalisation());

    let mut atlas = RawRgbaAtlas::new(CANVAS_WIDTH, CANVAS_HEIGHT);

    // 1. Peau de base
    if !resolved.body_skin.is_empty() {
        if let Some(bytes) = mpq.read(&resolved.body_skin) {
            if let Some((skin_data, skin_w, skin_h)) = decode_blp_image(&bytes) {
                atlas.blit_rect(&skin_data, skin_w, skin_h, AtlasRegion { x: 0, y: 0, w: CANVAS_WIDTH, h: CANVAS_HEIGHT });
            }
        }
    }

    // 2. Visage
    if !resolved.face_lower.is_empty() {
        if let Some(bytes) = mpq.read(&resolved.face_lower) {
            if let Some((face_data, w, h)) = decode_blp_image(&bytes) {
                atlas.blit_rect(&face_data, w, h, REGION_FACE_LOWER);
            }
        }
    }
    if !resolved.face_upper.is_empty() {
        if let Some(bytes) = mpq.read(&resolved.face_upper) {
            if let Some((face_data, w, h)) = decode_blp_image(&bytes) {
                atlas.blit_rect(&face_data, w, h, REGION_FACE_UPPER);
            }
        }
    }

    // 3. Pilosité faciale
    if !resolved.facial_hair_lower.is_empty() {
        if let Some(bytes) = mpq.read(&resolved.facial_hair_lower) {
            if let Some((mut fac_data, w, h)) = decode_blp_image(&bytes) {
                strip_magenta_key(&mut fac_data);
                atlas.blit_rect(&fac_data, w, h, REGION_FACE_LOWER);
            }
        }
    }
    if !resolved.facial_hair_upper.is_empty() {
        if let Some(bytes) = mpq.read(&resolved.facial_hair_upper) {
            if let Some((mut fac_data, w, h)) = decode_blp_image(&bytes) {
                strip_magenta_key(&mut fac_data);
                atlas.blit_rect(&fac_data, w, h, REGION_FACE_UPPER);
            }
        }
    }

    // 4. Sous-vêtements
    for uw_path in &resolved.underwear {
        if let Some(bytes) = mpq.read(uw_path) {
            if let Some((mut uw_data, w, h)) = decode_blp_image(&bytes) {
                strip_magenta_key(&mut uw_data);
                let region = underwear_region_for_path(uw_path)
                    .unwrap_or(AtlasRegion { x: 0, y: 0, w: CANVAS_WIDTH, h: CANVAS_HEIGHT });
                atlas.blit_rect(&uw_data, w, h, region);
            }
        }
    }

    // 5. Armures 2D (ordre de superposition WoW : chemise, poignets, jambes, bottes, torse, ceinture, gants, tabard)
    const SLOT_ORDER: [usize; 8] = [3, 8, 6, 7, 4, 5, 9, 18];
    for &slot in &SLOT_ORDER {
        if slot >= equipped_displays.len() {
            continue;
        }
        if let Some(disp_id) = equipped_displays[slot] {
            if let Some(textures) = item_display.get_textures(disp_id) {
                for (comp_idx, tex_base) in textures.iter().enumerate() {
                    if tex_base.is_empty() || comp_idx >= ITEM_COMPONENT_DIRS.len() {
                        continue;
                    }
                    let dir = ITEM_COMPONENT_DIRS[comp_idx];
                    let gender_prefix = if appearance.gender == 1 { "F" } else { "M" };
                    let candidats = quest3d_mpq::chemins_d_objet(tex_base, |n| {
                        ["_".to_string() + gender_prefix, "_U".to_string(), String::new()].iter().map(|s| format!(r"Item\TextureComponents\{dir}\{n}{s}.blp")).collect()
                    });
                    let bytes_opt = candidats.iter().find_map(|c| mpq.read(c));

                    if let Some(bytes) = bytes_opt {
                        if let Some((arm_data, w, h)) = decode_blp_image(&bytes) {
                            atlas.blit_rect(&arm_data, w, h, ITEM_REGIONS[comp_idx]);
                        }
                    }
                }
            }
        }
    }

    Some(atlas)
}

pub fn composite_npc_atlas(
    mpq: &MpqSet,
    char_sections: &CharSectionsIndex,
    item_display: &ItemDisplayInfoIndex,
    p: Personnalisation,
    equipped_displays: &[Option<u32>],
) -> Option<RawRgbaAtlas> {
    let mut equip = [None; 19];
    for (i, d) in equipped_displays.iter().enumerate().take(19) {
        equip[i] = *d;
    }
    let appearance = CharacterAppearance {
        name: "NPC".to_string(),
        race: p.race,
        gender: p.sexe,
        skin: p.peau,
        face: p.visage,
        hair_style: p.coiffure,
        hair_color: p.couleur_cheveux,
        facial_hair: p.pilosite,
        class: 0,
        initial_equipment: [(0, 0); 23],
    };
    composite_player_atlas(mpq, char_sections, item_display, &appearance, &equip)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_raw_rgba_atlas_blitting() {
        let mut atlas = RawRgbaAtlas::new(512, 512);
        assert_eq!(atlas.data.len(), 512 * 512 * 4);

        let src_pixel = [255u8, 0, 0, 255]; // Red opaque
        atlas.blit_rect(&src_pixel, 1, 1, AtlasRegion { x: 0, y: 0, w: 10, h: 10 });

        // First pixel should now be red
        assert_eq!(atlas.data[0], 255);
        assert_eq!(atlas.data[1], 0);
        assert_eq!(atlas.data[2], 0);
        assert_eq!(atlas.data[3], 255);
    }
}

