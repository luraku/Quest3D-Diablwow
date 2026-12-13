//! TSK-1439 (DEC-050), etape E2 : commandes de la vue du dessus a la manette.
//!
//! - Stick gauche analogique, relatif a l'ecran : il ne passe plus par les actions ZQSD de la manette
//!   (`manette::actions_de`, huit directions) mais par `SuiviDUnite::direction`, que `follow_camera_system`
//!   applique deja sans touche tenue (chemin de `/follow` : l'avatar se tourne vers le deplacement et
//!   l'intention part en « avant »).
//! - Stick droit : visee. A l'arret, l'avatar se tourne vers elle (`SET_FACING` par `send_movement_system`) ;
//!   la visee assistee (decision 6, CVar `quest3dVueDessusVisee`) prend pour cible l'ennemi le plus pertinent.
//! - `MSG_MOVE_SET_FACING` en mouvement, a debit limite, comme le battement du joueur 2 de l'ecran partage
//!   porte son orientation : sans lui, le serveur extrapole l'ancienne direction jusqu'au battement suivant.
//!
//! Sans vue du dessus en vigueur, aucun de ces systemes ne touche a rien.

use std::collections::HashSet;

use bevy::input::gamepad::Gamepad;
use bevy::prelude::*;
use quest3d_net::world::movement::{drapeaux, MovementInfo};
use quest3d_net::world::{opcodes, WorldCommand};
use quest3d_vue_dessus::camera::LACET;
use quest3d_vue_dessus::visee::{choisir_la_cible, DebitOrientation};
use quest3d_vue_dessus::VueDessus;

use crate::camera_follow::{follow_camera_system, Avatar};
use crate::keybindings::Action;
use crate::net_entities::{NameKey, NameplateStats, RemoteEntity};

/// Sticks de la manette du joueur 1 lus pour la vue du dessus (zone morte appliquee), nuls hors de la vue.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq)]
pub struct SticksDuDessus {
    pub gauche: Vec2,
    pub droit: Vec2,
}

pub struct CommandesDuDessusPlugin;

impl Plugin for CommandesDuDessusPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SticksDuDessus>()
            .add_systems(PreUpdate, lire_les_sticks_system.after(crate::manette::lire_la_manette_system))
            .add_systems(
                Update,
                (
                    diriger_system.after(crate::suivi_d_unite::suivre_une_unite_system).before(follow_camera_system),
                    viser_system.after(follow_camera_system).before(crate::net_movement::send_movement_system),
                    orientation_en_mouvement_system.after(crate::net_movement::send_movement_system),
                )
                    .run_if(in_state(crate::AppState::InGame)),
            );
    }
}

pub(crate) const DEPLACEMENTS: [Action; 4] = [Action::MoveForward, Action::MoveBackward, Action::StrafeLeft, Action::StrafeRight];

/// Lit les sticks de la premiere manette en vue du dessus et retire les deplacements ZQSD que
/// `lire_la_manette_system` en a tires (le stick gauche passe en analogique par [`diriger_system`]).
pub(crate) fn lire_les_sticks_system(
    vue: Res<VueDessus>,
    reglages: Res<crate::manette::Manette>,
    etat: Res<crate::manette::EtatManette>,
    manettes: Query<&Gamepad>,
    ecran_partage: Option<Res<crate::ecran_partage::EcranPartage>>,
    mut sticks: ResMut<SticksDuDessus>,
) {
    let m = manettes.iter().next().filter(|_| vue.en_vigueur() && reglages.active && !etat.mode_curseur && !ecran_partage.is_some_and(|e| e.actif));
    let Some(m) = m else {
        if *sticks != SticksDuDessus::default() {
            *sticks = SticksDuDessus::default();
        }
        return;
    };
    let zone = reglages.zone_morte;
    let filtre = |s: Vec2| if s.length() < zone { Vec2::ZERO } else { s.clamp_length_max(1.0) };
    *sticks = SticksDuDessus { gauche: filtre(m.left_stick()), droit: filtre(m.right_stick()) };
    if DEPLACEMENTS.iter().any(|a| crate::manette::manette_tient(*a)) {
        reecrire_les_actions(|tenues, declenchees| {
            for a in DEPLACEMENTS {
                tenues.remove(&a);
                declenchees.remove(&a);
            }
        });
    }
}

/// Reecrit les actions tenues et declenchees de la manette a cette image (`manette::poser_les_actions`).
pub(crate) fn reecrire_les_actions(f: impl FnOnce(&mut HashSet<Action>, &mut HashSet<Action>)) {
    let mut tenues: HashSet<Action> = Action::ALL.iter().copied().filter(|a| crate::manette::manette_tient(*a)).collect();
    let mut declenchees: HashSet<Action> = tenues.iter().copied().filter(|a| crate::manette::manette_a_declenche(*a)).collect();
    f(&mut tenues, &mut declenchees);
    let precedentes = tenues.difference(&declenchees).copied().collect();
    crate::manette::poser_les_actions(tenues, &precedentes);
}

/// Direction de deplacement (scene, horizontale) d'un stick relatif a l'ecran (lacet fixe de la vue).
fn direction_du_stick(stick: Vec2) -> Option<Vec3> {
    quest3d_multi::entrees::deplacement_du_stick(stick, 1e-3, LACET).map(|d| d.normalize_or_zero())
}

/// Stick gauche : la direction passe par `SuiviDUnite::direction` (lue par `follow_camera_system` quand aucune
/// touche n'est tenue). Un `/follow` en cours garde la main.
fn diriger_system(vue: Res<VueDessus>, sticks: Res<SticksDuDessus>, mut suivi: ResMut<crate::suivi_d_unite::SuiviDUnite>) {
    if !vue.en_vigueur() || suivi.guid.is_some() {
        return;
    }
    if let Some(d) = direction_du_stick(sticks.gauche) {
        suivi.direction = Some(d);
    }
}

/// Un ennemi pour la visee et le clic : creature vivante, attaquable, sans role de PNJ (vendeur, dialogue...).
pub(crate) fn est_ennemi(remote: &RemoteEntity, stats: &NameplateStats, horde: bool) -> bool {
    matches!(remote.name_key, Some(NameKey::Creature(_))) && !stats.is_dead && stats.health != Some(0) && stats.attaquable(horde) && stats.npc_flags.unwrap_or(0) == 0
}

/// Stick droit : a l'arret, l'avatar fait face a la visee ; la visee assistee choisit la cible.
#[allow(clippy::too_many_arguments)] // systeme Bevy, un parametre par ressource ou requete
fn viser_system(
    vue: Res<VueDessus>,
    sticks: Res<SticksDuDessus>,
    intention: Option<Res<crate::net_movement::IntentionDeMouvement>>,
    appearance: Res<crate::net_movement::LocalPlayerAppearance>,
    world_conn: Res<crate::net_movement::WorldConnection>,
    mut cible: ResMut<crate::combat_target::CurrentTarget>,
    mut avatar_q: Query<&mut Transform, With<Avatar>>,
    remote_q: Query<(&RemoteEntity, &NameplateStats, &GlobalTransform)>,
) {
    if !vue.en_vigueur() {
        return;
    }
    let Some(visee) = direction_du_stick(sticks.droit) else { return };
    let Ok(mut avatar) = avatar_q.single_mut() else { return };
    if !intention.is_some_and(|i| i.avant) {
        let r = crate::camera_follow::cap_apres_deplacement(avatar.rotation, visee);
        if avatar.rotation != r {
            avatar.rotation = r;
        }
    }
    if !vue.visee_assistee {
        return;
    }
    let horde = crate::net_entities::race_is_horde(appearance.race);
    let candidats: Vec<(u64, Vec3)> = remote_q.iter().filter(|(r, s, _)| est_ennemi(r, s, horde)).map(|(r, _, t)| (r.guid, t.translation())).collect();
    if let Some(g) = choisir_la_cible(avatar.translation, visee, &candidats, cible.0) {
        if cible.0 != Some(g) {
            info!("[vue dessus] visee assistee : cible 0x{g:X}");
            cible.0 = Some(g);
            world_conn.send(WorldCommand::SetSelection(g));
        }
    }
}

/// Drapeaux d'un mouvement en course au sol ou a la nage (ceux de `send_movement_system` pour la meme intention ;
/// le vol et la chute suspendent la vue ou sont exclus).
fn drapeaux_de(i: &crate::net_movement::IntentionDeMouvement) -> u32 {
    let mut f = drapeaux::FORWARD;
    for (oui, d) in [
        (i.marche, drapeaux::WALKING),
        (i.nage, drapeaux::SWIMMING),
        (i.peut_voler, drapeaux::CAN_FLY),
        (i.marche_sur_l_eau, drapeaux::WATERWALKING),
        (i.chute_lente, drapeaux::FALLING_SLOW),
        (i.vol_stationnaire, drapeaux::HOVER),
        (i.sans_gravite, drapeaux::DISABLE_GRAVITY),
    ] {
        if oui {
            f |= d;
        }
    }
    f
}

/// `MSG_MOVE_SET_FACING` en mouvement (etude § 3.1), au-dela de 0,1 rad et au plus a 10 Hz.
#[allow(clippy::too_many_arguments)] // systeme Bevy, un parametre par ressource ou requete
fn orientation_en_mouvement_system(
    time: Res<Time>,
    vue: Res<VueDessus>,
    status: Res<crate::net_movement::WorldStatusRes>,
    world_conn: Res<crate::net_movement::WorldConnection>,
    origin: Res<crate::tiles::WorldOrigin>,
    intention: Option<Res<crate::net_movement::IntentionDeMouvement>>,
    (controle, arrimage): (Option<Res<crate::settings::ControleDuJoueur>>, Option<Res<crate::transports::ArrimageDuJoueur>>),
    avatar_q: Query<&Transform, With<Avatar>>,
    mut debit: Local<DebitOrientation>,
) {
    let i = intention.as_deref().copied().unwrap_or_default();
    let pris = controle.is_some_and(|c| c.en_vehicule || c.en_trajectoire || c.en_cinematique || c.mover.is_some()) || arrimage.is_some_and(|a| a.envoi.is_some());
    let en_monde = matches!(status.0, crate::net_movement::WorldStatus::InWorld { .. });
    let Ok(avatar) = avatar_q.single() else { return };
    let en_mouvement = vue.en_vigueur() && en_monde && !pris && i.avant && !i.en_l_air;
    let orientation = crate::net_movement::orientation_serveur(avatar.rotation, crate::camera_follow::M2_YAW_OFF);
    if !debit.maj(orientation, en_mouvement, time.delta_secs()) {
        return;
    }
    let (x, y) = crate::coords::to_world(avatar.translation.x, avatar.translation.z, origin.x, origin.y);
    let info = MovementInfo { x, y, z: avatar.translation.y, orientation, flags: drapeaux_de(&i), ..Default::default() };
    world_conn.send(WorldCommand::Mouvement { opcode: opcodes::MSG_MOVE_SET_FACING, info });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{channel, Receiver};
    use std::sync::Mutex;

    fn connexion() -> (crate::net_movement::WorldConnection, Receiver<WorldCommand>) {
        let (commands_tx, commandes) = channel();
        let (_tx, events_rx) = channel();
        (crate::net_movement::WorldConnection { handle: Mutex::new(Some(quest3d_net::world::WorldHandle { events_rx, commands_tx })) }, commandes)
    }

    fn vue(active: bool) -> VueDessus {
        let mut v = VueDessus::nouvelle(true);
        v.active = active;
        v.melange = if active { 1.0 } else { 0.0 };
        v
    }

    /// Course en tournant (un quart de tour par seconde) pendant une seconde ; rend les opcodes envoyes.
    fn courir_en_tournant(active: bool) -> Vec<u16> {
        let (conn, rx) = connexion();
        let mut app = App::new();
        app.insert_resource(vue(active))
            .init_resource::<Time>()
            .insert_resource(conn)
            .insert_resource(crate::net_movement::WorldStatusRes(crate::net_movement::WorldStatus::InWorld { player_guid: 1, map_id: 0 }))
            .insert_resource(crate::tiles::WorldOrigin { x: 0.0, y: 0.0 })
            .insert_resource(crate::net_movement::IntentionDeMouvement { avant: true, ..default() })
            .add_systems(Update, orientation_en_mouvement_system);
        let avatar = app.world_mut().spawn((Avatar, Transform::default())).id();
        for n in 0..60 {
            app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_micros(16_667));
            app.world_mut().get_mut::<Transform>(avatar).unwrap().rotation = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2 * n as f32 / 60.0);
            app.update();
        }
        rx.try_iter()
            .map(|c| match c {
                WorldCommand::Mouvement { opcode, info } => {
                    assert_eq!(info.flags, drapeaux::FORWARD);
                    opcode
                }
                _ => 0,
            })
            .collect()
    }

    /// E2 : en vue du dessus, une course qui tourne envoie des `SET_FACING` a 10 Hz au plus ; hors de la vue, rien.
    #[test]
    fn tsk1439_set_facing_en_mouvement_et_identite_hors_vue() {
        let envois = courir_en_tournant(true);
        assert!((5..=10).contains(&envois.len()), "{} envois", envois.len());
        assert!(envois.iter().all(|o| *o == opcodes::MSG_MOVE_SET_FACING));
        assert!(courir_en_tournant(false).is_empty(), "hors vue du dessus : aucun paquet de plus");
    }

    /// E2 : le stick gauche passe par la direction du suivi (relative a l'ecran, nord en haut) ; hors de la vue
    /// ou pendant un `/follow`, la direction n'est pas touchee.
    #[test]
    fn tsk1439_le_stick_gauche_dirige_en_analogique() {
        let lancer = |active: bool, suivi: crate::suivi_d_unite::SuiviDUnite| {
            let mut app = App::new();
            app.insert_resource(vue(active)).insert_resource(SticksDuDessus { gauche: Vec2::new(0.5, 0.5), droit: Vec2::ZERO }).insert_resource(suivi).add_systems(Update, diriger_system);
            app.update();
            app.world().resource::<crate::suivi_d_unite::SuiviDUnite>().direction
        };
        let d = lancer(true, default()).expect("direction");
        assert!((d - Vec3::new(1.0, 0.0, -1.0).normalize()).length() < 1e-5, "nord-est a l'ecran : {d}");
        assert_eq!(lancer(false, default()), None, "hors vue : inchange");
        let follow = crate::suivi_d_unite::SuiviDUnite { guid: Some(5), nom: "x".into(), direction: Some(Vec3::X) };
        assert_eq!(lancer(true, follow), Some(Vec3::X), "/follow garde la main");
    }

    /// E2 : stick droit vers l'est, a l'arret : l'avatar se tourne et la visee assistee prend l'ennemi de l'axe
    /// (pas le PNJ vendeur, pas l'ennemi hors cone) ; CVar coupee : orientation seule ; hors vue : rien.
    #[test]
    fn tsk1439_la_visee_assistee_choisit_l_ennemi_dans_l_axe() {
        let lancer = |v: VueDessus| {
            let (conn, rx) = connexion();
            let mut app = App::new();
            app.insert_resource(v)
                .insert_resource(SticksDuDessus { gauche: Vec2::ZERO, droit: Vec2::new(1.0, 0.0) })
                .init_resource::<crate::net_movement::LocalPlayerAppearance>()
                .init_resource::<crate::combat_target::CurrentTarget>()
                .insert_resource(conn)
                .add_systems(Update, viser_system);
            app.world_mut().spawn((Avatar, Transform::default()));
            let stats = |flags: u32| NameplateStats { health: Some(10), npc_flags: Some(flags), ..default() };
            let unite = |guid: u64, p: Vec3, s: NameplateStats| (RemoteEntity { guid, base_color: Color::WHITE, name_key: Some(NameKey::Creature(1)) }, s, GlobalTransform::from_translation(p));
            app.world_mut().spawn(unite(10, Vec3::new(5.0, 0.0, 0.0), stats(0x80)));
            app.world_mut().spawn(unite(11, Vec3::new(12.0, 0.0, 1.0), stats(0)));
            app.world_mut().spawn(unite(12, Vec3::new(0.0, 0.0, -4.0), stats(0)));
            app.update();
            let mut q = app.world_mut().query_filtered::<&Transform, With<Avatar>>();
            let r = q.single(app.world()).unwrap().rotation;
            (app.world().resource::<crate::combat_target::CurrentTarget>().0, r, rx.try_iter().count())
        };
        let est = crate::camera_follow::cap_apres_deplacement(Quat::IDENTITY, Vec3::X);
        let (c, r, n) = lancer(vue(true));
        assert_eq!((c, n), (Some(11), 1), "ennemi dans l'axe, une selection envoyee");
        assert!(r.angle_between(est) < 1e-4);
        let mut sans = vue(true);
        sans.visee_assistee = false;
        let (c, r, _) = lancer(sans);
        assert_eq!(c, None);
        assert!(r.angle_between(est) < 1e-4, "orientation gardee sans assistance");
        assert_eq!(lancer(vue(false)), (None, Quat::IDENTITY, 0), "hors vue : rien");
    }
}
