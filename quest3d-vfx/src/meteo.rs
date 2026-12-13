//! TSK-1322 : effets de meteo simules sur le GPU (`bevy_hanabi`). Avant, la pluie, la neige et l'orage
//! creaient une entite par goutte ou flocon a chaque image (`particle_vfx::update_weather_particles_system`,
//! jusqu'a ~2 000 entites, cadence dependante des images par seconde). Ici, une entite par effet ; le debit
//! suit l'intensite de la meteo (`EffectSpawner`), les particules vivent dans le monde (elles ne suivent pas
//! la camera une fois emises). Le brouillard et le voile des tempetes de sable passent par le brouillard
//! de distance (shader), dans `sky.rs`.

use bevy::prelude::*;
use bevy_hanabi::prelude::*;

use crate::hanabi_effects::ROUND_MASK_SLOT;

/// Les effets de meteo dessines par particules.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EffetMeteo {
    Pluie,
    PluieBattante,
    Orage,
    Neige,
    TempeteDeNeige,
    TempeteDeSable,
    Tornade,
    /// TSK-1341 : neige abondante en rafales, pres de la camera (la brume ferme la vue a ~30 m).
    TempeteBlanche,
}

impl EffetMeteo {
    pub const TOUS: [EffetMeteo; 8] =
        [Self::Pluie, Self::PluieBattante, Self::Orage, Self::Neige, Self::TempeteDeNeige, Self::TempeteDeSable, Self::Tornade, Self::TempeteBlanche];

    /// Particules emises par seconde a intensite 1. Pluie, neige et orage : le debit de l'ancien chemin
    /// processeur (22, 12 et 35 par image a 60 images/s).
    pub fn debit_max(self) -> f32 {
        match self {
            Self::Pluie => 1320.0,
            Self::PluieBattante => 2600.0,
            Self::Orage => 2100.0,
            Self::Neige => 720.0,
            Self::TempeteDeNeige => 2400.0,
            Self::TempeteDeSable => 900.0,
            Self::Tornade => 700.0,
            Self::TempeteBlanche => 6000.0,
        }
    }

    /// Duree de vie maximale d'une particule (s) : capacite de l'effet et delai avant de le retirer.
    pub fn vie_max(self) -> f32 {
        self.parametres().vie.1
    }

    /// La tornade est posee dans le monde (devant la camera a son apparition) ; les autres suivent la camera.
    pub fn suit_la_camera(self) -> bool {
        self != Self::Tornade
    }

    pub fn parametres(self) -> ParametresMeteo {
        let pluie = |vy: (f32, f32), vent: (f32, f32), vie: (f32, f32), longueur: f32, alpha: f32| ParametresMeteo {
            rayon: 22.0,
            hauteur: (6.0, 16.0),
            vitesse_x: vent,
            vitesse_y: vy,
            vitesse_z: (-1.0, 1.0),
            vie,
            couleur: Vec4::new(0.72, 0.78, 0.88, alpha),
            taille: Vec2::new(0.025, longueur),
            taille_fin: Vec2::new(0.02, longueur),
            gravite: Vec3::new(0.0, -15.0, 0.0),
            turbulence: 0.5,
            le_long_de_la_vitesse: true,
        };
        match self {
            Self::Pluie => pluie((-22.0, -18.0), (-1.0, 1.0), (0.6, 0.9), 0.45, 0.55),
            Self::PluieBattante => pluie((-30.0, -26.0), (1.0, 3.0), (0.5, 0.7), 0.6, 0.6),
            Self::Orage => ParametresMeteo {
                vitesse_x: (-15.0, -10.0),
                vitesse_y: (-32.0, -26.0),
                vitesse_z: (-8.0, -4.0),
                vie: (0.4, 0.7),
                gravite: Vec3::new(-10.0, -20.0, -5.0),
                turbulence: 1.8,
                ..pluie((-32.0, -26.0), (-15.0, -10.0), (0.4, 0.7), 0.6, 0.6)
            },
            Self::Neige => ParametresMeteo {
                rayon: 22.0,
                hauteur: (6.0, 16.0),
                vitesse_x: (-1.5, 1.5),
                vitesse_y: (-3.5, -2.0),
                vitesse_z: (-1.5, 1.5),
                vie: (2.5, 4.0),
                couleur: Vec4::new(1.0, 1.0, 1.0, 0.9),
                taille: Vec2::splat(0.12),
                taille_fin: Vec2::splat(0.08),
                gravite: Vec3::new(0.0, -0.5, 0.0),
                turbulence: 2.2,
                le_long_de_la_vitesse: false,
            },
            Self::TempeteDeNeige => ParametresMeteo {
                vitesse_x: (-9.0, -6.0),
                vitesse_y: (-4.0, -2.5),
                vitesse_z: (-3.0, -1.0),
                vie: (2.0, 3.0),
                taille: Vec2::splat(0.14),
                taille_fin: Vec2::splat(0.1),
                turbulence: 4.0,
                ..Self::Neige.parametres()
            },
            // Flocons plus gros, plus nombreux, plus vifs, emis plus pres : au-dela de 30 m la brume les cache.
            Self::TempeteBlanche => ParametresMeteo {
                rayon: 16.0,
                hauteur: (2.0, 12.0),
                vitesse_x: (-14.0, -9.0),
                vitesse_y: (-5.0, -3.0),
                vitesse_z: (-5.0, -2.0),
                vie: (1.5, 2.5),
                couleur: Vec4::new(1.0, 1.0, 1.0, 0.95),
                taille: Vec2::splat(0.18),
                taille_fin: Vec2::splat(0.12),
                turbulence: 5.5,
                ..Self::Neige.parametres()
            },
            Self::TempeteDeSable => ParametresMeteo {
                rayon: 30.0,
                hauteur: (0.0, 10.0),
                vitesse_x: (-14.0, -9.0),
                vitesse_y: (-0.5, 1.5),
                vitesse_z: (-5.0, -2.0),
                vie: (2.5, 4.0),
                couleur: Vec4::new(0.76, 0.62, 0.42, 0.18),
                taille: Vec2::splat(1.5),
                taille_fin: Vec2::splat(4.0),
                gravite: Vec3::ZERO,
                turbulence: 3.0,
                le_long_de_la_vitesse: false,
            },
            Self::Tornade => ParametresMeteo {
                rayon: 4.0,
                hauteur: (0.0, 2.0),
                vitesse_x: (-1.0, 1.0),
                vitesse_y: (6.0, 10.0),
                vitesse_z: (-1.0, 1.0),
                vie: (3.0, 4.0),
                couleur: Vec4::new(0.55, 0.52, 0.48, 0.35),
                taille: Vec2::splat(1.5),
                taille_fin: Vec2::splat(3.5),
                gravite: Vec3::ZERO,
                turbulence: 0.0,
                le_long_de_la_vitesse: false,
            },
        }
    }
}

/// Parametres d'un effet de meteo. Les plages sont tirees au hasard par particule.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParametresMeteo {
    /// Disque d'emission (m) autour de l'emetteur, et hauteur d'emission au-dessus.
    pub rayon: f32,
    pub hauteur: (f32, f32),
    pub vitesse_x: (f32, f32),
    pub vitesse_y: (f32, f32),
    pub vitesse_z: (f32, f32),
    pub vie: (f32, f32),
    pub couleur: Vec4,
    /// Largeur, longueur (une goutte orientee le long de sa vitesse est un trait).
    pub taille: Vec2,
    pub taille_fin: Vec2,
    pub gravite: Vec3,
    pub turbulence: f32,
    pub le_long_de_la_vitesse: bool,
}

fn capacite(effet: EffetMeteo) -> u32 {
    ((effet.debit_max() * effet.vie_max() * 1.3).ceil() as u32).max(256)
}

/// Construit l'`EffectAsset` d'un effet de meteo (debit initial : le maximum ; l'intensite le regle
/// ensuite par `EffectSpawner`).
pub fn construire(effet: EffetMeteo) -> EffectAsset {
    let p = effet.parametres();
    let w = ExprWriter::new();
    let init_disque = SetPositionCircleModifier {
        center: w.lit(Vec3::ZERO).expr(),
        axis: w.lit(Vec3::Y).expr(),
        radius: w.lit(p.rayon.max(0.01)).expr(),
        dimension: ShapeDimension::Volume,
    };
    let dy = w.lit(p.hauteur.0).uniform(w.lit(p.hauteur.1));
    let init_hauteur = SetAttributeModifier::new(Attribute::POSITION, (w.attr(Attribute::POSITION) + w.lit(0.).vec3(dy, w.lit(0.))).expr());
    let v = w.lit(p.vitesse_x.0).uniform(w.lit(p.vitesse_x.1)).vec3(w.lit(p.vitesse_y.0).uniform(w.lit(p.vitesse_y.1)), w.lit(p.vitesse_z.0).uniform(w.lit(p.vitesse_z.1)));
    let init_vitesse = SetAttributeModifier::new(Attribute::VELOCITY, v.expr());
    let init_age = SetAttributeModifier::new(Attribute::AGE, w.lit(0.).expr());
    let init_vie = SetAttributeModifier::new(Attribute::LIFETIME, w.lit(p.vie.0).uniform(w.lit(p.vie.1)).expr());
    let init_phase = SetAttributeModifier::new(Attribute::F32_0, (w.rand(ScalarType::Float) * w.lit(10.)).expr());
    let acceleration = AccelModifier::new(w.lit(p.gravite).expr());
    let turbulence = (p.turbulence > 0.0).then(|| {
        let phase = w.attr(Attribute::F32_0);
        let onde_x = (w.time() * w.lit(4.) + phase.clone()).sin() * w.lit(p.turbulence) * w.delta_time();
        let onde_z = (w.time() * w.lit(4.) + phase + w.lit(1.5)).cos() * w.lit(p.turbulence) * w.delta_time();
        SetAttributeModifier::new(Attribute::POSITION, (w.attr(Attribute::POSITION) + onde_x.vec3(w.lit(0.), onde_z)).expr())
    });
    // Tornade : rotation autour de l'axe vertical de l'emetteur, entonnoir qui s'evase en montant.
    let tourbillon = (effet == EffetMeteo::Tornade).then(|| TangentAccelModifier::new(w.lit(Vec3::ZERO).expr(), w.lit(Vec3::Y).expr(), w.lit(18.0).expr()));
    let evasement = (effet == EffetMeteo::Tornade).then(|| RadialAccelModifier::new(w.lit(Vec3::ZERO).expr(), w.lit(1.2).expr()));

    let mut couleur = bevy_hanabi::Gradient::new();
    couleur.add_key(0.0, p.couleur);
    couleur.add_key(0.85, p.couleur);
    couleur.add_key(1.0, p.couleur.with_w(0.0));
    let mut taille = bevy_hanabi::Gradient::new();
    taille.add_key(0.0, p.taille.extend(1.0));
    taille.add_key(1.0, p.taille_fin.extend(1.0));

    let mut module = w.finish();
    module.add_texture_slot(ROUND_MASK_SLOT, bevy_hanabi::SlotDimension::D2);
    let mut asset = EffectAsset::new(capacite(effet), SpawnerSettings::rate(effet.debit_max().into()), module)
        .with_name(format!("meteo_{effet:?}"))
        .with_alpha_mode(bevy_hanabi::AlphaMode::Blend)
        .with_simulation_space(if effet.suit_la_camera() { SimulationSpace::Global } else { SimulationSpace::Local })
        .init(init_disque)
        .init(init_hauteur)
        .init(init_vitesse)
        .init(init_age)
        .init(init_vie)
        .init(init_phase)
        .update(acceleration);
    if let Some(m) = turbulence {
        asset = asset.update(m);
    }
    if let Some(m) = tourbillon {
        asset = asset.update(m);
    }
    if let Some(m) = evasement {
        asset = asset.update(m);
    }
    if p.le_long_de_la_vitesse {
        asset = asset.render(OrientModifier::new(OrientMode::AlongVelocity));
    }
    asset
        .render(ColorOverLifetimeModifier::new(couleur))
        .render(ParticleTextureModifier { texture_slot: 0, sample_mapping: ImageSampleMapping::ModulateOpacityFromR })
        .render(SizeOverLifetimeModifier { gradient: taille, screen_space_size: false })
}

/// Les `EffectAsset` de meteo, construits une fois.
#[derive(Resource)]
pub struct MeteoGpuAssets {
    effets: bevy::platform::collections::HashMap<EffetMeteo, Handle<EffectAsset>>,
}

impl MeteoGpuAssets {
    pub fn effet(&self, e: EffetMeteo) -> Handle<EffectAsset> {
        self.effets.get(&e).cloned().expect("tous les effets de meteo sont construits")
    }
}

impl FromWorld for MeteoGpuAssets {
    fn from_world(world: &mut World) -> Self {
        let mut assets = world.resource_mut::<Assets<EffectAsset>>();
        Self { effets: EffetMeteo::TOUS.iter().map(|e| (*e, assets.add(construire(*e)))).collect() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chaque_effet_se_construit_avec_sa_capacite() {
        for e in EffetMeteo::TOUS {
            let a = construire(e);
            assert!(a.capacity() >= (e.debit_max() * e.vie_max()) as u32, "{e:?} : capacite {}", a.capacity());
            let p = e.parametres();
            assert!(p.vie.0 <= p.vie.1 && p.vitesse_y.0 <= p.vitesse_y.1, "{e:?}");
        }
    }

    #[test]
    fn la_pluie_tombe_et_la_tornade_monte() {
        for e in [EffetMeteo::Pluie, EffetMeteo::PluieBattante, EffetMeteo::Orage, EffetMeteo::Neige, EffetMeteo::TempeteDeNeige] {
            assert!(e.parametres().vitesse_y.1 < 0.0, "{e:?} tombe");
        }
        assert!(EffetMeteo::Tornade.parametres().vitesse_y.0 > 0.0);
        assert!(!EffetMeteo::Tornade.suit_la_camera() && EffetMeteo::Pluie.suit_la_camera());
        assert!(EffetMeteo::PluieBattante.debit_max() > EffetMeteo::Pluie.debit_max());
        assert!(EffetMeteo::TempeteDeNeige.debit_max() > EffetMeteo::Neige.debit_max());
    }
}
