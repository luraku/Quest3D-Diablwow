//! TSK-970 (fin) -- fenetres secondaires : `/window map` ouvre une fenetre avec une vue de carte
//! (camera orthographique au-dessus du joueur, nord en haut), `/window rear` une vue arriere
//! (la camera principale retournee), `/window off` les ferme. Chaque fenetre a sa camera, qui voit
//! les memes couches que la camera principale et suit son brouillard ; fermer la fenetre retire la
//! camera. Pas de HUD dans ces fenetres.

use bevy::camera::visibility::RenderLayers;
use bevy::camera::{Exposure, RenderTarget, ScalingMode};
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::pbr::DistanceFog;
use bevy::prelude::*;
use bevy::window::{WindowRef, WindowResolution};

use crate::camera_orbit::OrbitCamera;
use crate::split_screen::{PrimaryCamera, LAYER_EAU, LAYER_MPQ, LAYER_SHARED};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vue {
    Carte,
    Arriere,
}

impl Vue {
    pub fn depuis(mot: &str) -> Option<Self> {
        match mot {
            "map" | "carte" => Some(Vue::Carte),
            "rear" | "arriere" | "back" => Some(Vue::Arriere),
            _ => None,
        }
    }

    fn titre(self) -> &'static str {
        match self {
            Vue::Carte => "Quest3D - carte",
            Vue::Arriere => "Quest3D - vue arriere",
        }
    }
}

#[derive(Component)]
pub struct FenetreSecondaire(pub Vue);

#[derive(Component)]
pub struct CameraSecondaire {
    pub vue: Vue,
    pub fenetre: Entity,
}

/// Hauteur de la vue de carte (yards visibles verticalement).
const HAUTEUR_DE_CARTE: f32 = 500.0;

#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn commandes_system(
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut commands: Commands,
    primaire: Query<(&GlobalTransform, &DistanceFog, Option<&RenderLayers>, Option<&Exposure>), With<PrimaryCamera>>,
    ouvertes: Query<(Entity, &FenetreSecondaire)>,
    cameras: Query<(Entity, &CameraSecondaire)>,
    mut chat: Option<ResMut<crate::chat_ui::ChatLog>>,
) {
    let Some(rt) = lua_runtime.as_ref() else { return };
    let Ok(engine) = rt.0.read() else { return };
    let mut ordres = Vec::new();
    {
        let mut st = engine.state.write();
        st.intentions_quest3d.retain(|(c, a)| {
            if c == "window" {
                ordres.push(a.clone());
                false
            } else {
                true
            }
        });
    }
    drop(engine);
    for ordre in ordres {
        let message = match ordre.trim() {
            "off" | "close" => {
                let n = ouvertes.iter().count();
                for (e, _) in ouvertes.iter() {
                    commands.entity(e).despawn();
                }
                for (e, _) in cameras.iter() {
                    commands.entity(e).despawn();
                }
                format!("{n} fenetre(s) fermee(s)")
            }
            mot => match Vue::depuis(mot) {
                None => "usage : /window map | rear | off".to_string(),
                Some(vue) if ouvertes.iter().any(|(_, f)| f.0 == vue) => format!("fenetre {mot} deja ouverte"),
                Some(vue) => {
                    let Ok((transform, brouillard, couches, exposition)) = primaire.single() else {
                        continue;
                    };
                    let fenetre = commands
                        .spawn((Window { title: vue.titre().into(), resolution: WindowResolution::new(640, 480), ..default() }, FenetreSecondaire(vue)))
                        .id();
                    let couches = couches.cloned().unwrap_or_else(|| RenderLayers::from_layers(&[LAYER_SHARED, LAYER_MPQ, LAYER_EAU]));
                    let projection = match vue {
                        Vue::Carte => Projection::Orthographic(OrthographicProjection { scaling_mode: ScalingMode::FixedVertical { viewport_height: HAUTEUR_DE_CARTE }, far: 2000.0, ..OrthographicProjection::default_3d() }),
                        Vue::Arriere => Projection::default(),
                    };
                    commands.spawn((
                        Camera3d::default(),
                        Camera { order: 3, ..default() },
                        RenderTarget::Window(WindowRef::Entity(fenetre)),
                        Tonemapping::SomewhatBoringDisplayTransform,
                        exposition.copied().unwrap_or_default(),
                        Transform::from(*transform),
                        projection,
                        brouillard.clone(),
                        couches,
                        CameraSecondaire { vue, fenetre },
                    ));
                    format!("fenetre {mot} ouverte")
                }
            },
        };
        info!("[fenetres] {message}");
        if let Some(c) = chat.as_deref_mut() {
            c.push_system(&format!("Fenetres : {message}"));
        }
    }
}

/// Transform d'une vue secondaire d'apres la camera principale et la cible qu'elle suit.
pub fn transform_de_la_vue(vue: Vue, principale: &GlobalTransform, cible: Vec3) -> Transform {
    match vue {
        Vue::Carte => Transform::from_translation(cible + Vec3::Y * 600.0).looking_at(cible, Vec3::NEG_Z),
        Vue::Arriere => {
            let (_, rotation, translation) = principale.to_scale_rotation_translation();
            // Demi-tour autour de la verticale du monde : meme inclinaison, direction opposee.
            Transform { translation, rotation: Quat::from_rotation_y(std::f32::consts::PI) * rotation, scale: Vec3::ONE }
        }
    }
}

pub fn suivre_system(
    mut commands: Commands,
    fenetres: Query<Entity, With<Window>>,
    primaire: Query<(&GlobalTransform, &OrbitCamera, &DistanceFog), With<PrimaryCamera>>,
    mut secondaires: Query<(Entity, &CameraSecondaire, &mut Transform, &mut DistanceFog), Without<PrimaryCamera>>,
) {
    let Ok((principale, orbite, brouillard)) = primaire.single() else { return };
    for (e, s, mut t, mut f) in secondaires.iter_mut() {
        if fenetres.get(s.fenetre).is_err() {
            commands.entity(e).despawn();
            continue;
        }
        *t = transform_de_la_vue(s.vue, principale, orbite.target);
        if s.vue == Vue::Arriere {
            *f = brouillard.clone();
        }
    }
}

pub struct FenetresPlugin;

impl Plugin for FenetresPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, (commandes_system, suivre_system).chain());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_vues_secondaires_suivent_la_principale() {
        assert_eq!(Vue::depuis("map"), Some(Vue::Carte));
        assert_eq!(Vue::depuis("rear"), Some(Vue::Arriere));
        assert_eq!(Vue::depuis("x"), None);
        let principale = GlobalTransform::from(Transform::from_xyz(0.0, 5.0, 10.0).looking_at(Vec3::ZERO, Vec3::Y));
        let carte = transform_de_la_vue(Vue::Carte, &principale, Vec3::new(3.0, 0.0, 4.0));
        assert_eq!(carte.translation, Vec3::new(3.0, 600.0, 4.0));
        assert!(carte.forward().as_vec3().y < -0.99);
        let arriere = transform_de_la_vue(Vue::Arriere, &principale, Vec3::ZERO);
        let avant = principale.forward().as_vec3();
        let inverse = arriere.forward().as_vec3();
        assert!((avant.x + inverse.x).abs() < 1e-4 && (avant.z + inverse.z).abs() < 1e-4 && (avant.y - inverse.y).abs() < 1e-4, "{avant} {inverse}");
    }
}
