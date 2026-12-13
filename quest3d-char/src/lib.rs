//! `quest3d-char` — Logique métier de composition d'atlas et de géosets WoW 3.3.5a (100% agnostique de Bevy) :
//! - Atlas composite de textures 512x512 en RGBA brut (`RawRgbaAtlas`).
//! - Indexation DBC `CharSections.dbc`, `ItemDisplayInfo.dbc`.
//! - Filtrage officiel des géosets `CharHairGeosets.dbc`, `CharacterFacialHairStyles.dbc`, `HelmetGeosetVisData.dbc`.
//! - Blitting et superposition officielle d'armures / sous-vêtements.

pub mod atlas;
pub mod filter;
pub mod geosets;
pub mod indices;
pub mod types;

#[cfg(test)]
mod empreintes;

pub use atlas::{AtlasRegion, RawRgbaAtlas, CANVAS_HEIGHT, CANVAS_WIDTH};
pub use filter::{belt_geoset_for, geosets_d_equipement, should_render_geoset, GeosetContext, GeosetsDEquipement};
pub use geosets::{geoset_100_du_modele, CharGeosetIndex};
pub use indices::{CharSectionsIndex, ItemDisplayInfoIndex, ResolvedCharSections};
pub use types::{CharacterAppearance, EquipmentDisplays, Personnalisation};

use quest3d_mpq::MpqSet;

/// Compose un atlas de texture 512x512 pour un joueur
pub fn build_character_composite_atlas(
    mpq: &MpqSet,
    char_sections: &CharSectionsIndex,
    item_display: &ItemDisplayInfoIndex,
    appearance: &CharacterAppearance,
    equipped_displays: &EquipmentDisplays,
) -> Option<RawRgbaAtlas> {
    atlas::composite_player_atlas(mpq, char_sections, item_display, appearance, equipped_displays)
}

/// Compose un atlas de texture 512x512 pour un PNJ humanoïde
pub fn build_npc_composite_atlas(
    mpq: &MpqSet,
    char_sections: &CharSectionsIndex,
    item_display: &ItemDisplayInfoIndex,
    personnalisation: Personnalisation,
    equipped_displays: &[Option<u32>],
) -> Option<RawRgbaAtlas> {
    atlas::composite_npc_atlas(mpq, char_sections, item_display, personnalisation, equipped_displays)
}
