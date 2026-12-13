//! TSK-745 -- survol de cinematique du moteur (arrivee d'un nouveau personnage).
//!
//! Le serveur envoie `SMSG_TRIGGER_CINEMATIC` (sequence de
//! `CinematicSequences.dbc`) ; la sequence nomme une camera de
//! `CinematicCamera.dbc` (modele `.mdx` -> fichier `.m2`, origine monde et
//! orientation). Le client lit la camera M2 (`quest3d_formats::m2_camera`), la
//! convertit en positions monde avec la formule du serveur
//! (`M2Stores.cpp::TranslateLocation`), puis fait voler la camera du jeu.
//!
//! Protocole : `CMSG_NEXT_CINEMATIC_CAMERA` au premier image du survol,
//! `CMSG_COMPLETE_CINEMATIC` a la fin ou au saut (Echap).
//!
//! TSK-984 lot V : roulis et champ de vision de la camera M2 appliques, HUD
//! cache (`UIParent`), clavier bloque (`ControleDuJoueur::en_cinematique`),
//! fondu depuis et vers le noir, bandes noires.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::sync::atomic::{AtomicU32, Ordering};

use bevy::prelude::*;
use quest3d_formats::dbc::DbcTable;
use quest3d_formats::m2_camera::{lire_cameras, CameraM2};
use quest3d_net::world::dispatch::WorldCommand;

use crate::net_shared::WorldConnection;
use crate::AppState;

/// Sequence demandee par le serveur, 0 = aucune (le reseau tourne dans un
/// systeme qui n'a plus de place pour un parametre de plus).
static DEMANDE: AtomicU32 = AtomicU32::new(0);

pub fn demander(sequence: u32) {
    DEMANDE.store(sequence, Ordering::Relaxed);
}

/// Position monde d'un point M2 (`base + decalage`) : formule du serveur.
pub fn vers_monde(origine: [f32; 3], orientation: f32, p: [f32; 3]) -> [f32; 3] {
    let distance = (p[0] * p[0] + p[1] * p[1]).sqrt();
    let mut angle = p[0].atan2(p[1]) - orientation;
    if angle < 0.0 {
        angle += std::f32::consts::TAU;
    }
    [origine[0] + distance * angle.sin(), origine[1] + distance * angle.cos(), origine[2] + p[2]]
}

pub struct Survol {
    camera: CameraM2,
    origine: [f32; 3],
    orientation: f32,
}

impl Survol {
    /// Position et cible monde a `t` ms.
    pub fn a(&self, t: u32) -> Option<([f32; 3], [f32; 3])> {
        let (p, c) = self.camera.a(t)?;
        Some((vers_monde(self.origine, self.orientation, p), vers_monde(self.origine, self.orientation, c)))
    }
    pub fn duree_ms(&self) -> u32 {
        self.camera.duree_ms()
    }
    /// Roulis (radians) a `t` ms, 0 sans piste.
    pub fn roulis_a(&self, t: u32) -> f32 {
        self.camera.roulis.echantillon(t).unwrap_or(0.0)
    }
    /// Champ de vision vertical de la camera M2 (radians), borne a des valeurs sensees.
    pub fn fov(&self) -> f32 {
        self.camera.fov.clamp(0.2, 2.5)
    }
}

/// Duree des fondus d'entree et de sortie, en ms.
const FONDU_MS: f32 = 1000.0;
/// Hauteur des bandes noires, en part de la hauteur virtuelle.
const PART_DES_BANDES: f32 = 0.12;
const Z_VOILE: f32 = 880.0;

/// Voile noir (fondu) et bandes de la cinematique, sur la camera 2D.
#[derive(Component)]
pub struct VoileDeCinematique {
    fondu: bool,
}

/// Camera 2D qui ne dessine que le voile et les bandes pendant le survol (couche 7) : la camera de
/// l'interface est eteinte, car `UIParent:Hide()` ne retire rien de l'arene deja exportee et le HUD
/// restait dessine sous les bandes, rogne de 12 % en haut et en bas.
#[derive(Component)]
pub struct CameraDuVoile;

const COUCHE_DU_VOILE: usize = 7;

/// Opacite du voile a `ecoule` ms sur `duree` ms : noir au depart, transparent, puis noir a la fin.
pub fn opacite_du_voile(ecoule_ms: f32, duree_ms: f32) -> f32 {
    let entree = 1.0 - (ecoule_ms / FONDU_MS).clamp(0.0, 1.0);
    let sortie = 1.0 - ((duree_ms - ecoule_ms) / FONDU_MS).clamp(0.0, 1.0);
    entree.max(sortie).clamp(0.0, 1.0)
}

/// Charge le survol d'une sequence depuis les DBC et le M2 du client.
pub fn charger(mpq: &quest3d_mpq::MpqSet, sequence: u32) -> Result<Survol, String> {
    let lire = |nom: &str| mpq.read(&format!(r"DBFilesClient\{nom}.dbc")).ok_or_else(|| format!("{nom}.dbc absent"));
    let sequences = DbcTable::parse(&lire("CinematicSequences")?).map_err(|e| format!("CinematicSequences : {e}"))?;
    let cameras = DbcTable::parse(&lire("CinematicCamera")?).map_err(|e| format!("CinematicCamera : {e}"))?;
    let id_camera = sequences.get_row(sequence).ok_or_else(|| format!("sequence {sequence} inconnue"))?.get_u32(2);
    let c = cameras.get_row(id_camera).ok_or_else(|| format!("camera {id_camera} inconnue"))?;
    let modele = c.get_string(1).replace(".mdx", ".m2").replace(".MDX", ".m2");
    let octets = mpq.read(&modele).ok_or_else(|| format!("{modele} absent des archives"))?;
    let camera = lire_cameras(&octets).map_err(|e| format!("{modele} : {e}"))?.into_iter().next().ok_or("aucune camera dans le M2")?;
    let f = |i| f32::from_bits(c.get_u32(i));
    Ok(Survol { camera, origine: [f(3), f(4), f(5)], orientation: f(6) })
}

struct EnCours {
    survol: Survol,
    ecoule_ms: f32,
    debute: bool,
    /// Champ de vision a restaurer a la fin.
    fov_origine: Option<f32>,
}

#[derive(Resource, Default)]
pub struct Cinematique(Option<EnCours>);

fn envoyer(conn: &WorldConnection, commande: WorldCommand) {
    conn.send(commande);
}

/// Montre ou cache l'interface (`UIParent`) pendant le survol.
fn interface_visible(lua: Option<&crate::gui_bridge::LuaRuntime>, visible: bool) {
    let Some(lua) = lua else { return };
    let Ok(engine) = lua.0.read() else { return };
    let script = if visible { "if UIParent then UIParent:Show() end" } else { "if UIParent then UIParent:Hide() end" };
    if let Err(e) = engine.lua.load(script).exec() {
        warn!("[cinematique] interface : {e}");
    }
}

#[allow(clippy::too_many_arguments)]
#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn cinematique_system(
    mut commands: Commands,
    mut etat: ResMut<Cinematique>,
    m2_cache: Option<Res<crate::m2_loader::M2ModelCache>>,
    conn: Res<WorldConnection>,
    origine: Res<crate::tiles::WorldOrigin>,
    time: Res<Time<Real>>,
    touches: Res<ButtonInput<KeyCode>>,
    mut camera: Query<(&mut Transform, &mut Projection), (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    controle: Option<ResMut<crate::settings::ControleDuJoueur>>,
    lua: Option<Res<crate::gui_bridge::LuaRuntime>>,
    windows: Query<&Window>,
    mut voiles: Query<(Entity, &mut Sprite, &VoileDeCinematique)>,
    mut cameras_ui: Query<&mut Camera, With<quest3d_gui::GuiCamera>>,
    cameras_voile: Query<Entity, With<CameraDuVoile>>,
) {
    // Nouvelle demande du serveur.
    let sequence = DEMANDE.swap(0, Ordering::Relaxed);
    if sequence != 0 && etat.0.is_none() {
        let mpq = m2_cache.as_ref().and_then(|c| c.mpq_set.clone());
        match mpq.as_deref().ok_or_else(|| "archives non montees".to_string()).and_then(|m| charger(m, sequence)) {
            Ok(survol) => {
                info!("[cinematique] sequence {sequence} : survol de {:.1}s", survol.duree_ms() as f32 / 1000.0);
                // Clavier bloque, HUD cache, voile noir et bandes.
                if let Some(mut c) = controle {
                    c.en_cinematique = true;
                }
                interface_visible(lua.as_deref(), false);
                let h_virt = quest3d_gui::ui_scale::hauteur_virtuelle();
                let aspect = windows.iter().next().map_or(16.0 / 9.0, |w| w.width() / w.height().max(1.0));
                let w_virt = h_virt * aspect;
                commands.spawn((VoileDeCinematique { fondu: true }, Sprite::from_color(Color::BLACK, Vec2::splat(20000.0)), Transform::from_xyz(0.0, 0.0, Z_VOILE + 1.0), bevy::camera::visibility::RenderLayers::layer(COUCHE_DU_VOILE)));
                let bande = h_virt * PART_DES_BANDES;
                let couche = bevy::camera::visibility::RenderLayers::layer(COUCHE_DU_VOILE);
                for y in [h_virt / 2.0 - bande / 2.0, -h_virt / 2.0 + bande / 2.0] {
                    commands.spawn((VoileDeCinematique { fondu: false }, Sprite::from_color(Color::BLACK, Vec2::new(w_virt + 10.0, bande)), Transform::from_xyz(0.0, y, Z_VOILE), couche.clone()));
                }
                // L'interface s'eteint avec sa camera ; le voile et les bandes ont la leur.
                for mut c in &mut cameras_ui {
                    c.is_active = false;
                }
                commands.spawn((
                    CameraDuVoile,
                    Camera2d,
                    Camera { order: 2, clear_color: bevy::camera::ClearColorConfig::None, ..default() },
                    Projection::Orthographic(OrthographicProjection {
                        scaling_mode: bevy::camera::ScalingMode::FixedVertical { viewport_height: h_virt },
                        ..OrthographicProjection::default_2d()
                    }),
                    couche,
                ));
                let fov_origine = camera.single().ok().and_then(|(_, p)| if let Projection::Perspective(pp) = p { Some(pp.fov) } else { None });
                etat.0 = Some(EnCours { survol, ecoule_ms: 0.0, debute: false, fov_origine });
                return;
            }
            Err(e) => {
                // Sans survol, on acquitte pour ne pas laisser le serveur attendre.
                warn!("[cinematique] sequence {sequence} non jouee : {e}");
                envoyer(&conn, WorldCommand::CinematicStarted);
                envoyer(&conn, WorldCommand::CinematicCompleted);
            }
        }
    }
    let Some(en_cours) = etat.0.as_mut() else { return };
    if !en_cours.debute {
        en_cours.debute = true;
        envoyer(&conn, WorldCommand::CinematicStarted);
    }
    en_cours.ecoule_ms += time.delta_secs() * 1000.0;
    let fin = en_cours.ecoule_ms >= en_cours.survol.duree_ms() as f32;
    let saut = touches.just_pressed(KeyCode::Escape);
    if fin || saut {
        info!("[cinematique] {} apres {:.1}s", if saut { "saut" } else { "fin" }, en_cours.ecoule_ms / 1000.0);
        envoyer(&conn, WorldCommand::CinematicCompleted);
        // Retour a la normale : champ de vision, clavier, HUD, voile.
        if let (Some(fov), Ok((_, mut p))) = (en_cours.fov_origine, camera.single_mut()) {
            if let Projection::Perspective(pp) = p.as_mut() {
                pp.fov = fov;
            }
        }
        if let Some(mut c) = controle {
            c.en_cinematique = false;
        }
        interface_visible(lua.as_deref(), true);
        for (e, _, _) in &voiles {
            commands.entity(e).despawn();
        }
        for e in &cameras_voile {
            commands.entity(e).despawn();
        }
        for mut c in &mut cameras_ui {
            c.is_active = true;
        }
        etat.0 = None;
        return;
    }
    // Voile : noir au depart, transparent, puis noir a la fin.
    let opacite = opacite_du_voile(en_cours.ecoule_ms, en_cours.survol.duree_ms() as f32);
    for (_, mut sprite, voile) in &mut voiles {
        if voile.fondu {
            use bevy::color::Alpha;
            sprite.color = sprite.color.with_alpha(opacite);
        }
    }
    let t_ms = en_cours.ecoule_ms as u32;
    let Some((p, c)) = en_cours.survol.a(t_ms) else { return };
    let scene = |m: [f32; 3]| crate::coords::to_scene(m[0], m[1], m[2], origine.x, origine.y);
    if let Ok((mut t, mut projection)) = camera.single_mut() {
        let (pos, cible) = (scene(p), scene(c));
        if (cible - pos).length_squared() > 1e-6 {
            *t = Transform::from_translation(pos).looking_at(cible, Vec3::Y);
            // Roulis de la camera M2 autour de son axe de visee.
            let roulis = en_cours.survol.roulis_a(t_ms);
            if roulis.abs() > 1e-4 {
                t.rotate_local_z(roulis);
            }
        }
        if let Projection::Perspective(pp) = projection.as_mut() {
            pp.fov = en_cours.survol.fov();
        }
    }
}

/// TSK-1132 : une deconnexion pendant un survol laissait la camera d'interface eteinte, la camera du
/// voile et le voile noir en place (le systeme du survol ne tourne qu'en jeu) : l'avant-jeu restait noir
/// ou sans interface. A la sortie du jeu, tout revient comme a la fin d'un survol.
pub fn terminer_le_survol_a_la_sortie_system(
    mut commands: Commands,
    mut etat: ResMut<Cinematique>,
    controle: Option<ResMut<crate::settings::ControleDuJoueur>>,
    voiles: Query<Entity, With<VoileDeCinematique>>,
    cameras_voile: Query<Entity, With<CameraDuVoile>>,
    mut cameras_ui: Query<&mut Camera, With<quest3d_gui::GuiCamera>>,
) {
    DEMANDE.store(0, Ordering::Relaxed);
    if etat.0.take().is_some() {
        info!("[cinematique] survol interrompu par la sortie du jeu");
    }
    if let Some(mut c) = controle {
        c.en_cinematique = false;
    }
    for e in voiles.iter().chain(cameras_voile.iter()) {
        commands.entity(e).despawn();
    }
    for mut c in &mut cameras_ui {
        c.is_active = true;
    }
}

pub fn plugin(app: &mut App) {
    app.init_resource::<Cinematique>().add_systems(
        Update,
        cinematique_system.after(crate::camera_follow::follow_camera_system).run_if(in_state(AppState::InGame)),
    );
    app.add_systems(OnExit(AppState::InGame), terminer_le_survol_a_la_sortie_system);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TSK-1132 : une deconnexion pendant un survol rend l'interface a l'avant-jeu : camera d'interface
    /// rallumee, camera et voile du survol retires, clavier rendu.
    #[test]
    fn tsk1132_la_sortie_du_jeu_termine_le_survol() {
        use bevy::state::app::{AppExtStates, StatesPlugin};
        let mut app = App::new();
        app.add_plugins(StatesPlugin)
            .insert_state(AppState::InGame)
            .init_resource::<Cinematique>()
            .insert_resource(crate::settings::ControleDuJoueur { en_cinematique: true, ..Default::default() })
            .add_systems(OnExit(AppState::InGame), terminer_le_survol_a_la_sortie_system);
        let ui = app.world_mut().spawn((Camera2d, Camera { is_active: false, ..default() }, quest3d_gui::GuiCamera)).id();
        let voile = app.world_mut().spawn((Camera2d, CameraDuVoile)).id();
        let bande = app.world_mut().spawn(VoileDeCinematique { fondu: false }).id();
        DEMANDE.store(42, Ordering::Relaxed);
        app.update();
        app.world_mut().resource_mut::<NextState<AppState>>().set(AppState::MainMenu);
        app.update();
        assert!(app.world().get::<Camera>(ui).unwrap().is_active, "camera d'interface rallumee");
        assert!(app.world().get_entity(voile).is_err() && app.world().get_entity(bande).is_err(), "voile retire");
        assert!(!app.world().resource::<crate::settings::ControleDuJoueur>().en_cinematique);
        assert_eq!(DEMANDE.load(Ordering::Relaxed), 0, "aucune demande en attente pour la prochaine session");
    }

    /// TSK-984 lot V : noir au depart, transparent au milieu, noir a la fin.
    #[test]
    fn le_voile_fond_a_l_entree_et_a_la_sortie() {
        assert!((opacite_du_voile(0.0, 10_000.0) - 1.0).abs() < 1e-6);
        assert!((opacite_du_voile(500.0, 10_000.0) - 0.5).abs() < 1e-6);
        assert!(opacite_du_voile(5_000.0, 10_000.0).abs() < 1e-6);
        assert!((opacite_du_voile(9_750.0, 10_000.0) - 0.75).abs() < 1e-6);
        assert!((opacite_du_voile(10_000.0, 10_000.0) - 1.0).abs() < 1e-6);
    }

    /// Cas calcule a la main avec la formule du serveur : point (0, 10, 5),
    /// orientation 0 -> angle = atan2(0, 10) = 0 -> (ox, oy + 10, oz + 5).
    #[test]
    fn la_formule_du_serveur_sur_un_cas_simple() {
        let p = vers_monde([100.0, 200.0, 50.0], 0.0, [0.0, 10.0, 5.0]);
        assert!((p[0] - 100.0).abs() < 1e-4 && (p[1] - 210.0).abs() < 1e-4 && (p[2] - 55.0).abs() < 1e-4, "{p:?}");
    }

    /// Orientation de 90 degres : l'angle devient -pi/2 + 2pi (negatif ramene
    /// dans [0, 2pi]) -> sin = -1, cos = 0 -> deplacement de -distance en x.
    #[test]
    fn l_orientation_tourne_le_decalage() {
        let p = vers_monde([0.0, 0.0, 0.0], std::f32::consts::FRAC_PI_2, [0.0, 10.0, 0.0]);
        assert!((p[0] + 10.0).abs() < 1e-3 && p[1].abs() < 1e-3, "{p:?}");
    }

    /// La conversion conserve la distance horizontale au point d'origine.
    #[test]
    fn la_rotation_conserve_la_distance() {
        let p = vers_monde([0.0, 0.0, 0.0], 2.2, [3.0, 4.0, 1.0]);
        assert!(((p[0] * p[0] + p[1] * p[1]).sqrt() - 5.0).abs() < 1e-3, "{p:?}");
    }

    /// Sur les vraies donnees : le premier point du survol humain tombe pres de
    /// l'origine du DBC (a quelques centaines de yards au plus), pas ailleurs.
    #[test]
    fn le_survol_humain_commence_dans_la_zone_d_arrivee() {
        let dir = std::path::PathBuf::from(quest3d_mpq::chemin_du_client_de_test());
        if !dir.est_dossier() {
            return;
        }
        let mpq = quest3d_mpq::MpqSet::open(&dir, &[dir.join("enUS")]).expect("archives");
        let survol = charger(&mpq, 81).expect("sequence humaine");
        let (p, _) = survol.a(0).expect("premier point");
        let d = ((p[0] - survol.origine[0]).powi(2) + (p[1] - survol.origine[1]).powi(2)).sqrt();
        assert!(d < 1500.0, "depart a {d} yards de l'origine : {p:?} / {:?}", survol.origine);
        assert!((survol.origine[0] + 8945.5).abs() < 1.0, "origine humaine {:?}", survol.origine);
    }
}
