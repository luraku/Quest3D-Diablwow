use bevy::prelude::*;
use bevy_hanabi::HanabiPlugin;
use crate::particles::{
    update_particle_emitters_system, update_particles_system, ParticleVfxAssets,
};
use crate::hanabi_effects::HanabiVfxAssets;
use crate::projectiles::{
    update_spell_impacts_system, update_spell_projectiles_system,
};
use crate::ground_aoe::update_ground_aoe_system;
use crate::fct::{floating_combat_text_ui_system, FloatingTextManager};
use crate::auras::update_totem_shockwaves_system;
use crate::lightning::update_lightning_arcs_system;
use crate::spell_visual::SpellVisualRuntimePlugin;

/// Plugin Bevy centralisant tous les effets visuels de combat, sorts, projectiles, particules et FCT
pub struct CombatVfxPlugin;

impl Plugin for CombatVfxPlugin {
    fn build(&self, app: &mut App) {
        // TSK-447 : HanabiPlugin peut déjà être enregistré par l'application hôte
        // (ex. src/bin/vfx_preview.rs) -- ne l'ajoute que s'il ne l'est pas encore,
        // Bevy refusant un plugin dupliqué.
        if !app.is_plugin_added::<HanabiPlugin>() {
            app.add_plugins(HanabiPlugin);
        }

        app.init_resource::<FloatingTextManager>()
            .init_resource::<ParticleVfxAssets>()
            .init_resource::<HanabiVfxAssets>()
            .add_plugins(SpellVisualRuntimePlugin)
            .add_systems(
                Update,
                (
                    update_particle_emitters_system,
                    update_particles_system,
                    update_spell_projectiles_system,
                    update_spell_impacts_system,
                    update_lightning_arcs_system,
                    update_ground_aoe_system,
                    update_totem_shockwaves_system,
                    floating_combat_text_ui_system,
                ),
            );
    }
}
