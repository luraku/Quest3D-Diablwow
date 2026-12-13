//! Crate pure Rust de Logique Métier de Combat & Sorts WoW 3.3.5a (0% Bevy)
//! Conforme à DEC-022 / TSK-412.

pub mod schools;
pub mod totems;
pub mod archetypes;
pub mod cooldowns;
pub mod crowd_control;
pub mod mechanics;

pub use schools::*;
pub use totems::*;
pub use archetypes::*;
pub use cooldowns::*;
pub use crowd_control::*;
pub use mechanics::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_spell_schools_deduction() {
        assert_eq!(deduce_spell_school(133), SpellSchool::Fire); // Boule de feu
        assert_eq!(deduce_spell_school(116), SpellSchool::Frost); // Éclair de givre
        assert_eq!(deduce_spell_school(686), SpellSchool::Shadow); // Trait de l'ombre
        assert_eq!(deduce_spell_school(2050), SpellSchool::Holy); // Soins inférieurs
        assert_eq!(deduce_spell_school(403), SpellSchool::Nature); // Éclair chaman
        assert_eq!(deduce_spell_school(5143), SpellSchool::Arcane); // Projectiles arcanes
        assert_eq!(deduce_spell_school(78), SpellSchool::Physical); // Frappe héroïque

        assert!(is_lightning_spell(403));
        assert!(is_lightning_spell(421));
        assert!(!is_lightning_spell(133));
        assert!(!is_lightning_spell(5176)); // Wrath / Colère druide (nature non-éclair)
    }

    #[test]
    fn test_archetypes_classification() {
        let charge = classify_spell_archetype(100);
        assert!(charge.is_rush());
        assert_eq!(charge.school(), SpellSchool::Physical);

        let blink = classify_spell_archetype(1953);
        assert!(blink.is_blink());

        let blizzard = classify_spell_archetype(10);
        assert!(blizzard.is_ground_aoe());
        assert_eq!(blizzard.school(), SpellSchool::Frost);

        let heal_wave = classify_spell_archetype(331);
        assert_eq!(heal_wave, SpellVisualArchetype::DirectTargetHeal { school: SpellSchool::Nature });

        let earth_totem = classify_spell_archetype(8071);
        assert!(earth_totem.is_totem());
        assert_eq!(earth_totem.school(), SpellSchool::Nature);

        let water_totem = classify_spell_archetype(5394);
        assert!(water_totem.is_totem());
        assert_eq!(water_totem.school(), SpellSchool::Frost);
    }

    #[test]
    fn test_totem_definitions() {
        assert_eq!(TotemElement::Earth.display_id(), 4587);
        assert_eq!(TotemElement::Fire.display_id(), 4588);
        assert_eq!(TotemElement::Water.display_id(), 4589);
        assert_eq!(TotemElement::Air.display_id(), 4590);

        assert_eq!(TotemElement::Earth.m2_model_path(), r"Spells\Totem_Earth.m2");
        assert_eq!(TotemElement::Water.m2_model_path(), r"Spells\Totem_Water.m2");
    }

    #[test]
    fn test_cooldown_tracker() {
        let mut tracker = SpellCooldownTracker::new();
        assert!(!tracker.is_on_cooldown(133));

        // Déclenche un sort avec GCD
        tracker.trigger_cooldown(133, 6.0, true);
        assert!(tracker.is_on_cooldown(133));
        assert!(tracker.is_on_cooldown(116)); // bloqué par le GCD

        // Tick 1.0s
        tracker.tick(1.0);
        assert_eq!(tracker.get_remaining(133).unwrap().0, 5.0);
        assert!(tracker.is_on_cooldown(116)); // GCD encore actif (0.5s restant)

        // Tick encore 0.6s -> GCD expiré
        tracker.tick(0.6);
        assert!(!tracker.is_on_cooldown(116));
        assert!(tracker.is_on_cooldown(133)); // 4.4s restantes
    }

    #[test]
    fn test_crowd_control_tracker() {
        let mut cc = CrowdControlTracker::new();
        assert!(!cc.is_movement_locked());
        assert!(!cc.is_action_locked());

        cc.apply_cc(CrowdControlKind::Stun, 4.0, "Coup bas");
        assert!(cc.is_movement_locked());
        assert!(cc.is_action_locked());

        cc.tick(2.0);
        assert!(cc.is_movement_locked());

        cc.tick(2.1);
        assert!(!cc.is_movement_locked());
        assert!(!cc.is_action_locked());
    }

    #[test]
    fn test_mechanics_math() {
        let p1 = glam::Vec3::new(0.0, 0.0, 0.0);
        let p2 = glam::Vec3::new(10.0, 0.0, 0.0);
        assert!(is_in_range_3d(p1, p2, 15.0));
        assert!(!is_in_range_3d(p1, p2, 5.0));

        let armor_red = calculate_armor_reduction(1000.0, 80);
        assert!(armor_red > 0.0 && armor_red < 0.75);
    }
}
