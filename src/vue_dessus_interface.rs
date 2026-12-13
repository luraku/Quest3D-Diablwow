//! TSK-1439 (DEC-050, decision 5), etape E5 : interface de la vue du dessus.
//!
//! - Halo de la cible pose sur le sol (rayon vers le bas, incline sur la pente) et agrandi.
//! - Textes de combat flottants propres au mode (`quest3d_vue_dessus::interface`) : les textes que
//!   `quest3d_vfx::fct` vient de creer (ses demandes arrivent de plusieurs systemes, a toute place de l'image)
//!   sont repris apres son systeme, avant tout rendu, et dessines en `Text2d` dans le repere de l'interface, au-dessus du point touche, avec une montee a l'ecran (la montee en Y monde de `quest3d-vfx` ne
//!   se voit presque pas d'en haut). `quest3d-vfx` n'est pas modifie.
//! - Fleche au bord de l'ecran vers la cible hors champ.
//! - La portee des plaques se mesure depuis le heros (branchement dans `nameplates::plaques_lua_system`).
//!
//! Hors de la vue du dessus, aucun de ces systemes ne touche a rien (le halo reprend sa forme d'origine).

use avian3d::prelude::*;
use bevy::prelude::*;
use quest3d_vue_dessus::interface::{animation, fleche_hors_champ, halo_au_sol, TexteFlottant, TextesDeCombat, MARGE_FLECHE};
use quest3d_vue_dessus::VueDessus;

use crate::combat_target::SelectionHalo;

/// Hauteur du halo au-dessus des pieds de la cible (`HALO_GROUND_OFFSET` de `combat_target`).
const HALO_D_ORIGINE: f32 = 0.06;

pub struct InterfaceDuDessusPlugin;

impl Plugin for InterfaceDuDessusPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<TextesDeCombat>().add_systems(
            Update,
            (
                halo_system.after(crate::combat_target::update_selection_halo_system),
                textes_system.after(quest3d_vfx::fct::floating_combat_text_ui_system),
                fleche_system,
            )
                .run_if(in_state(crate::AppState::InGame)),
        );
    }
}

/// Le halo de la cible pose sur le sol vu du dessus ; remis a sa forme d'origine a la sortie de la vue.
fn halo_system(vue: Res<VueDessus>, spatial: SpatialQuery, mut halo_q: Query<&mut Transform, With<SelectionHalo>>, mut pose: Local<bool>) {
    if !vue.en_effet() {
        if *pose {
            for mut t in &mut halo_q {
                t.scale = Vec3::ONE;
                t.rotation = Quat::IDENTITY;
            }
            *pose = false;
        }
        return;
    }
    for mut t in &mut halo_q {
        let cible = t.translation - Vec3::Y * HALO_D_ORIGINE;
        let sol = spatial.cast_ray(cible + Vec3::Y * 2.0, Dir3::NEG_Y, 6.0, true, &SpatialQueryFilter::default()).map(|h| (cible.y + 2.0 - h.distance, h.normal));
        *t = halo_au_sol(cible, sol);
        *pose = true;
    }
}

/// Texte de combat dessine par la vue du dessus.
#[derive(Component)]
struct TexteDuDessus;

/// Reprend les textes de combat crees par `quest3d-vfx` (leur entite est retiree avant d'etre dessinee) et les
/// dessine a l'ecran, au-dessus du point touche.
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // systeme Bevy (parametres et filtres)
fn textes_system(
    mut commands: Commands,
    time: Res<Time>,
    vue: Res<VueDessus>,
    vfx: Query<(Entity, &quest3d_vfx::fct::FloatingCombatTextMarker, &Text2d)>,
    mut textes: ResMut<TextesDeCombat>,
    souris: crate::souris_du_joueur_1::Souris,
    camera_q: Query<(&Camera, &GlobalTransform), (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    mut dessins: Query<(&mut Transform, &mut TextColor), With<TexteDuDessus>>,
) {
    if !vue.en_effet() {
        for t in textes.0.drain(..) {
            if let Some(e) = t.entite {
                commands.entity(e).try_despawn();
            }
        }
        return;
    }
    for (e, m, texte) in &vfx {
        textes.0.push(TexteFlottant { texte: texte.0.clone(), couleur: m.base_color, monde: m.start_pos, age: m.age, duree: m.max_age, critique: m.is_crit, ecart: m.offset_x, entite: None });
        commands.entity(e).try_despawn();
    }
    for e in textes.avancer(time.delta_secs()) {
        commands.entity(e).try_despawn();
    }
    let (Some(fenetre), Ok((camera, global))) = (souris.fenetres.iter().next(), camera_q.single()) else { return };
    for t in &mut textes.0 {
        let (decalage, alpha, echelle) = animation(t.age, t.duree, t.critique, t.ecart);
        let base = crate::role_icons::projeter_au_dessus(fenetre, souris.moitie.zone(fenetre), camera, global, t.monde, 0.0, 6.0);
        let lin = t.couleur.to_linear();
        let couleur = Color::srgba(lin.red, lin.green, lin.blue, if base.is_some() { alpha } else { 0.0 });
        let pose = Transform::from_translation(base.unwrap_or_default() + decalage.extend(0.0)).with_scale(Vec3::splat(echelle));
        match t.entite.and_then(|e| dessins.get_mut(e).ok()) {
            Some((mut tr, mut c)) => {
                *tr = pose;
                c.0 = couleur;
            }
            None => {
                let taille = if t.critique { 22.0 } else { 18.0 };
                t.entite = Some(commands.spawn((Text2d::new(t.texte.clone()), TextColor(couleur), TextFont::from_font_size(taille), pose, TexteDuDessus)).id());
            }
        }
    }
}

/// Fleche au bord de l'ecran vers la cible hors champ.
#[derive(Component)]
struct FlecheDeCible;

#[allow(clippy::too_many_arguments, clippy::type_complexity)] // systeme Bevy (parametres et filtres)
fn fleche_system(
    mut commands: Commands,
    vue: Res<VueDessus>,
    cible: Res<crate::combat_target::CurrentTarget>,
    tracked: Res<crate::net_entities::TrackedEntities>,
    positions: Query<&GlobalTransform>,
    souris: crate::souris_du_joueur_1::Souris,
    camera_q: Query<(&Camera, &GlobalTransform), (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    mut fleche_q: Query<(Entity, &mut Transform), With<FlecheDeCible>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materiaux: ResMut<Assets<ColorMaterial>>,
) {
    let pose = (|| {
        if !vue.en_effet() {
            return None;
        }
        let p = positions.get(*tracked.0.get(&cible.0?)?).ok()?.translation();
        let fenetre = souris.fenetres.iter().next()?;
        let (camera, global) = camera_q.single().ok()?;
        let vp = camera.world_to_viewport(global, p + Vec3::Y).ok()?;
        let (l, h) = (fenetre.width(), fenetre.height());
        let point = quest3d_multi::interface::projection::au_dessus_en_unites(vp, l, h, souris.moitie.zone(fenetre))?;
        let demi = Vec2::new(l, h) * 0.5 * quest3d_gui::ui_scale::pixels_vers_unites(h);
        fleche_hors_champ(point, demi, MARGE_FLECHE)
    })();
    match (pose, fleche_q.single_mut()) {
        (Some((p, angle)), Ok((_, mut t))) => {
            t.translation = p.extend(7.0);
            t.rotation = Quat::from_rotation_z(angle);
        }
        (Some((p, angle)), Err(_)) => {
            commands.spawn((
                Mesh2d(meshes.add(Triangle2d::new(Vec2::new(16.0, 0.0), Vec2::new(-10.0, 11.0), Vec2::new(-10.0, -11.0)))),
                MeshMaterial2d(materiaux.add(ColorMaterial::from_color(Color::srgba(1.0, 0.82, 0.2, 0.9)))),
                Transform::from_translation(p.extend(7.0)).with_rotation(Quat::from_rotation_z(angle)),
                FlecheDeCible,
            ));
        }
        (None, Ok((e, _))) => commands.entity(e).despawn(),
        (None, Err(_)) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vue(active: bool) -> VueDessus {
        let mut v = VueDessus::nouvelle(true);
        v.active = active;
        v.melange = if active { 1.0 } else { 0.0 };
        v
    }

    fn scene_textes(active: bool) -> App {
        let mut app = App::new();
        app.insert_resource(vue(active))
            .init_resource::<Time>()
            .init_resource::<quest3d_vfx::FloatingTextManager>()
            .init_resource::<TextesDeCombat>()
            .add_systems(Update, (quest3d_vfx::fct::floating_combat_text_ui_system, textes_system).chain());
        app.world_mut().resource_mut::<quest3d_vfx::FloatingTextManager>().spawn_damage(Vec3::new(1.0, 0.0, 2.0), 12, true, quest3d_combat::SpellSchool::Physical, false);
        app
    }

    fn textes_vfx(app: &mut App) -> usize {
        app.world_mut().query::<&quest3d_vfx::fct::FloatingCombatTextMarker>().iter(app.world()).count()
    }

    /// E5 : vu du dessus, le texte cree par `quest3d-vfx` est repris par le mode (son entite retiree a la meme
    /// image) ; hors de la vue, il reste a `quest3d-vfx`.
    #[test]
    fn tsk1439_les_textes_de_combat_passent_au_mode_en_vue_du_dessus_seulement() {
        let mut app = scene_textes(true);
        app.update();
        assert_eq!(textes_vfx(&mut app), 0, "retire avant le rendu");
        let t = &app.world().resource::<TextesDeCombat>().0;
        assert_eq!(t.len(), 1);
        assert_eq!((t[0].texte.as_str(), t[0].critique, t[0].monde), ("-12!", true, Vec3::new(1.0, 1.8, 2.0)));

        let mut app = scene_textes(false);
        app.update();
        assert_eq!(textes_vfx(&mut app), 1, "mode normal : a quest3d-vfx");
        assert!(app.world().resource::<TextesDeCombat>().0.is_empty());
    }

    /// E5 : le halo est pose au sol (sans collider : a la hauteur des pieds) et agrandi vu du dessus ; il reprend
    /// sa forme a la sortie ; hors de la vue, il n'est pas touche.
    #[test]
    fn tsk1439_le_halo_suit_la_vue() {
        let mut app = App::new();
        app.insert_resource(vue(true)).init_resource::<avian3d::collider_tree::ColliderTrees>().add_systems(Update, halo_system);
        let halo = app.world_mut().spawn((SelectionHalo, Transform::from_xyz(1.0, 5.06, 2.0))).id();
        app.update();
        let t = *app.world().get::<Transform>(halo).unwrap();
        assert!((t.translation - Vec3::new(1.0, 5.0 + quest3d_vue_dessus::interface::HALO_AU_SOL, 2.0)).length() < 1e-5);
        assert_eq!(t.scale, Vec3::splat(quest3d_vue_dessus::interface::ECHELLE_HALO));
        app.world_mut().resource_mut::<VueDessus>().melange = 0.0;
        app.world_mut().get_mut::<Transform>(halo).unwrap().translation = Vec3::new(1.0, 5.06, 2.0);
        app.update();
        assert_eq!(*app.world().get::<Transform>(halo).unwrap(), Transform::from_xyz(1.0, 5.06, 2.0), "forme d'origine");
        app.update();
        assert_eq!(*app.world().get::<Transform>(halo).unwrap(), Transform::from_xyz(1.0, 5.06, 2.0), "plus touche");
    }
}
