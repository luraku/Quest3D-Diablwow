//! TSK-320 (DEC-015) -- rendu double pipeline (mode `Dual`) : une seule
//! fenêtre, rendue par DEUX caméras 3D, `CameraBake` (moitié gauche) et
//! `CameraMpq` (moitié droite). Mécanisme rapatrié depuis le POC
//! Quest3Debug (DEC-013/DEC-014), qui a permis de découvrir plusieurs bugs
//! profonds du pipeline MPQ natif (TSK-319) grâce à la comparaison visuelle
//! directe des deux rendus.
//!
//! Contrairement à Quest3Debug (qui pilotait les deux caméras via un rig
//! commun et rendait les DEUX moitiés interactives -- picking/nameplates
//! projetés sur chaque viewport), Quest3D simplifie volontairement (retour
//! utilisateur, DEC-015) : UNE SEULE caméra reste « primaire/de contrôle »
//! (marqueur `PrimaryCamera`, porte `OrbitCamera`/`FpsCamera`/
//! `FollowCamera`, lit l'input, pilote picking/streaming) -- l'autre est un
//! MIROIR PASSIF pur (aucune interaction possible dessus, transform recopié
//! chaque frame). Décision : en mode `Dual`, **MPQ est la caméra primaire**
//! (cohérent avec MPQ défaut du mode simple, TSK-321), BAKE le miroir. Zero
//! changement de comportement pour les modes Bake/Mpq/Auto existants (une
//! seule caméra, toujours taguée `PrimaryCamera`) : ce module est
//! entièrement inerte tant qu'aucune entité `CameraMpq`/`CameraBake` n'existe
//! (tous les filtres `With<PrimaryCamera>`/`Without<PrimaryCamera>` ajoutés
//! ailleurs dans le code retombent sur l'unique caméra hors mode `Dual`).
//!
//! Picking/UI/nameplates conscients des deux viewports (comme Quest3Debug)
//! restent hors périmètre -- voir **TSK-334** si un besoin réel
//! d'interagir aussi côté bake se confirme.

use bevy::prelude::*;
use bevy::camera::Viewport;
use bevy::camera::visibility::RenderLayers;
use bevy::window::PrimaryWindow;

/// Caméra de rendu PRIMAIRE (moitié gauche en mode `Dual`, plein écran
/// sinon) -- porte toujours `OrbitCamera`/`FpsCamera`/`FollowCamera` en
/// modes Bake/Mpq/Auto. En mode `Dual`, cette étiquette « bake » ne
/// préjuge PAS de qui est la caméra de contrôle -- voir `PrimaryCamera`.
#[derive(Component)]
pub struct CameraBake;

/// Caméra de rendu SECONDAIRE (moitié droite), uniquement présente en mode
/// `Dual`.
#[derive(Component)]
pub struct CameraMpq;

/// TSK-320 (suite, retour utilisateur) : marqueur de la caméra de CONTRÔLE
/// (celle qui porte `OrbitCamera`/`FpsCamera`/`FollowCamera`, lit l'input,
/// pilote le streaming/picking) -- indépendant du côté `CameraBake`/
/// `CameraMpq` sur lequel elle se trouve. Décision utilisateur : en mode
/// `Dual`, la caméra MPQ est la maître/interactive (cohérent avec MPQ
/// défaut du mode simple, TSK-321) -- BAKE devient le miroir PASSIF (son
/// transform est recopié depuis la primaire chaque frame, aucune entrée
/// n'agit dessus). Posée sur l'UNIQUE caméra existante dans les modes
/// Bake/Mpq/Auto (où elle est de toute façon la seule).
///
/// TSK-1018 C05 : elle porte aussi `HanabiMainCamera` (hanabi 0.20), la caméra unique dont hanabi
/// lit position et frustum (tri par distance, `KillFrustumModifier`, profondeur). Nos effets n'en
/// dépendent pas encore (`FaceCameraPosition` lit la vue en cours) ; deux caméras marquées
/// casseraient le rendu des particules, d'où le marqueur attaché à celle-ci seulement. En écran
/// partagé, c'est la caméra du joueur 1.
#[derive(Component)]
#[require(bevy_hanabi::HanabiMainCamera)]
pub struct PrimaryCamera;

/// Layers de rendu du split :
/// - `LAYER_SHARED` (layer 0, implicite) : ce qui n'est PAS dupliqué par ce
///   mode (avatar, ciel, eau, entités réseau, UI) -- visible des deux côtés.
/// - `LAYER_BAKE` (layer 1) : terrain + placements du pipeline bake,
///   visibles UNIQUEMENT par `CameraBake`.
/// - `LAYER_MPQ` (layer 2) : terrain + placements du pipeline MPQ natif,
///   visibles UNIQUEMENT par `CameraMpq`.
pub const LAYER_SHARED: usize = 0;
pub const LAYER_BAKE: usize = 1;
pub const LAYER_MPQ: usize = 2;
/// TSK-966 (fin) : les surfaces d'eau, que la camera de reflet ne doit pas voir.
pub const LAYER_EAU: usize = 3;

/// `RenderLayers` de la caméra `CameraBake` : partagé + exclusif bake.
pub fn bake_render_layers() -> RenderLayers {
    RenderLayers::from_layers(&[LAYER_SHARED, LAYER_BAKE, LAYER_EAU])
}

/// `RenderLayers` de la caméra `CameraMpq` : partagé + exclusif mpq.
pub fn mpq_render_layers() -> RenderLayers {
    RenderLayers::from_layers(&[LAYER_SHARED, LAYER_MPQ, LAYER_EAU])
}

/// TSK-1023 : `RenderLayers` des surfaces d'eau (vues par la caméra principale, pas par le reflet).
pub fn water_layer() -> RenderLayers {
    RenderLayers::layer(LAYER_EAU)
}

/// TSK-1023 : `RenderLayers` de la caméra principale hors mode `Dual` (le mode `Dual` pose
/// `mpq_render_layers`). Sans eux, la caméra ne voit que la couche 0 et l'eau reste invisible.
pub fn primary_render_layers() -> RenderLayers {
    RenderLayers::from_layers(&[LAYER_SHARED, LAYER_EAU])
}

/// `RenderLayers` à poser sur les entités EXCLUSIVES au pipeline bake
/// (terrain, placements) : invisibles depuis `CameraMpq`.
pub fn bake_only_layer() -> RenderLayers {
    RenderLayers::layer(LAYER_BAKE)
}

/// `RenderLayers` à poser sur les entités EXCLUSIVES au pipeline MPQ natif
/// (terrain, placements) : invisibles depuis `CameraBake`.
pub fn mpq_only_layer() -> RenderLayers {
    RenderLayers::layer(LAYER_MPQ)
}

/// Recopie le `RenderLayers` d'une entité racine (terrain/placement tagué
/// explicitement) sur toute sa descendance qui ne le porte pas encore --
/// nécessaire car les scènes glTF (`SceneRoot`) spawnent leurs mesh enfants
/// de façon asynchrone (après le chargement de l'asset) : `RenderLayers`
/// n'est PAS hérité automatiquement par la hiérarchie dans Bevy (0.19 inclus). Tourne
/// chaque frame, idempotent -- coût proportionnel aux entités déjà taguées,
/// négligeable devant le reste du streaming de tuiles. No-op tant qu'aucune
/// entité n'est taguée `RenderLayers` (modes Bake/Mpq/Auto, où seul
/// `spawn_placement`/`spawn_wmo_instance` avec un layer non-défaut déclenche
/// une propagation).
#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn propagate_render_layers_system(
    mut commands: Commands,
    changes: Query<Entity, Or<(Changed<Children>, Changed<RenderLayers>)>>,
    parents: Query<&ChildOf>,
    children_q: Query<&Children>,
    layers_q: Query<&RenderLayers>,
) {
    // TSK-1061 : seuls les arbres ou un enfant ou une couche a change sont reparcourus, depuis
    // leur plus haut ancetre porteur de couches. Reparcourir chaque arbre a chaque image (des
    // dizaines de milliers d'entites) coutait 2 ms par image sur le PC.
    let _chrono = crate::profil_systemes::Chrono::demarrer("split_screen:propager_les_couches");
    let mut faites: std::collections::HashSet<Entity> = std::collections::HashSet::new();
    for depart in &changes {
        let mut racine = None;
        let mut courant = depart;
        loop {
            if layers_q.contains(courant) {
                racine = Some(courant);
            }
            match parents.get(courant) {
                Ok(parent) => courant = parent.parent(),
                Err(_) => break,
            }
        }
        let Some(racine) = racine else { continue };
        if !faites.insert(racine) {
            continue;
        }
        if let (Ok(layers), Ok(children)) = (layers_q.get(racine), children_q.get(racine)) {
            propagate_render_layers_recursive(&mut commands, layers, children, &children_q, &layers_q);
        }
    }
}

fn propagate_render_layers_recursive(
    commands: &mut Commands,
    layers: &RenderLayers,
    children: &Children,
    children_q: &Query<&Children>,
    layers_q: &Query<&RenderLayers>,
) {
    for child in children.iter() {
        let needs_update = layers_q.get(child).map(|l| l != layers).unwrap_or(true);
        if needs_update {
            commands.entity(child).insert(layers.clone());
        }
        if let Ok(grandchildren) = children_q.get(child) {
            propagate_render_layers_recursive(commands, layers, grandchildren, children_q, layers_q);
        }
    }
}

/// Affecte à chaque caméra son viewport en mode `Dual` : moitié gauche pour
/// `CameraBake`, moitié droite pour `CameraMpq`, en pixels PHYSIQUES. No-op
/// si `CameraMpq` n'existe pas (modes Bake/Mpq/Auto) -- la requête ne
/// retourne aucune paire, la caméra unique garde son viewport plein écran par
/// défaut (`Camera::viewport: None`).
pub fn update_split_viewports_system(
    windows: Query<&Window, With<PrimaryWindow>>,
    mut cameras: Query<(&mut Camera, Option<&CameraBake>, Option<&CameraMpq>)>,
    mpq_present: Query<(), With<CameraMpq>>,
) {
    if mpq_present.is_empty() {
        return;
    }
    let Ok(window) = windows.single() else {
        return;
    };
    let size = UVec2::new(window.physical_width(), window.physical_height());
    if size.x == 0 || size.y == 0 {
        return;
    }
    let half = UVec2::new(size.x / 2, size.y);
    for (mut camera, bake, mpq) in &mut cameras {
        let (position, viewport_size) = if bake.is_some() {
            (UVec2::ZERO, half)
        } else if mpq.is_some() {
            (UVec2::new(half.x, 0), UVec2::new(size.x - half.x, size.y))
        } else {
            continue;
        };
        let unchanged = camera
            .viewport
            .as_ref()
            .map(|v| v.physical_position == position && v.physical_size == viewport_size)
            .unwrap_or(false);
        if !unchanged {
            camera.viewport = Some(Viewport {
                physical_position: position,
                physical_size: viewport_size,
                ..default()
            });
        }
    }
}

/// Recopie le transform de la caméra PRIMAIRE/de contrôle
/// (`PrimaryCamera`) sur l'autre caméra de rendu (le miroir passif). No-op
/// si une seule caméra existe (modes Bake/Mpq/Auto). En mode `Dual`, la
/// primaire est la caméra MPQ (décision utilisateur -- interactions
/// utilisables uniquement sur ce côté, BAKE est un miroir visuel pur).
/// Planifié en `PostUpdate`, avant la propagation de transform de Bevy.
#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn sync_secondary_camera_transform_system(
    primary_q: Query<&Transform, With<PrimaryCamera>>,
    // Only the passive world camera belongs to the split-screen mirror.
    // Offscreen UI previews and other auxiliary cameras keep their own pose.
    mut secondary_q: Query<&mut Transform, (With<Camera3d>, Without<PrimaryCamera>, Or<(With<CameraBake>, With<CameraMpq>)>)>,
) {
    let Ok(primary_t) = primary_q.single() else {
        return;
    };
    let primary_t = *primary_t;
    for mut t in &mut secondary_q {
        *t = primary_t;
    }
}



#[cfg(test)]
mod preview_camera_regression {
    use super::*;

    #[test]
    fn world_mirror_does_not_move_offscreen_preview() {
        let mut app = App::new();
        app.add_systems(Update, sync_secondary_camera_transform_system);
        let world_pose = Transform::from_xyz(10000.0, 800.0, 1300.0);
        app.world_mut().spawn((Camera3d::default(), PrimaryCamera, CameraMpq, world_pose));
        let mirror = app.world_mut().spawn((Camera3d::default(), CameraBake, Transform::default())).id();
        let preview_pose = Transform::from_xyz(0.0, 1.05, 2.5);
        let preview = app.world_mut().spawn((Camera3d::default(), preview_pose)).id();
        app.update();
        assert_eq!(*app.world().get::<Transform>(mirror).unwrap(), world_pose);
        assert_eq!(*app.world().get::<Transform>(preview).unwrap(), preview_pose);
    }

    /// TSK-1018 C05 : en mode `Dual` (primaire, miroir, aperçu) et avec la caméra du joueur 2,
    /// une seule caméra porte `HanabiMainCamera` : la primaire.
    #[test]
    fn une_seule_camera_principale_pour_hanabi() {
        let mut app = App::new();
        let primaire = app.world_mut().spawn((Camera3d::default(), PrimaryCamera, CameraMpq)).id();
        app.world_mut().spawn((Camera3d::default(), CameraBake));
        app.world_mut().spawn(Camera3d::default());
        app.world_mut().spawn((Camera3d::default(), crate::ecran_partage::CameraJoueur2::default()));
        let marquees: Vec<Entity> = app
            .world_mut()
            .query_filtered::<Entity, With<bevy_hanabi::HanabiMainCamera>>()
            .iter(app.world())
            .collect();
        assert_eq!(marquees, vec![primaire]);
    }
}

/// TSK-1023 : l'eau est-elle retenue par le vrai test de visibilité de Bevy pour la caméra
/// principale ? Les couches viennent des fonctions utilisées par `main.rs` et `tiles.rs`.
#[cfg(test)]
mod eau_visible_regression {
    use super::*;
    use bevy::camera::primitives::Frustum;
    use bevy::camera::visibility::{check_visibility_cpu_culling, NoFrustumCulling, VisibilityClass, VisibleEntities};
    use bevy::ecs::system::RunSystemOnce;

    fn l_eau_est_vue_par(couches_camera: RenderLayers) -> bool {
        bevy::tasks::ComputeTaskPool::get_or_init(bevy::tasks::TaskPool::default);
        let mut world = World::new();
        world.spawn((Camera::default(), Frustum::default(), VisibleEntities::default(), couches_camera));
        let mut classe = VisibilityClass::default();
        classe.push(std::any::TypeId::of::<Mesh3d>());
        let eau = world
            .spawn((
                InheritedVisibility::VISIBLE,
                ViewVisibility::default(),
                classe,
                water_layer(),
                GlobalTransform::IDENTITY,
                NoFrustumCulling,
            ))
            .id();
        world.run_system_once(check_visibility_cpu_culling).unwrap();
        world.get::<ViewVisibility>(eau).unwrap().get()
    }

    #[test]
    fn l_eau_est_visible_de_la_camera_principale_en_mode_simple() {
        assert!(l_eau_est_vue_par(primary_render_layers()), "la camera principale (mode simple) ne voit pas la couche de l'eau");
    }

    #[test]
    fn l_eau_est_visible_de_la_camera_principale_en_mode_dual() {
        assert!(l_eau_est_vue_par(mpq_render_layers()));
        assert!(l_eau_est_vue_par(bake_render_layers()));
    }

    /// Témoin : une caméra qui exclut la couche de l'eau (le reflet) ne la voit pas.
    #[test]
    fn le_reflet_ne_voit_pas_l_eau() {
        assert!(!l_eau_est_vue_par(RenderLayers::from_layers(&[LAYER_SHARED, LAYER_MPQ]).without(LAYER_EAU)));
    }
}
