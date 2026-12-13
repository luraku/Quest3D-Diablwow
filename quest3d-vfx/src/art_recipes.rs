use bevy::prelude::*;
use quest3d_combat::{deduce_spell_school, SpellSchool};
use crate::color_ext::SpellSchoolColorExt;

/// Profil de pulsation / animation de l'éclairage dynamique associé à un sort (TSK-506 / Lot E).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LightPulsation {
    /// S'estompe progressivement jusqu'à l'extinction du VFX.
    FadeOut,
    /// Flash lumineux bref au départ puis atténuation rapide (ex: Boule de feu, Éclair).
    FlashAndFade,
    /// Pulsation harmonique continue (ex: sorts canalisés, Drain de vie, soins HoT).
    Pulse,
    /// Intensité constante maintenue sur toute la durée (ex: auras, zones au sol).
    Sustained,
}

/// Recette artistique définissant la signature visuelle et l'éclairage d'un sort (TSK-506 / Lot E).
#[derive(Debug, Clone)]
pub struct SpellArtRecipe {
    /// Nom de la famille ou du sort pilote.
    pub name: &'static str,
    /// Couleur de la source lumineuse dynamique.
    pub light_color: Color,
    /// Intensité lumineuse nominale en lumens.
    pub light_intensity: f32,
    /// Rayon d'éclairage en mètres.
    pub light_range: f32,
    /// Comportement temporel de la lumière.
    pub pulsation: LightPulsation,
    /// Facteur d'échelle additionnel pour les émetteurs ou maillages.
    pub visual_scale: f32,
    /// Description de la signature artistique selon TSK-501 §5.3.
    pub artistic_description: &'static str,
}

impl Default for SpellArtRecipe {
    fn default() -> Self {
        Self {
            name: "Générique",
            light_color: Color::srgb(1.0, 0.9, 0.7),
            light_intensity: 25_000.0,
            light_range: 5.5,
            pulsation: LightPulsation::FadeOut,
            visual_scale: 1.0,
            artistic_description: "Effet générique basé sur l'école de magie.",
        }
    }
}

/// Résout la recette artistique d'un sort donné (sorts pilotes prioritaires TSK-501 §5.3 ou dérivation par école).
pub fn get_spell_art_recipe(spell_id: u32) -> SpellArtRecipe {
    match spell_id {
        // Boule de feu (133) : Accumulation aux mains, braises aspirées, flash au départ, lumière chaude pulsée
        133 | 143 | 145 | 3154 | 8437 | 8438 | 8439 | 10148 | 10149 | 10150 | 10151 | 25306 | 27070 | 38692 | 42832 | 42833 => {
            SpellArtRecipe {
                name: "Boule de feu",
                light_color: Color::srgb(1.0, 0.45, 0.08),
                light_intensity: 55_000.0,
                light_range: 8.0,
                pulsation: LightPulsation::FlashAndFade,
                visual_scale: 1.15,
                artistic_description: "Noyau incandescent allongé, enveloppe turbulente, éclat radial et lumière chaude pulsée.",
            }
        }
        // Éclair de givre (116) : Cristallisation et anneaux froids aux attaches, pointe de glace, reflets froids
        116 | 205 | 837 | 7322 | 8406 | 8407 | 8408 | 10179 | 10180 | 10181 | 25304 | 27071 | 27072 | 38697 | 42841 | 42842 => {
            SpellArtRecipe {
                name: "Éclair de givre",
                light_color: Color::srgb(0.25, 0.75, 1.0),
                light_intensity: 40_000.0,
                light_range: 7.0,
                pulsation: LightPulsation::FadeOut,
                visual_scale: 1.05,
                artistic_description: "Pointe de glace lisible, brume scintillante, fragments au contact et reflets froids.",
            }
        }
        // Éclat lunaire (8921) : Accent instantané, pilier de lumière céleste texturé M2, scintillements
        8921 | 8924 | 8925 | 8926 | 8927 | 8928 | 8929 | 9833 | 9834 | 9835 | 26987 | 26988 | 48463 | 48464 => {
            SpellArtRecipe {
                name: "Éclat lunaire",
                light_color: Color::srgb(0.60, 0.85, 1.0),
                light_intensity: 65_000.0,
                light_range: 9.0,
                pulsation: LightPulsation::FlashAndFade,
                visual_scale: 1.1,
                artistic_description: "Pilier lunaire texturé M2 descendant, anneau d'impact et éclairage céleste bref.",
            }
        }
        // Soins : Vague de soins (331) / Récupération (774) / Soins rapides
        331 | 332 | 547 | 10466 | 10467 | 10468 | 25357 | 25391 | 25396 | 49272 | 49273 |
        774 | 1058 | 1430 | 2090 | 2091 | 3627 | 8910 | 9839 | 9840 | 9841 | 25299 | 26981 | 26982 | 48440 | 48441 => {
            SpellArtRecipe {
                name: "Soin bienveillant",
                light_color: Color::srgb(0.95, 0.88, 0.35),
                light_intensity: 45_000.0,
                light_range: 7.5,
                pulsation: LightPulsation::Pulse,
                visual_scale: 1.0,
                artistic_description: "Flux ascendant enveloppant, spirales scintillantes d'or et aura bienveillante.",
            }
        }
        // Drain de vie (689) : Lien continu, pulsations sombres
        689 | 699 | 709 | 7651 | 11699 | 11700 | 27219 | 27220 | 47855 | 47856 => {
            SpellArtRecipe {
                name: "Drain de vie",
                light_color: Color::srgb(0.65, 0.12, 0.85),
                light_intensity: 35_000.0,
                light_range: 6.5,
                pulsation: LightPulsation::Pulse,
                visual_scale: 1.0,
                artistic_description: "Lien continu d'énergie d'ombre, pulsations de drainage et canalisation sombre.",
            }
        }
        // Éclair (403) / Chaîne d'éclairs : Arc segmenté, flashs vifs
        403 | 529 | 548 | 915 | 943 | 6041 | 10391 | 10392 | 15207 | 15208 | 25448 | 25449 | 49237 | 49238 => {
            SpellArtRecipe {
                name: "Foudre / Éclair",
                light_color: Color::srgb(0.40, 0.90, 1.0),
                light_intensity: 70_000.0,
                light_range: 9.5,
                pulsation: LightPulsation::FlashAndFade,
                visual_scale: 1.0,
                artistic_description: "Arc segmenté électrique cyan vif, flashs successifs et branches conductrices.",
            }
        }
        // Blizzard (10) : Précipitations glacées au sol
        10 | 6141 | 8427 | 10185 | 10186 | 10187 | 27078 | 42939 | 42940 => {
            SpellArtRecipe {
                name: "Blizzard",
                light_color: Color::srgb(0.30, 0.70, 0.95),
                light_intensity: 50_000.0,
                light_range: 12.0,
                pulsation: LightPulsation::Sustained,
                visual_scale: 1.2,
                artistic_description: "Volume de précipitation glacial étendu, fragments de glace et bordure délimitée.",
            }
        }
        // Repli par école de magie
        _ => {
            let school = deduce_spell_school(spell_id);
            let color = school.bevy_color();
            let (name, intensity, range, pulsation, desc) = match school {
                SpellSchool::Fire => ("Feu générique", 45_000.0, 7.5, LightPulsation::FlashAndFade, "Éclat de flammes et lumière incandescente."),
                SpellSchool::Frost => ("Givre générique", 35_000.0, 6.5, LightPulsation::FadeOut, "Fraîcheur cristalline et lueur cyanée."),
                SpellSchool::Holy => ("Sacré générique", 45_000.0, 7.5, LightPulsation::Pulse, "Rayonnement doré et bénédiction scintillante."),
                SpellSchool::Shadow => ("Ombre générique", 30_000.0, 6.0, LightPulsation::Pulse, "Volutes ténébreuses et brume violette."),
                SpellSchool::Nature => ("Nature générique", 35_000.0, 6.5, LightPulsation::FadeOut, "Énergie sylvestre et étincelles émeraudes."),
                SpellSchool::Arcane => ("Arcanes générique", 40_000.0, 7.0, LightPulsation::FadeOut, "Concentration arcanique pourpre et spirales."),
                _ => ("Physique / Neutre", 20_000.0, 5.0, LightPulsation::FadeOut, "Impact matériel et étincelles cinétiques."),
            };
            SpellArtRecipe {
                name,
                light_color: color,
                light_intensity: intensity,
                light_range: range,
                pulsation,
                visual_scale: 1.0,
                artistic_description: desc,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pilot_spells_resolve_distinct_art_recipes() {
        let fireball = get_spell_art_recipe(133);
        assert_eq!(fireball.name, "Boule de feu");
        assert_eq!(fireball.pulsation, LightPulsation::FlashAndFade);
        assert!(fireball.light_intensity >= 50_000.0);

        let frostbolt = get_spell_art_recipe(116);
        assert_eq!(frostbolt.name, "Éclair de givre");
        assert_eq!(frostbolt.pulsation, LightPulsation::FadeOut);

        let moonfire = get_spell_art_recipe(8921);
        assert_eq!(moonfire.name, "Éclat lunaire");

        let heal = get_spell_art_recipe(331);
        assert_eq!(heal.name, "Soin bienveillant");
        assert_eq!(heal.pulsation, LightPulsation::Pulse);

        let drain = get_spell_art_recipe(689);
        assert_eq!(drain.name, "Drain de vie");
        assert_eq!(drain.pulsation, LightPulsation::Pulse);

        let blizzard = get_spell_art_recipe(10);
        assert_eq!(blizzard.name, "Blizzard");
        assert_eq!(blizzard.pulsation, LightPulsation::Sustained);
    }

    #[test]
    fn generic_fallback_matches_spell_school() {
        let unknown_fire = get_spell_art_recipe(999_999);
        assert!(unknown_fire.light_intensity > 0.0);
    }
}
