//! TSK-1318 : fumee et vapeur des decors sur le GPU. `placements::spawn_placement` marque un decor
//! fumant (`DecorFumant`) ; ce module lui pose en enfant l'effet `bevy_hanabi` (une entite par emetteur,
//! simulee sur le GPU) au lieu de l'ancien emetteur processeur (une entite par particule : 20 500 a
//! Hurlevent en distance 8, TSK-1060). L'effet est cache au loin ou hors champ (socle `proximite`,
//! TSK-1316) : hanabi ne simule pas un effet invisible.

use bevy::prelude::*;

use crate::particle_vfx::{EffetDeDecor, HanabiVfxAssets, ParticleEffectKind};
use crate::proximite::{actif, Portees, ReferenceDeProximite};

/// Decor qui fume (`Smoke`) ou fume de vapeur (`Steam`).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecorFumant(pub ParticleEffectKind);

/// Decalage de l'emetteur au-dessus de l'origine du decor (celui de l'ancien emetteur processeur).
pub fn decalage(kind: ParticleEffectKind) -> Vec3 {
    match kind {
        ParticleEffectKind::Steam => Vec3::new(0.0, 0.3, 0.0),
        _ => Vec3::new(0.0, 0.4, 0.0),
    }
}

/// Toujours visible a moins de 30 m ; dans le champ jusqu'a 150 m (une colonne de fumee s'eleve
/// d'une dizaine de metres : rayon pris en compte).
pub const PORTEES_DES_FUMEES: Portees = Portees { proche: 30.0, champ: 150.0 };
const RAYON_D_UNE_FUMEE: f32 = 8.0;

pub fn attacher_les_effets_de_decor_system(
    mut commands: Commands,
    assets: Option<Res<HanabiVfxAssets>>,
    nouveaux: Query<(Entity, &DecorFumant), Added<DecorFumant>>,
) {
    let Some(assets) = assets else { return };
    for (decor, fumant) in &nouveaux {
        let Some(composants) = assets.composants_d_effet_de_decor(fumant.0, decalage(fumant.0)) else { continue };
        let effet = commands.spawn(composants).id();
        commands.entity(decor).add_child(effet);
    }
}

pub fn portee_des_effets_de_decor_system(
    reference: Res<ReferenceDeProximite>,
    mut effets: Query<(&GlobalTransform, &mut Visibility), With<EffetDeDecor>>,
) {
    for (g, mut visibilite) in &mut effets {
        let actif_avant = *visibilite != Visibility::Hidden;
        let voulu = if actif(&reference, g.translation(), RAYON_D_UNE_FUMEE, PORTEES_DES_FUMEES, actif_avant) { Visibility::Inherited } else { Visibility::Hidden };
        // `set_if_neq` : pas de changement signale (ni de visibilite recalculee) quand rien ne bouge.
        visibilite.set_if_neq(voulu);
    }
}

pub struct EffetsDeDecorPlugin;

impl Plugin for EffetsDeDecorPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, (attacher_les_effets_de_decor_system, portee_des_effets_de_decor_system));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_decor_fumant_recoit_son_effet_gpu_et_plus_d_emetteur_processeur() {
        let mut app = App::new();
        app.add_plugins((bevy::asset::AssetPlugin::default(), bevy::image::ImagePlugin::default()))
            .init_asset::<bevy_hanabi::EffectAsset>()
            .init_resource::<HanabiVfxAssets>()
            .init_resource::<ReferenceDeProximite>()
            .add_plugins(EffetsDeDecorPlugin);
        let fumee = app.world_mut().spawn((Transform::default(), DecorFumant(ParticleEffectKind::Smoke))).id();
        let vapeur = app.world_mut().spawn((Transform::default(), DecorFumant(ParticleEffectKind::Steam))).id();
        app.update();
        for (decor, kind) in [(fumee, ParticleEffectKind::Smoke), (vapeur, ParticleEffectKind::Steam)] {
            let enfants: Vec<Entity> = app.world().get::<Children>(decor).map(|c| c.iter().collect()).unwrap_or_default();
            assert_eq!(enfants.len(), 1, "{kind:?} : un seul effet");
            let e = app.world().entity(enfants[0]);
            assert_eq!(e.get::<EffetDeDecor>(), Some(&EffetDeDecor(kind)));
            assert!(e.contains::<bevy_hanabi::ParticleEffect>());
            assert_eq!(e.get::<Transform>().map(|t| t.translation), Some(decalage(kind)));
        }
        let mut emetteurs = app.world_mut().query::<&crate::particle_vfx::ParticleEmitter>();
        assert_eq!(emetteurs.iter(app.world()).count(), 0, "plus d'emetteur processeur");
    }

    #[test]
    fn un_effet_lointain_est_cache_puis_reaffiche() {
        let mut app = App::new();
        app.insert_resource(ReferenceDeProximite { position: Vec3::ZERO, avant: Vec3::NEG_Z, cos_champ: crate::proximite::cos_du_champ(1.0, 16.0 / 9.0), valide: true })
            .add_systems(Update, portee_des_effets_de_decor_system);
        let pres = app.world_mut().spawn((GlobalTransform::from_translation(Vec3::new(0.0, 0.0, -50.0)), Visibility::Inherited, EffetDeDecor(ParticleEffectKind::Smoke))).id();
        let loin = app.world_mut().spawn((GlobalTransform::from_translation(Vec3::new(0.0, 0.0, -900.0)), Visibility::Inherited, EffetDeDecor(ParticleEffectKind::Smoke))).id();
        app.update();
        assert_eq!(app.world().get::<Visibility>(pres), Some(&Visibility::Inherited));
        assert_eq!(app.world().get::<Visibility>(loin), Some(&Visibility::Hidden));
        app.world_mut().resource_mut::<ReferenceDeProximite>().position = Vec3::new(0.0, 0.0, -880.0);
        app.update();
        assert_eq!(app.world().get::<Visibility>(loin), Some(&Visibility::Inherited), "la camera s'approche : reaffiche");
    }
}
