//! TSK-1439 (DEC-050), etapes E0, E1 et E3 : branchement de la vue du dessus facon Diablo
//! (`quest3d-vue-dessus`) au client.
//!
//! La camera se pose par-dessus le suivi sans le modifier : `preparer_system` (avant
//! `follow_camera_system`) fixe le lacet, `camera_system` (apres) reecrit la pose de la camera et
//! l'intention de mouvement (« avant » seul), `occultants_system` estompe (etape E3, fondu trame T3 :
//! materiau etendu echange le temps du fondu) arbres, decors M2 et groupes WMO entre la camera et le
//! joueur, `silhouette_system` dessine la silhouette du joueur la ou il est cache (T5). Sans vue du
//! dessus voulue, aucun de ces systemes ne touche a rien.

use std::collections::HashMap;

use avian3d::prelude::*;
use bevy::camera::primitives::Aabb;
use bevy::render::mesh::skinning::SkinnedMesh;
use bevy::mesh::MeshTag;
use bevy::prelude::*;
use quest3d_vue_dessus::camera as cam;
use quest3d_vue_dessus::fondu::{self, MateriauFondu, MateriauFonduFeuillage, MateriauSilhouette};
use quest3d_vue_dessus::occultation as occ;
use quest3d_vue_dessus::{vers_l_avant, vue_voulue, Suspension, VueDessus};

use crate::camera_follow::{follow_camera_system, Avatar, FollowCamera, PlayerJumpState};
use crate::foliage::FoliageMaterial;
use crate::wmo_loader::WmoGroupEntity;

/// La ressource du client : vue du dessus par defaut en survie, sauf Android et Steam Deck (decision 4).
pub fn nouvelle() -> VueDessus {
    VueDessus::nouvelle(!cfg!(target_os = "android") && !crate::steamdeck::est_steam_deck())
}

pub struct VueDessusPlugin;

impl Plugin for VueDessusPlugin {
    fn build(&self, app: &mut App) {
        if !app.world().contains_resource::<VueDessus>() {
            app.insert_resource(nouvelle());
        }
        app.add_plugins((
            crate::vue_dessus_commandes::CommandesDuDessusPlugin,
            crate::vue_dessus_souris::SourisDuDessusPlugin,
            crate::vue_dessus_interface::InterfaceDuDessusPlugin,
            crate::vue_dessus_deux::DeuxJoueursDuDessusPlugin,
            MaterialPlugin::<MateriauFondu>::default(),
            MaterialPlugin::<MateriauFonduFeuillage>::default(),
            MaterialPlugin::<MateriauSilhouette>::default(),
        ))
        .init_resource::<CopiesTramees>()
        .add_systems(
            Update,
            (
                preparer_system.before(follow_camera_system),
                camera_system.after(follow_camera_system).before(crate::net_movement::send_movement_system),
                occultants_system.after(camera_system),
                silhouette_system,
            )
                .run_if(in_state(crate::AppState::InGame)),
        )
        .add_systems(Update, prereglage_system)
        .add_systems(OnExit(crate::AppState::InGame), sortir_system);
    }
}

/// Touche de bascule, vue voulue, raisons de repasser en vue normale ; lacet fixe en vue du dessus.
#[allow(clippy::too_many_arguments)] // systeme Bevy, un parametre par ressource ou requete
fn preparer_system(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Res<crate::keybindings::KeyBindings>,
    mode: Res<crate::CameraMode>,
    (survie, status, noms): (Option<Res<crate::survie_ui::Survie>>, Res<crate::net_shared::WorldStatusRes>, Option<Res<crate::social::NomsDuClient>>),
    (saut, controle, vue_distante): (Res<PlayerJumpState>, Option<Res<crate::settings::ControleDuJoueur>>, Option<Res<crate::net_entities::VueDistante>>),
    spatial: SpatialQuery,
    groupes: Query<&WmoGroupEntity>,
    avatar_q: Query<&Transform, With<Avatar>>,
    mut follow_q: Query<&mut FollowCamera>,
    mut vue: ResMut<VueDessus>,
) {
    let en_survie = survie.is_some_and(|s| s.en_cours);
    if diag("touches") && keys.get_just_pressed().next().is_some() {
        let touche = bindings.key_for(crate::keybindings::Action::BasculerVueDessus);
        info!("[vue dessus] frappes {:?} ; touche de bascule {touche:?}, saisie {}", keys.get_just_pressed().collect::<Vec<_>>(), bindings.saisie_en_cours());
    }
    if crate::keybindings::action_just_pressed(&bindings, &keys, crate::keybindings::Action::BasculerVueDessus) {
        let choix = vue.choix_mut(en_survie);
        *choix = !*choix;
        info!("[vue dessus] {} ({})", if *choix { "activee" } else { "coupee" }, if en_survie { "survie" } else { "jeu libre" });
    }
    let active = vue_voulue(en_survie, vue.choix_libre, vue.choix_survie);
    if active != vue.active {
        vue.active = active;
    }
    if !active {
        if vue.suspendue || vue.interieur.dedans {
            vue.suspendue = false;
            vue.interieur = default();
        }
        return;
    }

    // Interieur (etude § 2.3) : le sol sous les pieds ou le plafond au-dessus est un groupe WMO
    // interieur (`is_indoor` sans `is_outdoor`, meme regle que le masquage des interieurs).
    let interieur_mesure = avatar_q.single().ok().is_some_and(|t| {
        let est_interieur = |e: Entity| groupes.get(e).is_ok_and(|g| g.is_indoor && !g.is_outdoor);
        let filtre = SpatialQueryFilter::default();
        let sol = spatial.cast_ray(t.translation + Vec3::Y * 0.5, Dir3::NEG_Y, 3.0, true, &filtre);
        let plafond = spatial.cast_ray(t.translation + Vec3::Y * 1.0, Dir3::Y, 15.0, true, &filtre);
        sol.is_some_and(|h| est_interieur(h.entity)) || plafond.is_some_and(|h| est_interieur(h.entity))
    });
    let interieur = vue.interieur.maj(interieur_mesure, time.delta_secs());
    let en_instance = match &status.0 {
        crate::net_movement::WorldStatus::InWorld { map_id, .. } => noms.as_ref().and_then(|n| n.carte(*map_id)).is_some_and(|(_, genre)| (1..=4).contains(&genre)),
        _ => false,
    };
    let suspension = Suspension {
        hors_suivi: *mode != crate::CameraMode::Follow,
        en_instance,
        interieur,
        en_vol: saut.en_vol,
        controle_externe: controle.is_some_and(|c| c.en_vehicule || c.en_trajectoire || c.en_cinematique) || vue_distante.is_some_and(|v| v.0.is_some()),
    };
    if suspension.suspend() != vue.suspendue {
        vue.suspendue = suspension.suspend();
        info!("[vue dessus] {} ({suspension:?})", if vue.suspendue { "vue normale imposee" } else { "reprise" });
    }
    if vue.en_vigueur() {
        // Angle fixe (decision 2) : la rotation a la souris tenue et au stick droit est annulee ;
        // tangage neutre pour la nage (pas de plongee sans clic droit).
        for mut f in &mut follow_q {
            f.yaw = cam::LACET;
            f.pitch = FollowCamera::default().pitch;
        }
    }
}

/// Pose de la camera du dessus (par-dessus celle du suivi, avec transition), intention « avant »
/// seule, ombres resserrees et ciel masque.
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // systeme Bevy (parametres et filtres)
pub(crate) fn camera_system(
    time: Res<Time>,
    spatial: SpatialQuery,
    mut vue: ResMut<VueDessus>,
    mut follow_q: Query<(&FollowCamera, &mut Transform), Without<Avatar>>,
    avatar_q: Query<&Transform, (With<Avatar>, Without<FollowCamera>)>,
    intention: Option<ResMut<crate::net_movement::IntentionDeMouvement>>,
    terrains: Query<(), With<crate::tiles::TerrainDeTuile>>,
    mut ombres: ResMut<crate::shadows::ShadowSettings>,
    mut ciel: Query<&mut Visibility, With<crate::sky::SkyDome>>,
    commune: Option<Res<quest3d_vue_dessus::deux::VueCommune>>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("vue_dessus:camera");
    let dt = time.delta_secs();
    let s = vue.avancer_la_transition(dt);
    if vue.en_vigueur() {
        if let Some(mut i) = intention {
            let (avant, arriere, gauche, droite) = vers_l_avant(i.avant, i.arriere, i.gauche, i.droite);
            if (avant, arriere, gauche, droite) != (i.avant, i.arriere, i.gauche, i.droite) {
                i.avant = avant;
                i.arriere = arriere;
                i.gauche = gauche;
                i.droite = droite;
            }
        }
    }
    if !vue.en_effet() {
        restaurer_ombres_et_ciel(&mut vue, &mut ombres, &mut ciel);
        vue.pivot_y = None;
        vue.tangage = cam::TANGAGE;
        return;
    }
    let (Ok((follow, mut transform)), Ok(avatar)) = (follow_q.single_mut(), avatar_q.single()) else { return };
    // TSK-1447 : camera commune a deux joueurs, centree entre les heros et reculee selon leur ecart.
    let commune = commune.filter(|c| c.active).map(|c| *c);
    let p = commune.map_or(avatar.translation, |c| c.centre);
    let pivot_y = cam::lisser_hauteur(vue.pivot_y, p.y + cam::HAUTEUR_PIVOT, dt);
    vue.pivot_y = Some(pivot_y);
    let pivot = Vec3::new(p.x, pivot_y, p.z);
    let mut distance = cam::distance_du_dessus(follow.distance);
    if let Some(c) = commune {
        distance = quest3d_vue_dessus::deux::distance_commune(distance, c.ecart);
    }

    // Falaise cote camera (etude § 2.2) : le tangage monte jusqu'a 75 degres ; le terrain seul compte
    // (les toits et les arbres sont masques, pas evites).
    let filtre = SpatialQueryFilter::default();
    let terrain = |e: Entity| terrains.contains(e);
    let sol_sous = |c: Vec3| {
        let haut = c.y + 200.0;
        spatial.cast_ray_predicate(Vec3::new(c.x, haut, c.z), Dir3::NEG_Y, 400.0, true, &filtre, &terrain).map(|h| haut - h.distance)
    };
    let tangage_voulu = cam::tangage_contre_la_falaise(pivot, cam::LACET, distance, sol_sous);
    vue.tangage = cam::approcher(vue.tangage, tangage_voulu, dt, cam::TAU_TANGAGE_S);
    // Dernier recours, falaise encore devant a 75 degres : la camera se rapproche (comportement du suivi).
    if tangage_voulu >= cam::TANGAGE_MAX {
        if let Ok(dir) = Dir3::new(cam::direction(vue.tangage, cam::LACET)) {
            if let Some(h) = spatial.cast_ray_predicate(pivot, dir, distance, true, &filtre, &terrain) {
                distance = (h.distance - 0.25).max(1.0);
            }
        }
    }
    let dessus = cam::pose(pivot, vue.tangage, cam::LACET, distance);
    if s >= 1.0 {
        *transform = dessus;
    } else {
        transform.translation = transform.translation.lerp(dessus.translation, s);
        transform.rotation = transform.rotation.slerp(dessus.rotation, s);
    }

    // Ombres (etude § 6) : 70 yd, le joueur dans la premiere cascade ; ecrites seulement quand elles
    // changent (chaque ecriture reconstruit les cascades).
    if vue.ombres_avant.is_none() {
        vue.ombres_avant = Some((ombres.shadow_distance, ombres.first_cascade_far_bound, ombres.num_cascades));
    }
    let (max, premiere, n) = cam::ombres_du_dessus(distance);
    if (ombres.shadow_distance - max).abs() > 1.0 || (ombres.first_cascade_far_bound - premiere).abs() > 1.0 || ombres.num_cascades != n {
        ombres.shadow_distance = max;
        ombres.first_cascade_far_bound = premiere;
        ombres.num_cascades = n;
    }
    // Ciel : jamais a l'ecran vu du dessus.
    let masquer = s > 0.5;
    if masquer != vue.ciel_masque {
        vue.ciel_masque = masquer;
        for mut v in &mut ciel {
            *v = if masquer { Visibility::Hidden } else { Visibility::Inherited };
        }
    }
}

fn restaurer_ombres_et_ciel(vue: &mut VueDessus, ombres: &mut crate::shadows::ShadowSettings, ciel: &mut Query<&mut Visibility, With<crate::sky::SkyDome>>) {
    if let Some((distance, premiere, n)) = vue.ombres_avant.take() {
        ombres.shadow_distance = distance;
        ombres.first_cascade_far_bound = premiere;
        ombres.num_cascades = n;
    }
    if vue.ciel_masque {
        vue.ciel_masque = false;
        for mut v in ciel.iter_mut() {
            *v = Visibility::Inherited;
        }
    }
}

/// Materiau d'origine d'un maillage estompe, rendu a la fin du fondu.
#[derive(Component, Clone)]
enum MateriauDOrigine {
    Standard(Handle<StandardMaterial>),
    Feuillage(Handle<FoliageMaterial>),
}

/// Copies tramees, une par materiau de base (les materiaux des M2 et WMO sont partages) ; `None` : materiau
/// melange, jamais estompe. Videes quand plus rien n'est estompe hors de la vue du dessus.
#[derive(Resource, Default)]
pub struct CopiesTramees {
    standard: HashMap<AssetId<StandardMaterial>, Option<Handle<MateriauFondu>>>,
    feuillage: HashMap<AssetId<FoliageMaterial>, Option<Handle<MateriauFonduFeuillage>>>,
}

/// Les assets lus et ecrits par l'echange de materiaux.
#[derive(bevy::ecs::system::SystemParam)]
pub struct Materiaux<'w> {
    copies: ResMut<'w, CopiesTramees>,
    standard: Res<'w, Assets<StandardMaterial>>,
    feuillage: Res<'w, Assets<FoliageMaterial>>,
    fondu: ResMut<'w, Assets<MateriauFondu>>,
    fondu_feuillage: ResMut<'w, Assets<MateriauFonduFeuillage>>,
}

impl Materiaux<'_> {
    /// Pose la copie tramee (niveau 0) a la place du materiau d'origine ; rend l'origine, `None` si le maillage
    /// ne s'estompe pas (materiau melange ou inconnu).
    fn tramer(&mut self, commands: &mut Commands, m: Entity, std: Option<&MeshMaterial3d<StandardMaterial>>, feuil: Option<&MeshMaterial3d<FoliageMaterial>>) -> Option<MateriauDOrigine> {
        let mut c = commands.get_entity(m).ok()?;
        if let Some(h) = std {
            let (standard, fondu) = (&self.standard, &mut self.fondu);
            let copie = self.copies.standard.entry(h.0.id()).or_insert_with(|| {
                let base = fondu::base_tramee(standard.get(&h.0)?)?;
                Some(fondu.add(MateriauFondu { base, extension: default() }))
            });
            let copie = copie.clone()?;
            c.try_remove::<MeshMaterial3d<StandardMaterial>>().try_insert((MeshMaterial3d(copie), MeshTag::new(0), MateriauDOrigine::Standard(h.0.clone())));
            return Some(MateriauDOrigine::Standard(h.0.clone()));
        }
        let h = feuil?;
        let (feuillage, fondu) = (&self.feuillage, &mut self.fondu_feuillage);
        let copie = self.copies.feuillage.entry(h.0.id()).or_insert_with(|| {
            let base = fondu::base_tramee(&feuillage.get(&h.0)?.base)?;
            Some(fondu.add(MateriauFonduFeuillage { base, extension: default() }))
        });
        let copie = copie.clone()?;
        c.try_remove::<MeshMaterial3d<FoliageMaterial>>().try_insert((MeshMaterial3d(copie), MeshTag::new(0), MateriauDOrigine::Feuillage(h.0.clone())));
        Some(MateriauDOrigine::Feuillage(h.0.clone()))
    }
}

/// Rend son materiau d'origine a un maillage estompe (sans effet s'il a disparu avec sa tuile).
fn restituer(commands: &mut Commands, m: Entity, origine: &MateriauDOrigine) {
    let Ok(mut c) = commands.get_entity(m) else { return };
    c.try_remove::<(MeshMaterial3d<MateriauFondu>, MeshMaterial3d<MateriauFonduFeuillage>, MeshTag, MateriauDOrigine)>();
    match origine {
        MateriauDOrigine::Standard(h) => c.try_insert(MeshMaterial3d(h.clone())),
        MateriauDOrigine::Feuillage(h) => c.try_insert(MeshMaterial3d(h.clone())),
    };
}

/// Occultant estompe (etape E3) : opacite courante, niveau de trame pose (`MeshTag`) sur ses maillages.
struct Fondu {
    opacite: f32,
    niveau: u8,
    maillages: Vec<(Entity, MateriauDOrigine)>,
}

/// Occultants suivis : hysteresis par racine (feuillage, decor M2 ou groupe WMO), et fondus en cours.
#[derive(Default)]
pub struct EtatOccultants {
    minuterie: f32,
    suivis: HashMap<Entity, occ::Hysteresis>,
    fondus: HashMap<Entity, Fondu>,
    journal: u32,
}

/// Maillages dont le materiau a une copie tramee : `StandardMaterial` (M2, WMO) et `FoliageMaterial`. Flammes,
/// halos, UV animes et feuillage fusionne restent opaques ; un maillage qui porte deja un `MeshTag` aussi.
type Tramables<'a> = (Option<&'a MeshMaterial3d<StandardMaterial>>, Option<&'a MeshMaterial3d<FoliageMaterial>>);
type FiltreTramables = (Or<(With<MeshMaterial3d<StandardMaterial>>, With<MeshMaterial3d<FoliageMaterial>>)>, Without<MeshTag>);

/// Parcours de `e` et de ses descendants (profondeur 4 au plus : scene glTF d'un decor).
fn parcourir(e: Entity, enfants: &Query<&Children>, profondeur: u8, f: &mut impl FnMut(Entity)) {
    f(e);
    if profondeur < 4 {
        if let Ok(ch) = enfants.get(e) {
            for c in ch.iter() {
                parcourir(c, enfants, profondeur + 1, f);
            }
        }
    }
}

/// Boite monde des maillages sous `e`.
fn boite_des_maillages(e: Entity, enfants: &Query<&Children>, boites: &Query<(&Aabb, &GlobalTransform)>) -> Option<(Vec3, Vec3)> {
    let mut acc: Option<(Vec3, Vec3)> = None;
    parcourir(e, enfants, 0, &mut |c| {
        if let Ok((aabb, gt)) = boites.get(c) {
            let (a, b) = occ::boite_monde(gt, aabb.min().into(), aabb.max().into());
            acc = Some(acc.map_or((a, b), |(x, y)| (x.min(a), y.max(b))));
        }
    });
    acc
}

/// Estompe (etude § 4.3, technique T3, voir `quest3d_vue_dessus::fondu`) les arbres, les decors M2 et les
/// groupes WMO qui coupent le cylindre camera-joueur : selection a 10 Hz ; au marquage, chaque maillage recoit
/// la copie tramee de son materiau ; le niveau de trame (`MeshTag`) suit l'opacite a chaque image jusqu'a
/// 0,25 ; revenu a l'opaque, le maillage reprend son materiau d'origine.
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // systeme Bevy (parametres et filtres)
fn occultants_system(
    mut commands: Commands,
    time: Res<Time>,
    vue: Res<VueDessus>,
    mut etat: Local<EtatOccultants>,
    mut materiaux: Materiaux,
    camera_q: Query<&Transform, (With<FollowCamera>, Without<Avatar>)>,
    avatar_q: Query<&Transform, (With<Avatar>, Without<FollowCamera>)>,
    feuillages: Query<(Entity, &GlobalTransform), With<crate::foliage::Foliage>>,
    doodads: Query<(Entity, &GlobalTransform), (With<crate::sons_des_doodads::ModeleDeDoodad>, Without<crate::foliage::Foliage>)>,
    groupes: Query<(Entity, &GlobalTransform, &WmoGroupEntity)>,
    enfants: Query<&Children>,
    boites: Query<(&Aabb, &GlobalTransform)>,
    tramables: Query<Tramables, FiltreTramables>,
    (commune, avatar_2): (Option<Res<quest3d_vue_dessus::deux::VueCommune>>, Query<&Transform, (With<crate::sessions::AvatarSecondaire>, Without<Avatar>)>),
) {
    let etat = &mut *etat;
    if diag("sans-fondu") {
        return;
    }
    if !vue.en_effet() {
        if etat.fondus.is_empty() && etat.suivis.is_empty() {
            if !materiaux.copies.standard.is_empty() || !materiaux.copies.feuillage.is_empty() {
                *materiaux.copies = CopiesTramees::default();
            }
            return;
        }
        etat.suivis.clear();
    } else {
        // TSK-1447 : sous la camera commune, le second heros compte aussi.
        let pieds_2 = commune.filter(|c| c.active).and_then(|_| avatar_2.iter().next()).map(|t| t.translation);
        selectionner(etat, time.delta_secs(), &camera_q, &avatar_q, pieds_2, &feuillages, &doodads, &groupes, &enfants, &boites);
    }
    // Fondu : un occultant marque recoit les copies tramees et descend, un demarque remonte puis les rend.
    for (e, h) in &etat.suivis {
        if h.marque && !etat.fondus.contains_key(e) {
            let mut maillages = Vec::new();
            parcourir(*e, &enfants, 0, &mut |c| {
                if let Ok((std, feuil)) = tramables.get(c) {
                    if let Some(origine) = materiaux.tramer(&mut commands, c, std, feuil) {
                        maillages.push((c, origine));
                    }
                }
            });
            etat.fondus.insert(*e, Fondu { opacite: 1.0, niveau: 0, maillages });
        }
    }
    let (suivis, dt) = (&etat.suivis, time.delta_secs());
    etat.fondus.retain(|e, f| {
        let marque = suivis.get(e).is_some_and(|h| h.marque);
        f.opacite = fondu::approcher(f.opacite, marque, dt);
        let n = fondu::niveau(f.opacite);
        let fini = !marque && f.opacite >= 1.0;
        if fini {
            for (m, origine) in &f.maillages {
                restituer(&mut commands, *m, origine);
            }
        } else if n != f.niveau {
            f.niveau = n;
            for (m, _) in &f.maillages {
                if let Ok(mut c) = commands.get_entity(*m) {
                    c.try_insert(MeshTag::new(n as u32));
                }
            }
        }
        !fini
    });
}

/// Selection a 10 Hz des occultants (etude § 4.2), avec hysteresis.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn selectionner(
    etat: &mut EtatOccultants,
    dt: f32,
    camera_q: &Query<&Transform, (With<FollowCamera>, Without<Avatar>)>,
    avatar_q: &Query<&Transform, (With<Avatar>, Without<FollowCamera>)>,
    pieds_2: Option<Vec3>,
    feuillages: &Query<(Entity, &GlobalTransform), With<crate::foliage::Foliage>>,
    doodads: &Query<(Entity, &GlobalTransform), (With<crate::sons_des_doodads::ModeleDeDoodad>, Without<crate::foliage::Foliage>)>,
    groupes: &Query<(Entity, &GlobalTransform, &WmoGroupEntity)>,
    enfants: &Query<&Children>,
    boites: &Query<(&Aabb, &GlobalTransform)>,
) {
    etat.minuterie += dt;
    if etat.minuterie < occ::PERIODE_S {
        return;
    }
    etat.minuterie = 0.0;
    let _chrono = crate::profil_systemes::Chrono::demarrer("vue_dessus:occultants");
    let (Ok(camera), Ok(avatar)) = (camera_q.single(), avatar_q.single()) else { return };
    let (camera, pieds) = (camera.translation, avatar.translation);
    let heros: Vec<Vec3> = std::iter::once(pieds).chain(pieds_2).collect();

    let mut testes: HashMap<Entity, bool> = HashMap::new();
    let proche = |gt: &GlobalTransform| {
        let t = gt.translation();
        heros.iter().any(|p| Vec2::new(t.x - p.x, t.z - p.z).length() <= occ::RAYON_CANDIDATS)
    };
    let occulte = |min: Vec3, max: Vec3| heros.iter().any(|p| occ::occulte(camera, *p, min, max));
    for (e, gt) in feuillages {
        if let Some((min, max)) = proche(gt).then(|| boite_des_maillages(e, enfants, boites)).flatten() {
            testes.insert(e, occulte(min, max));
        }
    }
    // Decors M2, doodads des WMO compris (cheminees, enseignes), chacun par sa propre boite.
    for (e, gt) in doodads {
        if let Some((min, max)) = proche(gt).then(|| boite_des_maillages(e, enfants, boites)).flatten() {
            if (max - min).length() / 2.0 >= occ::RAYON_MIN_DOODAD {
                testes.insert(e, occulte(min, max));
            }
        }
    }
    for (e, gt, g) in groupes {
        let (min, max) = occ::boite_monde(gt, g.bounding_box_min, g.bounding_box_max);
        if heros.iter().all(|p| occ::distance_horizontale(*p, min, max) > occ::RAYON_CANDIDATS) {
            continue;
        }
        testes.insert(e, heros.iter().any(|p| !occ::porte_le_joueur(*p, min, max) && occ::occulte(camera, *p, min, max)));
    }
    // Diagnostic (essai a l'ecran du 2026-12-06) : une ligne toutes les 2 s.
    etat.journal += 1;
    if etat.journal % 20 == 1 {
        let n_f = feuillages.iter().filter(|(_, gt)| proche(gt)).count();
        let touches = testes.values().filter(|t| **t).count();
        let marques = etat.suivis.values().filter(|h| h.marque).count();
        let maillages: usize = etat.fondus.values().map(|f| f.maillages.len()).sum();
        info!(
            "[vue dessus] occultants : {} testes ({n_f} feuillages proches), {touches} touches, {marques} marques, {} en fondu ({maillages} maillages tramables) ; camera {:.0?} pieds {:.0?}",
            testes.len(), etat.fondus.len(), camera, pieds
        );
    }
    // Hysteresis : les racines testees, et celles suivies mais sorties du rayon (test negatif).
    for (e, touche) in &testes {
        etat.suivis.entry(*e).or_default().maj(*touche);
    }
    etat.suivis.retain(|e, h| testes.contains_key(e) || h.maj(false));
}

/// Diagnostic (essai a l'ecran du 2026-12-06) : `QUEST3D_VUE_DESSUS_DIAG=sans-fondu,sans-silhouette`.
fn diag(nom: &str) -> bool {
    static S: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| quest3d_plateforme::env::var("QUEST3D_VUE_DESSUS_DIAG").unwrap_or_default());
    S.split(',').any(|m| m.trim() == nom)
}

/// Copie d'un maillage du joueur portant le materiau de silhouette (T5), enfant de ce maillage.
#[derive(Component)]
struct CopieSilhouette;
/// Maillage du joueur qui a sa copie.
#[derive(Component)]
struct AvecSilhouette;

/// T5 (etude § 4.3) : silhouette du joueur derriere les occultants qui ne s'estompent pas (falaises, decors
/// fusionnes, materiaux melanges). Chaque maillage de l'avatar (parties et armes, `StandardMaterial`) recoit une
/// copie enfant (meme maillage, meme squelette) au materiau de silhouette ; tout est retire hors de la vue.
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // systeme Bevy (parametres et filtres)
fn silhouette_system(
    mut commands: Commands,
    vue: Res<VueDessus>,
    mut materiaux: ResMut<Assets<MateriauSilhouette>>,
    mut materiau: Local<Option<Handle<MateriauSilhouette>>>,
    avatar_q: Query<Entity, With<Avatar>>,
    enfants: Query<&Children>,
    maillages: Query<(&Mesh3d, Option<&SkinnedMesh>), (With<MeshMaterial3d<StandardMaterial>>, Without<AvecSilhouette>)>,
    copies: Query<Entity, With<CopieSilhouette>>,
    sources: Query<Entity, With<AvecSilhouette>>,
    (commune, avatar_2): (Option<Res<quest3d_vue_dessus::deux::VueCommune>>, Query<Entity, (With<crate::sessions::AvatarSecondaire>, Without<Avatar>)>),
) {
    if !vue.en_effet() || diag("sans-silhouette") {
        for e in &copies {
            commands.entity(e).try_despawn();
        }
        for e in &sources {
            commands.entity(e).try_remove::<AvecSilhouette>();
        }
        return;
    }
    let Ok(avatar) = avatar_q.single() else { return };
    let h = materiau.get_or_insert_with(|| materiaux.add(MateriauSilhouette { couleur: fondu::COULEUR_SILHOUETTE })).clone();
    // TSK-1447 : sous la camera commune, le second heros a aussi sa silhouette (gardee ensuite jusqu'a la sortie
    // de la vue).
    let avatar_2 = commune.filter(|c| c.active).and_then(|_| avatar_2.iter().next());
    for m in std::iter::once(avatar).chain(avatar_2).flat_map(|a| enfants.iter_descendants(a)) {
        let Ok((mesh, squelette)) = maillages.get(m) else { continue };
        let mut copie = commands.spawn((CopieSilhouette, mesh.clone(), MeshMaterial3d(h.clone()), Transform::IDENTITY, bevy::light::NotShadowCaster, ChildOf(m)));
        if let Some(s) = squelette {
            copie.insert(s.clone());
        }
        commands.entity(m).insert(AvecSilhouette);
    }
}

/// Preregleur de la vue du dessus (par-dessus le classique), impose tant qu'elle est active,
/// restaure a la sortie ; rien n'est enregistre.
///
/// TSK-1447 : avec l'ecran partage, son preregleur reimpose ses valeurs toutes les deux secondes. Tant que la vue
/// du dessus est active, ses propres valeurs y sont reposees et deviennent la reference de ce controle ; a sa
/// sortie, le controle de l'ecran partage remet les siennes.
fn prereglage_system(world: &mut World, mut avant: Local<Option<Vec<(&'static str, String)>>>) {
    let active = world.get_resource::<VueDessus>().is_some_and(|v| v.active);
    let partage = world.get_resource::<crate::ecran_partage::PrereglageEcranPartage>().is_some_and(|p| p.avant.is_some());
    if active && partage && avant.is_some() {
        let a_jour = {
            let lues = &world.resource::<crate::ecran_partage::PrereglageEcranPartage>().lues;
            quest3d_vue_dessus::prereglage::PREREGLAGE_VUE_DESSUS.iter().all(|(nom, v)| lues.iter().find(|(n, _)| n == nom).is_none_or(|(_, l)| !crate::prereglage_classique::differe(l, v)))
        };
        if !a_jour {
            let registre = world.get_resource::<quest3d_features::FeatureCvarRegistry>().cloned().unwrap_or_else(crate::options_quest3d::registre);
            // Celui de l'ecran partage, puis celui du dessus par-dessus (l'imposition de la vue a pu remettre le classique).
            let valeurs = quest3d_vue_dessus::prereglage::par_dessus(&crate::prereglage_classique::prereglage_ecran_partage());
            crate::prereglage_classique::imposer(world, &registre, &valeurs);
            let lues = crate::prereglage_classique::relire(world, &registre, &crate::prereglage_classique::prereglage_ecran_partage());
            world.resource_mut::<crate::ecran_partage::PrereglageEcranPartage>().lues = lues;
            info!("[vue dessus] preregleur repose par-dessus celui de l'ecran partage");
        }
    }
    if active == avant.is_some() {
        return;
    }
    let registre = world.get_resource::<quest3d_features::FeatureCvarRegistry>().cloned().unwrap_or_else(crate::options_quest3d::registre);
    if active {
        let valeurs = quest3d_vue_dessus::prereglage::par_dessus(crate::prereglage_classique::PREREGLAGE_CLASSIQUE);
        let v = crate::prereglage_classique::imposer(world, &registre, &valeurs);
        info!("[vue dessus] preregleur impose ({} reglages, restaures a la sortie)", v.len());
        *avant = Some(v);
    } else if let Some(v) = avant.take() {
        crate::prereglage_classique::restaurer(world, &registre, &v);
        info!("[vue dessus] preregleur retire, {} reglages restaures", v.len());
    }
}

/// Sortie du monde : plus de vue du dessus (ombres, ciel, preregleur et prepasse restaures ; les
/// occultants estompes partent avec le monde).
fn sortir_system(
    mut vue: ResMut<VueDessus>,
    mut ombres: ResMut<crate::shadows::ShadowSettings>,
    mut ciel: Query<&mut Visibility, With<crate::sky::SkyDome>>,
) {
    vue.active = false;
    vue.suspendue = false;
    vue.melange = 0.0;
    vue.interieur = default();
    restaurer_ombres_et_ciel(&mut vue, &mut ombres, &mut ciel);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sans vue du dessus voulue, la camera du suivi, l'intention et les ombres ne bougent pas.
    #[test]
    fn tsk1439_sans_vue_du_dessus_rien_ne_change() {
        let mut app = App::new();
        app.insert_resource(VueDessus::nouvelle(true))
            .init_resource::<Time>()
            .init_resource::<crate::shadows::ShadowSettings>()
            .insert_resource(crate::net_movement::IntentionDeMouvement { gauche: true, ..default() })
            .init_resource::<avian3d::collider_tree::ColliderTrees>()
            .add_systems(Update, camera_system);
        let pose = Transform::from_xyz(1.0, 2.0, 3.0);
        app.world_mut().spawn((FollowCamera::default(), pose));
        app.world_mut().spawn((Avatar, Transform::default()));
        let ombres = app.world().resource::<crate::shadows::ShadowSettings>().shadow_distance;
        app.update();
        let mut q = app.world_mut().query_filtered::<&Transform, With<FollowCamera>>();
        assert_eq!(*q.single(app.world()).unwrap(), pose);
        let i = *app.world().resource::<crate::net_movement::IntentionDeMouvement>();
        assert!(i.gauche && !i.avant, "intention inchangee");
        assert_eq!(app.world().resource::<crate::shadows::ShadowSettings>().shadow_distance, ombres);
    }

    /// Vue du dessus voulue : le pas de cote part en « avant » et la camera passe au-dessus du joueur.
    #[test]
    fn tsk1439_la_vue_du_dessus_pose_la_camera_et_l_intention() {
        let mut app = App::new();
        let mut vue = VueDessus::nouvelle(true);
        vue.active = true;
        vue.melange = 1.0;
        app.insert_resource(vue)
            .init_resource::<Time>()
            .init_resource::<crate::shadows::ShadowSettings>()
            .insert_resource(crate::net_movement::IntentionDeMouvement { gauche: true, ..default() })
            .init_resource::<avian3d::collider_tree::ColliderTrees>()
            .add_systems(Update, camera_system);
        app.world_mut().spawn((FollowCamera::default(), Transform::default()));
        app.world_mut().spawn((Avatar, Transform::from_xyz(5.0, 10.0, -2.0)));
        app.update();
        let i = *app.world().resource::<crate::net_movement::IntentionDeMouvement>();
        assert!(i.avant && !i.gauche, "avant seul");
        let mut q = app.world_mut().query_filtered::<&Transform, With<FollowCamera>>();
        let t = *q.single(app.world()).unwrap();
        let attendu = cam::pose(Vec3::new(5.0, 11.0, -2.0), cam::TANGAGE, cam::LACET, cam::distance_du_dessus(FollowCamera::default().distance));
        assert!((t.translation - attendu.translation).length() < 1e-3, "{} contre {}", t.translation, attendu.translation);
        assert_eq!(app.world().resource::<crate::shadows::ShadowSettings>().num_cascades, 2);
    }

    /// Scene : joueur a l'origine, camera du dessus au sud ; un arbre (tronc standard, feuillage au vent, halo
    /// melange), une cheminee (doodad de WMO, sa propre boite, meme materiau que le tronc) et un petit decor,
    /// tous entre la camera et le joueur. Rend l'app, les entites et les materiaux d'origine (opaque, feuillage).
    fn scene_d_occultants(vue: VueDessus) -> (App, [Entity; 5], Handle<StandardMaterial>, Handle<FoliageMaterial>) {
        let mut app = App::new();
        app.insert_resource(vue)
            .init_resource::<Time>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<Assets<FoliageMaterial>>()
            .init_resource::<Assets<MateriauFondu>>()
            .init_resource::<Assets<MateriauFonduFeuillage>>()
            .init_resource::<CopiesTramees>()
            .add_systems(Update, occultants_system);
        let opaque = app.world_mut().resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::default());
        let melange = app.world_mut().resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial { alpha_mode: AlphaMode::Blend, ..default() });
        let feuilles = StandardMaterial { alpha_mode: AlphaMode::Mask(0.5), ..default() };
        let vent = app.world_mut().resource_mut::<Assets<FoliageMaterial>>().add(FoliageMaterial { base: feuilles, extension: default() });
        app.world_mut().spawn((FollowCamera::default(), Transform::from_xyz(0.0, 18.0, 12.6)));
        app.world_mut().spawn((Avatar, Transform::default()));
        let arbre = app.world_mut().spawn((crate::foliage::Foliage, GlobalTransform::from_xyz(0.0, 0.0, 6.0))).id();
        let boite = Aabb::from_min_max(Vec3::new(-2.0, 6.0, -2.0), Vec3::new(2.0, 12.0, 2.0));
        let partie = |app: &mut App| app.world_mut().spawn((boite, GlobalTransform::from_xyz(0.0, 0.0, 6.0), ChildOf(arbre))).id();
        let tronc = partie(&mut app);
        app.world_mut().entity_mut(tronc).insert(MeshMaterial3d(opaque.clone()));
        let feuillage = partie(&mut app);
        app.world_mut().entity_mut(feuillage).insert(MeshMaterial3d(vent.clone()));
        let halo = partie(&mut app);
        app.world_mut().entity_mut(halo).insert(MeshMaterial3d(melange));
        let doodad = |app: &mut App, demi: f32, z: f32| {
            let c = Vec3::new(0.0, 9.0, 0.0);
            app.world_mut()
                .spawn((crate::sons_des_doodads::ModeleDeDoodad("x.m2".into()), MeshMaterial3d(opaque.clone()), Aabb::from_min_max(c - demi, c + demi), GlobalTransform::from_xyz(0.5, 0.0, z)))
                .id()
        };
        let cheminee = doodad(&mut app, 1.0, 5.0);
        let petit = doodad(&mut app, 0.3, 4.0);
        (app, [tronc, feuillage, halo, cheminee, petit], opaque, vent)
    }

    fn avancer(app: &mut App, secondes: f32) {
        for _ in 0..(secondes / 0.05).round() as u32 {
            app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_millis(50));
            app.update();
        }
    }

    fn tag(app: &App, e: Entity) -> Option<u32> {
        app.world().get::<MeshTag>(e).map(|t| t.value)
    }

    /// E3 (T3) : les occultants recoivent la copie tramee de leur materiau (une par materiau de base, feuillage
    /// compris) et descendent au plancher ; a la sortie de la vue ils remontent en fondu puis reprennent leur
    /// materiau d'origine. Le halo (melange) et le petit decor ne sont pas touches.
    #[test]
    fn tsk1439_les_occultants_s_estompent_puis_reviennent() {
        let mut vue = VueDessus::nouvelle(true);
        vue.active = true;
        vue.melange = 1.0;
        let (mut app, [tronc, feuillage, halo, cheminee, petit], opaque, vent) = scene_d_occultants(vue);
        avancer(&mut app, 0.15);
        assert!(tag(&app, tronc).is_none(), "hysteresis : pas encore marque");
        avancer(&mut app, 0.85);
        let plancher = fondu::niveau(fondu::OPACITE_MIN) as u32;
        for e in [tronc, feuillage, cheminee] {
            assert_eq!(tag(&app, e), Some(plancher), "au plancher");
        }
        let copie = |e: Entity| app.world().get::<MeshMaterial3d<MateriauFondu>>(e).map(|m| m.0.id());
        assert!(copie(tronc).is_some() && copie(tronc) == copie(cheminee), "une copie par materiau de base");
        assert!(app.world().get::<MeshMaterial3d<StandardMaterial>>(tronc).is_none(), "materiau d'origine retire");
        assert!(app.world().get::<MeshMaterial3d<MateriauFonduFeuillage>>(feuillage).is_some(), "feuillage : copie au vent");
        assert!(app.world().get::<MeshMaterial3d<FoliageMaterial>>(feuillage).is_none());
        let base = app.world().resource::<Assets<MateriauFondu>>().get(copie(tronc).unwrap()).unwrap().base.alpha_mode;
        assert_eq!(base, AlphaMode::Mask(0.0), "fragment de prepasse");
        assert!(tag(&app, halo).is_none() && app.world().get::<MeshMaterial3d<StandardMaterial>>(halo).is_some(), "melange : opaque");
        assert!(tag(&app, petit).is_none(), "trop petit pour etre candidat");

        let mut v = app.world_mut().resource_mut::<VueDessus>();
        v.active = false;
        v.melange = 0.0;
        avancer(&mut app, 0.1);
        let t = tag(&app, tronc);
        assert!(t.is_some_and(|n| n > 0 && n < plancher), "remonte en fondu, pas d'un coup : {t:?}");
        avancer(&mut app, 0.5);
        for e in [tronc, cheminee] {
            assert!(tag(&app, e).is_none() && app.world().get::<MeshMaterial3d<MateriauFondu>>(e).is_none());
            assert_eq!(app.world().get::<MeshMaterial3d<StandardMaterial>>(e).map(|m| m.0.id()), Some(opaque.id()), "materiau d'origine rendu");
        }
        assert_eq!(app.world().get::<MeshMaterial3d<FoliageMaterial>>(feuillage).map(|m| m.0.id()), Some(vent.id()));
        assert!(app.world().get::<MateriauDOrigine>(tronc).is_none());
        assert!(app.world().resource::<CopiesTramees>().standard.is_empty(), "cache vide hors de la vue");
    }

    /// Sans vue du dessus voulue, aucun maillage n'est touche.
    #[test]
    fn tsk1439_sans_vue_du_dessus_rien_n_est_estompe() {
        let (mut app, entites, _, _) = scene_d_occultants(VueDessus::nouvelle(true));
        avancer(&mut app, 1.0);
        for e in entites {
            assert!(tag(&app, e).is_none());
            assert!(app.world().get::<MeshMaterial3d<MateriauFondu>>(e).is_none() && app.world().get::<MeshMaterial3d<MateriauFonduFeuillage>>(e).is_none());
        }
        assert!(app.world().resource::<Assets<MateriauFondu>>().is_empty());
    }

    /// TSK-1447 : vue du dessus pendant l'ecran partage : ses reglages tiennent malgre le controle des deux secondes
    /// de l'ecran partage, et ceux de l'ecran partage reviennent a sa sortie.
    #[test]
    fn tsk1447_les_preregleurs_de_la_vue_et_de_l_ecran_partage_ne_se_battent_pas() {
        let mut app = App::new();
        app.init_resource::<crate::shadows::ShadowSettings>()
            .init_resource::<crate::settings::PostTraitement>()
            .init_resource::<crate::sky::GameTimeState>()
            .init_resource::<crate::volumetric::VolumetricSettings>()
            .init_resource::<crate::water::QualiteDeLEau>()
            .init_resource::<crate::settings::AntiCrenelage>()
            .init_resource::<crate::tiles::ViewDistance>()
            .init_resource::<crate::decors_animes::DecorsAnimes>()
            .init_resource::<crate::cadence::Cadence>()
            .init_resource::<crate::accessibilite::Accessibilite>()
            .init_resource::<crate::ecran_partage::PrereglageEcranPartage>()
            .init_resource::<Time>()
            .insert_resource(crate::ecran_partage::EcranPartage { actif: true })
            .insert_resource(VueDessus::nouvelle(true))
            .add_systems(Update, (crate::ecran_partage::prereglage_ecran_partage_system, prereglage_system).chain());
        app.world_mut().spawn(crate::ecran_partage::CameraJoueur2::default());
        let rayon = |app: &App| app.world().resource::<crate::tiles::ViewDistance>().radius;
        let avancer = |app: &mut App, s: u64| {
            for _ in 0..s * 4 {
                app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_millis(250));
                app.update();
            }
        };
        avancer(&mut app, 1);
        let partage = rayon(&app);
        app.world_mut().resource_mut::<VueDessus>().active = true;
        avancer(&mut app, 5);
        assert_eq!(rayon(&app), 1, "distance de vue du dessus tenue");
        app.world_mut().resource_mut::<VueDessus>().active = false;
        avancer(&mut app, 3);
        assert_eq!(rayon(&app), partage, "celle de l'ecran partage revient");
    }

    /// T5 : une copie de silhouette par maillage du joueur (squelette compris), une seule fois ; retiree hors de la vue.
    #[test]
    fn tsk1439_la_silhouette_suit_la_vue() {
        let mut vue = VueDessus::nouvelle(true);
        vue.active = true;
        vue.melange = 1.0;
        let mut app = App::new();
        app.insert_resource(vue).init_resource::<Assets<MateriauSilhouette>>().add_systems(Update, silhouette_system);
        let avatar = app.world_mut().spawn((Avatar, Transform::default())).id();
        let modele = app.world_mut().spawn(ChildOf(avatar)).id();
        let corps = app.world_mut().spawn((Mesh3d(Handle::default()), MeshMaterial3d::<StandardMaterial>(Handle::default()), SkinnedMesh::default(), ChildOf(modele))).id();
        let cercle = app.world_mut().spawn((Mesh3d(Handle::default()), ChildOf(avatar))).id();
        let decor = app.world_mut().spawn((Mesh3d(Handle::default()), MeshMaterial3d::<StandardMaterial>(Handle::default()))).id();
        app.update();
        app.update();
        let mut q = app.world_mut().query_filtered::<(&ChildOf, Has<SkinnedMesh>), With<CopieSilhouette>>();
        let copies: Vec<(Entity, bool)> = q.iter(app.world()).map(|(p, s)| (p.parent(), s)).collect();
        assert_eq!(copies, vec![(corps, true)], "le corps seul (ni cercle sans materiau standard, ni decor), une fois");
        assert!(app.world().get::<AvecSilhouette>(cercle).is_none() && app.world().get::<AvecSilhouette>(decor).is_none());

        app.world_mut().resource_mut::<VueDessus>().active = false;
        app.world_mut().resource_mut::<VueDessus>().melange = 0.0;
        app.update();
        assert_eq!(app.world_mut().query_filtered::<(), With<CopieSilhouette>>().iter(app.world()).count(), 0);
        assert!(app.world().get::<AvecSilhouette>(corps).is_none());
    }
}
