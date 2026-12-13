use glam::Vec3;
use serde::{Deserialize, Serialize};
use crate::schools::SpellSchool;

/// Famille élémentaire des totems Chaman (TSK-411 / DEC-022)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TotemElement {
    Earth,
    Fire,
    Water,
    Air,
}

impl TotemElement {
    pub fn name(&self) -> &'static str {
        match self {
            TotemElement::Earth => "Terre",
            TotemElement::Fire => "Feu",
            TotemElement::Water => "Eau",
            TotemElement::Air => "Air",
        }
    }

    pub fn display_id(&self) -> u32 {
        match self {
            TotemElement::Earth => 4587,
            TotemElement::Fire => 4588,
            TotemElement::Water => 4589,
            TotemElement::Air => 4590,
        }
    }

    pub fn m2_model_path(&self) -> &'static str {
        match self {
            TotemElement::Earth => r"Spells\Totem_Earth.m2",
            TotemElement::Fire => r"Spells\Totem_Fire.m2",
            TotemElement::Water => r"Spells\Totem_Water.m2",
            TotemElement::Air => r"Spells\Totem_Air.m2",
        }
    }

    pub fn offset_local(&self) -> Vec3 {
        match self {
            TotemElement::Earth => Vec3::new(-0.85, 0.0, -0.65),
            TotemElement::Fire => Vec3::new(0.85, 0.0, -0.65),
            TotemElement::Water => Vec3::new(-0.85, 0.0, 0.65),
            TotemElement::Air => Vec3::new(0.85, 0.0, 0.65),
        }
    }

    pub fn color_rgb_f32(&self) -> [f32; 3] {
        match self {
            TotemElement::Earth => [0.65, 0.45, 0.20],
            TotemElement::Fire => [1.0, 0.35, 0.05],
            TotemElement::Water => [0.20, 0.60, 1.0],
            TotemElement::Air => [0.85, 0.95, 1.0],
        }
    }

    pub fn school(&self) -> SpellSchool {
        match self {
            TotemElement::Earth | TotemElement::Air => SpellSchool::Nature,
            TotemElement::Fire => SpellSchool::Fire,
            TotemElement::Water => SpellSchool::Frost,
        }
    }
}
