use bevy::prelude::*;
use quest3d_combat::{SpellSchool, TotemElement};

pub trait SpellSchoolColorExt {
    fn bevy_color(&self) -> Color;
    fn color(&self) -> Color {
        self.bevy_color()
    }
}

impl SpellSchoolColorExt for SpellSchool {
    fn bevy_color(&self) -> Color {
        let rgb = self.color_rgb_f32();
        Color::srgb(rgb[0], rgb[1], rgb[2])
    }
}

pub trait TotemElementColorExt {
    fn bevy_color(&self) -> Color;
    fn color(&self) -> Color {
        self.bevy_color()
    }
}

impl TotemElementColorExt for TotemElement {
    fn bevy_color(&self) -> Color {
        let rgb = self.color_rgb_f32();
        Color::srgb(rgb[0], rgb[1], rgb[2])
    }
}
