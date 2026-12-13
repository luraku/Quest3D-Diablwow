//! TSK-454 étape 1.2 : rendu 3D embarqué pour les widgets FrameXML `<Model>`
//! (ex. l'aperçu tournant de l'avatar dans `PaperDollFrame.xml`). `quest3d-gui`
//! ne connaît pas la scène 3D du monde (cf. header de `quest3d-gui/src/lib.rs`) :
//! ce module, côté consommateur, spawne pour chaque widget `Model` visible une
//! caméra secondaire rendant vers une texture (`RenderTarget::Image`) sur une
//! `RenderLayers` dédiée, peuple `GuiModelTargets` avec cette texture, et
//! `quest3d-gui` l'affiche alors comme un `Sprite` ordinaire.

use bevy::camera::visibility::RenderLayers;
use bevy::camera::RenderTarget;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages};

use quest3d_gui::{GuiModelTargets, GuiState, WidgetKind};

use crate::camera_follow::M2NativeAvatarMesh;

/// Première `RenderLayers` réservée aux aperçus de modèle embarqués dans l'UI
/// (0 = monde principal / caméra de jeu -- jamais partagée avec ces aperçus,
/// pour qu'ils n'apparaissent pas dans la scène 3D visible derrière l'UI).
const MODEL_PREVIEW_LAYER_BASE: usize = 28;

/// Nombre de couches que `RenderLayers::layer` accepte en construction `const`
/// (un bloc de 64 bits). Le franchir n'est pas une dégradation : c'est un
/// `assert!` dans `bevy_camera`, donc un arrêt du client.
const LIMITE_COUCHES_RENDU: usize = 64;

/// Racine (rotation en tourelle) du clone de l'avatar affiché dans un widget `Model`.
///
/// Elle garde la pose de ses parties : `sync_model_preview_parts_system` les
/// respawne quand l'équipement change, et doit retrouver le cadrage calculé à
/// la création — sinon le modèle reviendrait décentré au premier changement.
#[derive(Component)]
pub struct ModelPreviewRoot {
    pub rotation: Quat,
    pub centre: Vec3,
}

/// Associe le **nom** du widget `Model` à sa `RenderLayers` dédiée, pour éviter
/// de recréer la caméra/texture à chaque frame une fois initialisée.
///
/// TSK-617 : la clé était l'index d'arène, qui change à chaque reconstruction.
/// Rouvrir un sac créait donc une entrée de plus pour le même widget, sans
/// retirer l'ancienne : la fuite tenait entièrement à ce choix de clé. Le nom,
/// lui, survit aux reconstructions — c'est déjà la clé de `GuiModelTargets`.
#[derive(Resource, Default)]
pub struct ModelPreviewLayers(pub std::collections::HashMap<String, usize>);

/// Marque toute entité (caméra, lumières, clone d'avatar) appartenant à l'aperçu
/// d'un widget. Sans elle, libérer une couche demanderait de deviner qui la
/// portait ; la relâcher sans despawner laisserait la caméra rendre dans le vide.
#[derive(Component)]
pub struct ApercuModele {
    pub couche: usize,
}

fn make_render_target(width: u32, height: u32, images: &mut Assets<Image>) -> Handle<Image> {
    let size = Extent3d { width: width.max(1), height: height.max(1), depth_or_array_layers: 1 };
    let mut image = Image::new_fill(
        size,
        TextureDimension::D2,
        &vec![0; (size.width * size.height * 4) as usize],
        TextureFormat::Rgba8UnormSrgb,
        bevy::asset::RenderAssetUsages::default(),
    );
    image.texture_descriptor.usage = TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST | TextureUsages::RENDER_ATTACHMENT;
    images.add(image)
}

/// A bounding sphere keeps the complete model inside either viewport axis,
/// including while the preview rotates. Positions are already in Bevy space.
fn preview_framing(points: impl Iterator<Item = Vec3>, aspect: f32) -> Option<(Vec3, f32)> {
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    for p in points.filter(|p| p.is_finite()) {
        min = min.min(p);
        max = max.max(p);
    }
    if !min.is_finite() { return None; }
    let center = (min + max) * 0.5;
    let radius = ((max - min).length() * 0.5).max(0.1);
    let vertical_half = std::f32::consts::PI / 8.0;
    let horizontal_half = (vertical_half.tan() * aspect.max(0.01)).atan();
    Some((center, radius * 1.1 / vertical_half.min(horizontal_half).sin()))
}

/// Pour chaque widget `Model` visible n'ayant pas encore de caméra/texture
/// associée, clone les parties de mesh de l'avatar joueur (déjà chargées en
/// M2 natif, cf. `M2NativeAvatarMesh`) sur une `RenderLayers` dédiée, avec sa
/// propre caméra et son propre éclairage, et enregistre la texture résultante
/// dans `GuiModelTargets` sous le nom du widget.
pub fn setup_model_preview_widgets_system(
    mut commands: Commands,
    mut gui_state: ResMut<GuiState>,
    mut targets: ResMut<GuiModelTargets>,
    mut layers: ResMut<ModelPreviewLayers>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    avatar_parts_q: Query<(&Mesh3d, &MeshMaterial3d<StandardMaterial>), With<M2NativeAvatarMesh>>,
) {
    for idx in 0..gui_state.arena.nodes.len() {
        // TSK-542 palier C : `CharacterModelFrame` est un `<PlayerModel>`, pas
        // un `<Model>`. Ce test n'acceptait que `Model`, donc l'aperçu du paper
        // doll n'allouait jamais de caméra -- pas même une ligne de journal --
        // et la fiche s'ouvrait sur un cadre vide. `render.rs` affichait déjà
        // les trois variantes (cf. `render.rs:448`) : seul l'allocateur triait.
        if !matches!(
            gui_state.arena.nodes[idx].kind,
            Some(WidgetKind::Model) | Some(WidgetKind::PlayerModel) | Some(WidgetKind::DressUpModel)
        )
            || !gui_state.arena.is_visible(idx)
            || gui_state.arena.nodes[idx].name.starts_with("Minimap")
            // TSK-761 : le sonar de la carte du monde est un `Model` sans modele ; il montrait l'avatar.
            || gui_state.arena.nodes[idx].name == "WorldMapPing"
            || gui_state.arena.nodes[idx].name == "TacticalDroneView"
        {
            continue;
        }
        if layers.0.contains_key(gui_state.arena.nodes[idx].name.as_str()) {
            continue;
        }
        let Some(rect) = gui_state.rects.get(&idx).copied() else {
            info!("[model_widget][debug] idx={idx} pas de rect encore");
            continue;
        };
        // TSK-617 : un aperçu de surface nulle n'a rien à rendre, mais il
        // consommait sa couche et sa caméra comme les autres. Les cases de sacs
        // en produisent à chaque ouverture (rect 0x0 le temps de la mise en
        // page) : le budget de 64 couches finissait épuisé, et
        // `RenderLayers::layer` faisait tomber le client.
        if rect.w <= 0.0 || rect.h <= 0.0 {
            continue;
        }
        if avatar_parts_q.is_empty() {
            // L'avatar M2 natif n'est pas encore chargé (ex. écran de connexion) --
            // retente aux prochains passages une fois `M2NativeAvatarMesh` apparu.
            info!("[model_widget][debug] idx={idx} avatar_parts_q vide, rect={rect:?}");
            continue;
        }
        info!(
            "[model_widget][debug] idx={idx} nom='{}' creation camera/texture, {} parts, rect={rect:?}",
            gui_state.arena.nodes[idx].name,
            avatar_parts_q.iter().count()
        );

        // TSK-617 : on prend la première couche libre, pas la suivante. Compter
        // les entrées (`BASE + len()`) réattribuait une couche déjà rendue au
        // lieu de recycler celles que `liberer_apercus_modeles_system` vient de
        // rendre, et le budget s'épuisait malgré les libérations.
        let occupees: std::collections::HashSet<usize> = layers.0.values().copied().collect();
        let Some(layer_idx) =
            (MODEL_PREVIEW_LAYER_BASE..LIMITE_COUCHES_RENDU).find(|c| !occupees.contains(c))
        else {
            // `RenderLayers::layer` est un constructeur `const` borné à 64
            // couches — au-delà il panique, et c'est tout le client qui tombe.
            // Un aperçu de plus ne vaut pas ça : on renonce à celui-là en le disant.
            warn!(
                "[model_widget] budget de couches de rendu epuise, \
                 apercu du widget {idx} abandonne"
            );
            continue;
        };
        let render_layer = RenderLayers::layer(layer_idx);
        layers.0.insert(gui_state.arena.nodes[idx].name.clone(), layer_idx);

        let rotation = crate::coords::zup_rotation();
        let points: Vec<Vec3> = avatar_parts_q.iter().flat_map(|(mesh, _)| {
            meshes.get(&mesh.0).and_then(|m| m.attribute(Mesh::ATTRIBUTE_POSITION))
                .and_then(|p| p.as_float3()).into_iter().flatten()
                .map(|p| rotation * Vec3::from_array(*p))
        }).collect();
        let (model_center, camera_distance) = preview_framing(points.into_iter(), rect.w / rect.h)
            .unwrap_or((Vec3::new(0.0, 0.95, 0.0), 4.0));
        let image_handle = make_render_target(rect.w as u32, rect.h as u32, &mut images);

        commands.spawn((
            Camera3d::default(),
            Camera {
                clear_color: ClearColorConfig::Custom(Color::NONE),
                order: -1,
                ..default()
            },
            Projection::Perspective(PerspectiveProjection {
                fov: std::f32::consts::PI / 4.0,
                near: 0.1,
                far: 100.0,
                ..default()
            }),
            Msaa::Off,
            RenderTarget::Image(image_handle.clone().into()),
            Transform::from_xyz(0.0, 0.0, camera_distance).looking_at(Vec3::ZERO, Vec3::Y),
            render_layer.clone(),
            ApercuModele { couche: layer_idx },
        ));

        // Key Light
        commands.spawn((
            DirectionalLight { illuminance: 60_000.0, shadow_maps_enabled: false, ..default() },
            Transform::from_xyz(1.5, 3.0, 2.5).looking_at(Vec3::new(0.0, 0.95, 0.0), Vec3::Y),
            render_layer.clone(),
            ApercuModele { couche: layer_idx },
        ));
        // Fill Light
        commands.spawn((
            PointLight {
                color: Color::srgb(1.0, 0.95, 0.9),
                intensity: 600_000.0,
                range: 15.0,
                shadow_maps_enabled: false,
                ..default()
            },
            Transform::from_xyz(-1.5, 1.5, 2.0),
            render_layer.clone(),
            ApercuModele { couche: layer_idx },
        ));
        // Rim Light
        commands.spawn((
            PointLight {
                color: Color::srgb(0.85, 0.9, 1.0),
                intensity: 400_000.0,
                range: 15.0,
                shadow_maps_enabled: false,
                ..default()
            },
            Transform::from_xyz(0.0, 2.0, -1.8),
            render_layer.clone(),
            ApercuModele { couche: layer_idx },
        ));

        commands
            .spawn((
                Transform::from_rotation(Quat::from_rotation_y(std::f32::consts::PI * 0.95)),
                Visibility::default(),
                ModelPreviewRoot { rotation, centre: model_center },
                render_layer.clone(),
                ApercuModele { couche: layer_idx },
            ))
            .with_children(|parent| {
                for (mesh, material) in &avatar_parts_q {
                    let static_mesh = if let Some(m) = meshes.get(&mesh.0) {
                        if m.attribute(Mesh::ATTRIBUTE_JOINT_INDEX).is_some() {
                            let mut s = m.clone();
                            s.remove_attribute(Mesh::ATTRIBUTE_JOINT_INDEX);
                            s.remove_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT);
                            meshes.add(s)
                        } else {
                            mesh.0.clone()
                        }
                    } else {
                        mesh.0.clone()
                    };

                    parent.spawn((
                        Mesh3d(static_mesh),
                        MeshMaterial3d(material.0.clone()),
                        Transform::from_rotation(rotation).with_translation(-model_center),
                        render_layer.clone(),
                    ));
                }
            });

        let name = gui_state.arena.nodes[idx].name.clone();
        targets.0.insert(name, image_handle);
        // Forcer un rechargement pour que `spawn_gui_entities_system` (quest3d-gui)
        // matérialise le `Sprite` dès que la texture existe dans `GuiModelTargets`
        // (le respawn des widgets n'est déclenché que sur `GuiState::dirty`).
        gui_state.dirty = true;
    }
}

/// Rend sa couche, sa caméra, ses lumières et son clone d'avatar à tout aperçu
/// dont le widget n'est plus affiché (TSK-617, C03).
///
/// Sans lui, `ModelPreviewLayers` ne faisait que croître : rouvrir un sac
/// trente-six fois épuisait le budget de 64 couches, et `RenderLayers::layer`
/// faisait tomber le client. Garder les entités en vie coûterait de toute façon
/// une caméra qui rend vers une texture que plus personne ne regarde.
pub fn liberer_apercus_modeles_system(
    mut commands: Commands,
    mut gui_state: ResMut<GuiState>,
    mut targets: ResMut<GuiModelTargets>,
    mut layers: ResMut<ModelPreviewLayers>,
    apercus_q: Query<(Entity, &ApercuModele)>,
) {
    if layers.0.is_empty() {
        return;
    }
    let affiches: std::collections::HashSet<&str> = (0..gui_state.arena.nodes.len())
        .filter(|&i| {
            // Même famille de types que l'allocateur ci-dessus (TSK-542
            // palier C) : ne garder ici que `Model` libérerait l'aperçu du
            // paper doll à l'image suivant sa création, en boucle.
            matches!(
                gui_state.arena.nodes[i].kind,
                Some(WidgetKind::Model)
                    | Some(WidgetKind::PlayerModel)
                    | Some(WidgetKind::DressUpModel)
            ) && gui_state.arena.is_visible(i)
        })
        .map(|i| gui_state.arena.nodes[i].name.as_str())
        .collect();

    let a_liberer: Vec<(String, usize)> = layers
        .0
        .iter()
        .filter(|(nom, _)| !affiches.contains(nom.as_str()))
        .map(|(nom, &couche)| (nom.clone(), couche))
        .collect();
    if a_liberer.is_empty() {
        return;
    }

    for (nom, couche) in a_liberer {
        for (entite, apercu) in &apercus_q {
            if apercu.couche == couche {
                if let Ok(mut cmd) = commands.get_entity(entite) {
                    cmd.try_despawn();
                }
            }
        }
        targets.0.remove(&nom);
        layers.0.remove(&nom);
        info!("[model_widget] apercu de {nom} libere, couche {couche} rendue");
    }
    // La texture a disparu de `GuiModelTargets` : le widget doit être
    // re-matérialisé sans elle.
    gui_state.dirty = true;
}

/// Système de synchronisation continue des parties de mesh et matériaux de l'avatar dans l'aperçu 3D
pub fn sync_model_preview_parts_system(
    mut commands: Commands,
    // TSK-1420 : une racine tenue par la cabine d'essayage porte son propre equipement.
    preview_root_q: Query<(Entity, &RenderLayers, &ModelPreviewRoot), Without<crate::cabine_essayage::ApercuCabine>>,
    avatar_parts_q: Query<(&Mesh3d, &MeshMaterial3d<StandardMaterial>), With<M2NativeAvatarMesh>>,
    mut meshes: ResMut<Assets<Mesh>>,
    children_q: Query<&Children>,
    mut child_mats_q: Query<&mut MeshMaterial3d<StandardMaterial>, Without<M2NativeAvatarMesh>>,
) {
    let avatar_parts: Vec<_> = avatar_parts_q.iter().collect();
    for (root_entity, render_layer, pose) in &preview_root_q {
        let current_child_count = children_q.get(root_entity).map(|c| c.len()).unwrap_or(0);
        let target_part_count = avatar_parts.len();

        if current_child_count != target_part_count && target_part_count > 0 {
            if let Ok(children) = children_q.get(root_entity) {
                for child in children.iter() {
                    if let Ok(mut cmd) = commands.get_entity(child) {
                        cmd.try_despawn();
                    }
                }
            }

            commands.entity(root_entity).with_children(|parent| {
                for (mesh, material) in &avatar_parts {
                    let static_mesh = if let Some(m) = meshes.get(&mesh.0) {
                        if m.attribute(Mesh::ATTRIBUTE_JOINT_INDEX).is_some() {
                            let mut s = m.clone();
                            s.remove_attribute(Mesh::ATTRIBUTE_JOINT_INDEX);
                            s.remove_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT);
                            meshes.add(s)
                        } else {
                            mesh.0.clone()
                        }
                    } else {
                        mesh.0.clone()
                    };

                    parent.spawn((
                        Mesh3d(static_mesh),
                        MeshMaterial3d(material.0.clone()),
                        Transform::from_rotation(pose.rotation).with_translation(-pose.centre),
                        render_layer.clone(),
                    ));
                }
            });
        } else if let Ok(children) = children_q.get(root_entity) {
            // Synchronisation continue des matériaux (ex: composite skin atlas prêt après coup)
            for (child, (_, target_mat)) in children.iter().zip(avatar_parts.iter()) {
                if let Ok(mut mat) = child_mats_q.get_mut(child) {
                    if mat.0 != target_mat.0 {
                        mat.0 = target_mat.0.clone();
                    }
                }
            }
        }
    }
}

/// Rotation lente et continue de l'aperçu (comportement `Model` par défaut de
/// FrameXML : l'avatar tourne sur lui-même sans action du joueur).
/// TSK-1420 : la cabine d'essayage tourne selon `DressUpModel.rotation`, pas seule.
pub fn rotate_model_preview_system(
    time: Res<Time>,
    mut q: Query<&mut Transform, (With<ModelPreviewRoot>, Without<crate::cabine_essayage::ApercuCabine>)>,
) {
    for mut transform in &mut q {
        transform.rotate_y(time.delta_secs() * 0.6);
    }
}

#[cfg(test)]
mod tsk617_budget_de_couches {
    use super::*;
    use quest3d_gui::{Rect, WidgetNode};

    /// Monte le strict necessaire : les systemes ne rendent rien ici, ils
    /// allouent et liberent.
    fn application_de_test() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.add_plugins(bevy::render::mesh::MeshPlugin);
        app.init_resource::<Assets<Image>>();
        app.init_resource::<Assets<StandardMaterial>>();
        app.init_resource::<GuiState>();
        app.init_resource::<GuiModelTargets>();
        app.init_resource::<ModelPreviewLayers>();
        app.add_systems(
            Update,
            (
                liberer_apercus_modeles_system,
                setup_model_preview_widgets_system,
            )
                .chain(),
        );
        // L'avatar M2 : sans une seule partie, le montage d'apercu renonce.
        let mesh = app.world_mut().resource_mut::<Assets<Mesh>>().add(Mesh::from(Cuboid::default()));
        let materiau = app.world_mut().resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::default());
        app.world_mut().spawn((Mesh3d(mesh), MeshMaterial3d(materiau), M2NativeAvatarMesh));
        app
    }

    /// Pose un widget `Model` nomme, visible ou non, avec une surface reelle.
    fn poser_widget(app: &mut App, nom: &str, visible: bool) {
        let mut gui_state = app.world_mut().resource_mut::<GuiState>();
        gui_state.arena = Default::default();
        gui_state.rects.clear();
        let idx = gui_state.arena.push(WidgetNode {
            name: nom.to_string(),
            kind: Some(WidgetKind::Model),
            visible,
            ..Default::default()
        });
        gui_state.rects.insert(idx, Rect { x: 0.0, y: 0.0, w: 64.0, h: 64.0 });
    }

    fn couches(app: &App) -> Vec<usize> {
        let mut v: Vec<usize> = app.world().resource::<ModelPreviewLayers>().0.values().copied().collect();
        v.sort_unstable();
        v
    }

    /// Le defaut d'origine : rouvrir un sac trente-six fois epuisait le budget
    /// de 64 couches et faisait tomber le client. On refait la manoeuvre —
    /// fermer, rouvrir — cent fois, bien au-dela du budget.
    #[test]
    fn fermer_et_rouvrir_ne_consomme_pas_le_budget() {
        let mut app = application_de_test();

        poser_widget(&mut app, "CharacterModelFrame", true);
        app.update();
        assert_eq!(couches(&app), vec![MODEL_PREVIEW_LAYER_BASE], "un apercu, une couche");
        let entites_avec_apercu = |app: &mut App| {
            app.world_mut().query::<&ApercuModele>().iter(app.world()).count()
        };
        let apres_ouverture = entites_avec_apercu(&mut app);
        assert!(apres_ouverture > 0, "l'apercu doit avoir spawne camera et lumieres");

        for tour in 0..100 {
            poser_widget(&mut app, "CharacterModelFrame", false);
            app.update();
            assert!(
                couches(&app).is_empty(),
                "tour {tour} : la couche doit etre rendue a la fermeture"
            );
            assert_eq!(
                entites_avec_apercu(&mut app),
                0,
                "tour {tour} : camera, lumieres et clone doivent disparaitre avec la couche"
            );
            assert!(
                !app.world().resource::<GuiModelTargets>().0.contains_key("CharacterModelFrame"),
                "tour {tour} : la texture cible doit etre retiree"
            );

            poser_widget(&mut app, "CharacterModelFrame", true);
            app.update();
            assert_eq!(
                couches(&app),
                vec![MODEL_PREVIEW_LAYER_BASE],
                "tour {tour} : la reouverture doit recycler la meme couche, pas en prendre une de plus"
            );
        }
    }

    /// La cle etait l'index d'arene, qui change a chaque reconstruction : le
    /// meme widget reapparaissait sous une nouvelle cle, et l'ancienne restait.
    /// Le nom, lui, survit — meme widget, meme index decale, une seule couche.
    #[test]
    fn un_widget_deplace_dans_l_arene_garde_sa_couche() {
        let mut app = application_de_test();
        poser_widget(&mut app, "CharacterModelFrame", true);
        app.update();
        let couche_initiale = couches(&app);

        // Reconstruction de l'arene avec un cadre de plus devant : l'index du
        // widget `Model` passe de 0 a 1.
        {
            let mut gui_state = app.world_mut().resource_mut::<GuiState>();
            gui_state.arena = Default::default();
            gui_state.rects.clear();
            gui_state.arena.push(WidgetNode {
                name: "UnCadreDeTrop".to_string(),
                visible: true,
                ..Default::default()
            });
            let idx = gui_state.arena.push(WidgetNode {
                name: "CharacterModelFrame".to_string(),
                kind: Some(WidgetKind::Model),
                visible: true,
                ..Default::default()
            });
            gui_state.rects.insert(idx, Rect { x: 0.0, y: 0.0, w: 64.0, h: 64.0 });
        }
        app.update();

        assert_eq!(
            couches(&app),
            couche_initiale,
            "un widget qui change d'index ne doit pas se voir attribuer une seconde couche"
        );
    }
}

#[cfg(test)]
mod framing_tests {
    use super::*;
    #[test]
    fn rotating_avatar_fits_both_viewport_axes() {
        let min = Vec3::new(-0.6, 0.0, -0.4);
        let max = Vec3::new(0.6, 2.5, 0.4);
        let radius = (max - min).length() * 0.5;
        for aspect in [0.5, 233.0 / 215.0, 2.0] {
            let (center, distance) = preview_framing([min, max].into_iter(), aspect).unwrap();
            assert_eq!(center, (min + max) * 0.5);
            let angular_radius = (radius / distance).asin();
            let vertical = std::f32::consts::PI / 8.0;
            assert!(angular_radius < vertical);
            assert!(angular_radius < (vertical.tan() * aspect).atan());
        }
        assert!(preview_framing(std::iter::empty(), 1.0).is_none());
    }
}
