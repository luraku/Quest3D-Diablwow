//! TSK-991 -- ecran partage a deux joueurs : la session secondaire (TSK-990) prend la moitie
//! droite de la fenetre avec sa propre camera de suivi, la manette lui est affectee (le clavier
//! et la souris restent au joueur 1), ses deplacements partent par sa connexion et un HUD natif
//! minimal (nom, vie, cible) s'affiche dans son viewport.
//!
//! Active par `QUEST3D_ECRAN_PARTAGE=1` (launcher : « Ecran partage ») quand une seconde session
//! est demandee (`QUEST3D_SESSION2_*`). Sans manette, le joueur 2 reste immobile. Le second
//! moteur Lua (interface FrameXML complete du joueur 2) n'est pas la : voir le ticket.

use avian3d::prelude::*;
use bevy::camera::Viewport;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use quest3d_net::world::movement::{drapeaux, MovementInfo};
use quest3d_net::world::{opcodes, WorldCommand};

// TSK-991 (2026-12-02, « multi c'est a part ») : fonctions pures deplacees dans le crate `quest3d-multi`.
pub use quest3d_multi::entrees::{deplacement_du_stick, manette_du_joueur_2, manettes_a_faire_vibrer, transition};
pub use quest3d_multi::vues::{etat_de_la_vue_2, format_de_la_moitie, texte_d_attente, viewport_de, VueJoueur2, ORDRE_CAMERA_2};

use crate::sessions::{AvatarSecondaire, Sessions, StatutDeSession};
use crate::split_screen::PrimaryCamera;

/// Reglage : ecran partage demande.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct EcranPartage {
    pub actif: bool,
}

impl Default for EcranPartage {
    fn default() -> Self {
        Self { actif: quest3d_plateforme::env::var("QUEST3D_ECRAN_PARTAGE").is_ok_and(|v| !matches!(v.trim(), "" | "0" | "false" | "non")) }
    }
}

/// Entrees du joueur 2 (la manette), lues par `manette::lire_la_manette_system`.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq)]
pub struct EntreesJoueur2 {
    pub stick_gauche: Vec2,
    pub stick_droit: Vec2,
    pub saut: bool,
    /// Bouton d'attaque presse a cette image (cible la creature la plus proche et frappe).
    pub attaque: bool,
    pub menu: bool,
    /// TSK-991 etape 4 bis : bouton B presse a cette image (apres une erreur : fermer la session 2).
    pub retour: bool,
    /// TSK-991 etape 8 : emplacements de sa barre frappes a cette image (bit n-1 pour l'emplacement n,
    /// `quest3d_multi::entrees::masque_des_emplacements`), envoyes en `UseAction` a sa VM.
    pub emplacements: u16,
    /// TSK-991 etape 8 : cible suivante (1, B) ou precedente (-1, gachette gauche + B) ; 0 sinon.
    pub cible: i8,
    /// TSK-991 etape 8 : clic du stick droit a cette image (bascule du curseur virtuel).
    pub bascule_curseur: bool,
    /// TSK-991 etape 8 : A et B tenus (clics gauche et droit du curseur virtuel).
    pub a_tenu: bool,
    pub b_tenu: bool,
    /// TSK-991 etape 8 : croix haut et bas appuyees a cette image (menu du joueur 2).
    pub croix_haut: bool,
    pub croix_bas: bool,
    /// TSK-991 decision 22 : Y appuye a cette image (interagir : butin, objet, PNJ).
    pub interagir: bool,
}

/// TSK-991 etape 10 : la manette du joueur 2 (`QUEST3D_MANETTE_JOUEUR2`, numero a partir de 1 ;
/// absente : la premiere branchee).
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ManetteDuJoueur2(pub Option<usize>);

impl Default for ManetteDuJoueur2 {
    fn default() -> Self {
        Self(quest3d_multi::entrees::numero_de_manette(quest3d_plateforme::env::var("QUEST3D_MANETTE_JOUEUR2").ok().as_deref()))
    }
}

/// La camera de suivi du joueur 2 (moitie droite).
#[derive(Component, Debug, Clone, Copy)]
pub struct CameraJoueur2 {
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
}

impl Default for CameraJoueur2 {
    fn default() -> Self {
        Self { yaw: 0.0, pitch: -0.35, distance: 8.0 }
    }
}

/// La racine du HUD natif du joueur 2 (`hud_joueur_2`).
#[derive(Component)]
pub struct HudJoueur2;

/// TSK-991 : ce que le client sait du joueur 2 hors des ressources de son contexte (`Contextes`,
/// qui tient ses caracteristiques, sa cible, ses recharges et son chat) : ses boutons de barre.
/// Rempli par le routage de la session 2 (etape 3), lu par le HUD natif (etape 2).
#[derive(Resource, Default)]
pub struct DonneesJoueur2 {
    pub boutons: [Option<quest3d_net::world::spell::ActionButton>; crate::hud_joueur_2::BOUTONS],
    /// TSK-991 etape 9 : etat de quete de chaque donneur (`SMSG_QUESTGIVER_STATUS` recu par la
    /// session 2) : les `!` / `?` de sa vue sont les siens, pas ceux du joueur 1.
    pub statuts_de_quete: std::collections::HashMap<u64, u8>,
    /// TSK-991 etape 9 : bulles de discussion recues par la session 2 (dessinees dans sa vue).
    pub bulles: Vec<crate::chat_ui::ChatBubbleItem>,
    /// TSK-991 etape 9 : ses competences (metiers), lues dans les champs de son personnage
    /// (`PLAYER_SKILL_INFO`) : fleches des noeuds de recolte de sa vue.
    pub competences: crate::skills::PlayerSkills,
    /// TSK-991 etape 9 : une incantation annoncee par le serveur (`SMSG_SPELL_START`) attend sa
    /// position de depart (celle de l'avatar 2), posee par `interrompre_l_incantation_du_joueur_2_system`.
    pub depart_a_poser: bool,
    /// TSK-991 decision 17 : sa meteo (`SMSG_WEATHER` recu par la session 2), avancee par
    /// `ciel_joueur_2::ciel_du_joueur_2_system`.
    pub meteo: crate::sky::WeatherState,
    /// TSK-991 decision 19 : ses sons de combat de l'image (cle de l'evenement, son), joues et vides par
    /// `son_a_deux::sons_du_joueur_2_system` ; bornes a `SONS_MAX`.
    pub sons_de_combat: Vec<(quest3d_multi::son::CleDeCombat, quest3d_multi::son::SonDeCombat)>,
    /// TSK-991 decision 22 : mises aux des du groupe recues par la session 2 (debut, gagne, tous ont
    /// passe), posees dans sa VM par `familles_joueur_2::jets_du_joueur_2_system` ; bornees a `JETS_MAX`.
    pub jets: Vec<quest3d_net::world::groupe::EvenementGroupe>,
}

/// Plafond des mises aux des du joueur 2 en attente.
pub const JETS_MAX: usize = 32;

/// Plafond des sons de combat du joueur 2 en attente.
pub const SONS_MAX: usize = 64;

/// Etat de deplacement du joueur 2 entre deux images.
#[derive(Resource, Default, Debug)]
pub struct EtatJoueur2 {
    pub en_marche: bool,
    pub orientation: f32,
    pub dernier_envoi: f32,
    pub cible: Option<u64>,
    /// TSK-991 etape 3 : teleportation imposee par le serveur (`MSG_MOVE_TELEPORT`, coordonnees
    /// serveur), appliquee a l'avatar 2 par `deplacer_l_avatar_2_system`.
    pub teleportation: Option<(f32, f32, f32)>,
    /// TSK-991 etape 4 ter : derniere position (monde WoW : x, y, z, orientation serveur) de l'avatar
    /// 2, ecrite par `deplacer_l_avatar_2_system` avec l'origine de sa scene, et a son entree sur une
    /// carte (`SMSG_NEW_WORLD`, entree en jeu). Le serveur ne renvoie pas ses pas a sa propre
    /// session : c'est elle qui replace l'avatar quand les cartes se separent ou se rejoignent
    /// (`carte_2.rs`), et elle qui centre le chargement de sa carte tant que l'avatar n'est pas la.
    pub position_monde: Option<(f32, f32, f32, f32)>,
}

/// TSK-991 etape 7 : ce que montre la vue du joueur 2 a cette image (`None` sans vue 2), pose par
/// `vue_du_joueur_2_system` ; son interface FrameXML ne s'affiche que sur `VueJoueur2::Jeu`.
#[derive(Resource, Default, Debug, Clone, PartialEq)]
pub struct VueCouranteDuJoueur2(pub Option<VueJoueur2>);

/// Vitesse de course (yards par seconde) et cadence des battements.
const VITESSE_DE_COURSE: f32 = 7.0;
const BATTEMENT_S: f32 = 0.5;
const PORTEE_DE_CIBLAGE: f32 = 25.0;

fn session_en_jeu(sessions: &Sessions) -> Option<u64> {
    sessions.secondaires.iter().find_map(|s| match s.statut {
        StatutDeSession::EnJeu { guid } => Some(guid),
        _ => None,
    })
}

/// Filtres des trois cameras de la fenetre (3D du joueur 1, 3D du joueur 2, interface FrameXML).
type FiltreCamera1 = (With<PrimaryCamera>, Without<CameraJoueur2>, Without<quest3d_gui::GuiCamera>);
type FiltreCameraGui = (With<quest3d_gui::GuiCamera>, Without<PrimaryCamera>, Without<CameraJoueur2>);
type FiltreSource = (With<PrimaryCamera>, With<Camera3d>, Without<CameraJoueur2>);

/// TSK-991 etape 1 : format (largeur / hauteur) impose a l'interface FrameXML du joueur 1 pendant
/// l'ecran partage : celui de sa moitie de fenetre. `ecran_large::suivre_le_format_system` le
/// prefere au format choisi dans les options ; `None` hors ecran partage.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq)]
pub struct FormatDuJoueur1(pub Option<f32>);

/// Monte la camera du joueur 2 et son HUD des que la seconde session existe (TSK-991 etape 4 bis :
/// en connexion et en erreur aussi, la vue montre alors son ecran d'attente).
/// La camera recoit ses reglages de rendu de la camera 1 par `recopier_le_reglage_system`.
#[allow(clippy::too_many_arguments)] // systeme Bevy, un parametre par ressource ou requete
pub fn monter_la_camera_2_system(
    mut commands: Commands,
    ecran: Res<EcranPartage>,
    sessions: Res<Sessions>,
    avatars: Query<&Transform, With<AvatarSecondaire>>,
    deja: Query<(), With<CameraJoueur2>>,
    hud: Query<(), With<HudJoueur2>>,
    gui: Query<Entity, With<quest3d_gui::GuiCamera>>,
    camera_1: Query<&Transform, (With<PrimaryCamera>, Without<CameraJoueur2>)>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:monter_la_camera_2");
    // TSK-991 etape 4 bis : la vue se monte des que la session 2 existe (connexion, erreur ou jeu),
    // pour que le joueur 2 voie sa connexion et ses refus dans sa moitie.
    if !ecran.actif || !deja.is_empty() || sessions.secondaires.is_empty() {
        return;
    }
    // TSK-991 etape 4 : sans avatar dans la scene (joueur 2 sur une autre carte des l'entree en jeu),
    // la vue se monte quand meme, sur l'ecran d'attente, a la place de la camera 1.
    let vise = avatars.iter().next().map(|a| a.translation).or_else(|| camera_1.iter().next().map(|t| t.translation)).unwrap_or(Vec3::ZERO);
    let camera = CameraJoueur2::default();
    let camera = commands
        .spawn((
            Camera3d::default(),
            Camera { order: ORDRE_CAMERA_2, ..default() },
            Transform::from_translation(vise + Vec3::new(0.0, 3.0, 8.0)).looking_at(vise, Vec3::Y),
            camera,
            Name::new("camera joueur 2"),
        ))
        .id();
    // Les noeuds `bevy_ui` sans `UiTargetCamera` (menus et HUD natifs du joueur 1) vont a la camera
    // d'interface du joueur 1, plus a la camera d'ordre le plus haut.
    for e in &gui {
        commands.entity(e).insert(IsDefaultUiCamera);
    }
    // TSK-991 etape 2 : HUD natif rendu dans la seule vue du joueur 2 (`UiTargetCamera`).
    if hud.is_empty() {
        crate::hud_joueur_2::monter_le_hud(&mut commands, camera);
    }
    info!("[ecran partage] camera et HUD du joueur 2 montes");
}

/// Repartit la fenetre : moitie gauche au joueur 1 (camera 3D et interface FrameXML), moitie
/// droite au joueur 2. Le format de l'interface du joueur 1 suit sa moitie.
pub fn viewports_system(
    windows: Query<&Window, With<PrimaryWindow>>,
    mut principale: Query<&mut Camera, FiltreCamera1>,
    mut seconde: Query<&mut Camera, (With<CameraJoueur2>, Without<quest3d_gui::GuiCamera>)>,
    mut gui: Query<&mut Camera, FiltreCameraGui>,
    mut format: ResMut<FormatDuJoueur1>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:viewports");
    let Ok(window) = windows.single() else { return };
    let taille = UVec2::new(window.physical_width(), window.physical_height());
    if taille.x == 0 || taille.y == 0 {
        return;
    }
    let Ok(mut cam2) = seconde.single_mut() else { return };
    let (p1, t1) = viewport_de(0, taille);
    let (p2, t2) = viewport_de(1, taille);
    let poser = |camera: &mut Camera, position: UVec2, taille: UVec2| {
        let pareil = camera.viewport.as_ref().is_some_and(|v| v.physical_position == position && v.physical_size == taille);
        if !pareil {
            camera.viewport = Some(Viewport { physical_position: position, physical_size: taille, ..default() });
        }
    };
    if let Ok(mut cam1) = principale.single_mut() {
        poser(&mut cam1, p1, t1);
    }
    for mut g in &mut gui {
        poser(&mut g, p1, t1);
    }
    poser(&mut cam2, p2, t2);
    let voulu = Some(format_de_la_moitie(taille));
    if format.0 != voulu {
        format.0 = voulu;
    }
}

/// TSK-991 etape 1 : l'ecran partage s'arrete (reglage coupe, session 2 fermee par le joueur 2, sortie du jeu) :
/// la camera 2 et le HUD du joueur 2 sont retires, la camera 1 et l'interface du joueur 1
/// reprennent toute la fenetre, l'avatar 2 redevient une entite ordinaire.
#[allow(clippy::too_many_arguments)] // systeme Bevy, un parametre par ressource ou requete
pub fn demonter_l_ecran_partage_system(
    mut commands: Commands,
    ecran: Option<Res<EcranPartage>>,
    sessions: Option<Res<Sessions>>,
    etat: Option<Res<State<crate::AppState>>>,
    mut format: ResMut<FormatDuJoueur1>,
    mut possession: Option<ResMut<crate::sessions::Possession>>,
    cameras_2: Query<Entity, With<CameraJoueur2>>,
    huds: Query<Entity, With<HudJoueur2>>,
    mut principale: Query<&mut Camera, FiltreCamera1>,
    mut gui: Query<(Entity, &mut Camera), FiltreCameraGui>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:demonter_l_ecran_partage");
    if cameras_2.is_empty() {
        return;
    }
    let en_jeu = etat.is_none_or(|e| *e.get() == crate::AppState::InGame);
    // TSK-991 etape 4 bis : une session 2 en erreur garde sa vue (le joueur 2 y lit l'erreur et peut se
    // reconnecter) ; seule sa fermeture (B) rend la fenetre au joueur 1.
    let garder = en_jeu && ecran.is_some_and(|e| e.actif) && sessions.as_deref().is_some_and(|s| !s.secondaires.is_empty());
    if garder {
        return;
    }
    for e in cameras_2.iter().chain(huds.iter()) {
        commands.entity(e).despawn();
    }
    if let Ok(mut cam1) = principale.single_mut() {
        cam1.viewport = None;
    }
    for (e, mut g) in &mut gui {
        g.viewport = None;
        commands.entity(e).remove::<IsDefaultUiCamera>();
    }
    format.0 = None;
    if let Some(p) = possession.as_mut() {
        let reserves: Vec<u64> = p.1.keys().copied().collect();
        for guid in reserves {
            p.liberer(guid);
        }
    }
    info!("[ecran partage] vue du joueur 2 retiree, le joueur 1 reprend toute la fenetre");
}

/// TSK-991 etape 1 : recopie un reglage de rendu de la camera 1 sur la camera 2 (a son montage et
/// a chaque changement), et le retire quand la camera 1 ne l'a plus. Une instance par composant :
/// couches (l'eau est sur `LAYER_EAU` ; `carte_2::couches_de_la_camera_2_system`), exposition, tonemapping, brouillard, etalonnage, AA, HDR,
/// bloom, SSAO... Les 42 systemes de CVars qui filtrent `With<PrimaryCamera>` restent tels quels.
pub fn recopier_le_reglage_system<C: Component + Clone>(
    mut commands: Commands,
    source: Query<Option<Ref<C>>, FiltreSource>,
    cibles: Query<(Entity, Has<C>, Ref<CameraJoueur2>)>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer_nomme("multi:recopier_le_reglage::", std::any::type_name::<C>());
    let Ok(source) = source.single() else { return };
    for (entite, a_deja, camera) in &cibles {
        match &source {
            Some(c) if c.is_changed() || !a_deja || camera.is_added() => {
                commands.entity(entite).try_insert(C::clone(c));
            }
            None if a_deja => {
                commands.entity(entite).try_remove::<C>();
            }
            _ => {}
        }
    }
}

/// Les reglages de rendu recopies de la camera 1 a la camera 2.
pub fn ajouter_les_recopies(app: &mut App) {
    use bevy::anti_alias::{fxaa::Fxaa, smaa::Smaa};
    use bevy::camera::{Exposure, Hdr};
    use bevy::core_pipeline::tonemapping::Tonemapping;
    use bevy::light::{ShadowFilteringMethod, VolumetricFog};
    use bevy::pbr::{ContactShadows, DistanceFog, ScreenSpaceAmbientOcclusion};
    use bevy::post_process::bloom::Bloom;
    use bevy::render::view::{ColorGrading, Msaa};
    app.add_systems(
        Update,
        (
            // TSK-991 etape 4 ter : les couches suivent la camera 1 sur la meme carte, la carte 2 sinon.
            crate::carte_2::couches_de_la_camera_2_system,
            recopier_le_reglage_system::<Exposure>,
            recopier_le_reglage_system::<Tonemapping>,
            recopier_le_reglage_system::<DistanceFog>,
            recopier_le_reglage_system::<ColorGrading>,
            recopier_le_reglage_system::<Msaa>,
            recopier_le_reglage_system::<Hdr>,
            recopier_le_reglage_system::<Fxaa>,
            recopier_le_reglage_system::<Smaa>,
            recopier_le_reglage_system::<Bloom>,
            recopier_le_reglage_system::<ShadowFilteringMethod>,
            recopier_le_reglage_system::<ContactShadows>,
            recopier_le_reglage_system::<ScreenSpaceAmbientOcclusion>,
            recopier_le_reglage_system::<VolumetricFog>,
            recopier_le_reglage_system::<Projection>,
            recopier_le_reglage_system::<crate::filtre_couleur::FiltreDeCouleur>,
        ),
    );
}

/// TSK-991 etape 1 : la manette du joueur 2 vibre quand son personnage perd de la vie.
#[allow(clippy::too_many_arguments)] // systeme Bevy, un parametre par ressource ou requete
pub fn vibration_du_joueur_2_system(
    reglages: Res<crate::manette::Manette>,
    ecran: Res<EcranPartage>,
    choisie: Option<Res<ManetteDuJoueur2>>,
    sessions: Res<Sessions>,
    suivis: Option<Res<crate::net_entities::TrackedEntities>>,
    stats: Query<&crate::net_entities::NameplateStats>,
    manettes: Query<Entity, With<bevy::input::gamepad::Gamepad>>,
    mut derniere: Local<Option<(u32, u32)>>,
    mut demandes: MessageWriter<bevy::input::gamepad::GamepadRumbleRequest>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:vibration_du_joueur_2");
    let vie = session_en_jeu(&sessions)
        .filter(|_| ecran.actif)
        .and_then(|g| suivis.as_ref().and_then(|s| s.0.get(&g).copied()))
        .and_then(|e| stats.get(e).ok())
        .and_then(|s| Some((s.health?, s.max_health?)));
    let Some(vie) = vie else {
        *derniere = None;
        return;
    };
    let avant = derniere.replace(vie);
    // TSK-991 etape 10 : la manette du joueur 2 lui appartient en ecran partage, que la manette du
    // joueur 1 (`quest3dGamepad`) soit activee ou non ; seule la vibration se coupe.
    if !reglages.vibration {
        return;
    }
    let Some((force, duree)) = avant.and_then(|a| crate::manette::vibration_pour(a, vie)) else { return };
    let toutes: Vec<Entity> = manettes.iter().collect();
    if let Some(e) = manette_du_joueur_2(&toutes, choisie.and_then(|c| c.0)) {
        demandes.write(bevy::input::gamepad::GamepadRumbleRequest::Add {
            duration: quest3d_plateforme::time::Duration::from_millis(duree),
            intensity: bevy::input::gamepad::GamepadRumbleIntensity { strong_motor: force, weak_motor: force * 0.5 },
            gamepad: e,
        });
    }
}

/// La camera 2 suit son avatar ; le stick droit la tourne.
pub fn suivre_l_avatar_2_system(
    time: Res<Time>,
    entrees: Res<EntreesJoueur2>,
    avatars: Query<&Transform, (With<AvatarSecondaire>, Without<CameraJoueur2>)>,
    mut cameras: Query<(&mut CameraJoueur2, &mut Transform), Without<AvatarSecondaire>>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:suivre_l_avatar_2");
    let Some(avatar) = avatars.iter().next() else { return };
    let Ok((mut cam, mut transform)) = cameras.single_mut() else { return };
    let dt = time.delta_secs();
    cam.yaw -= entrees.stick_droit.x * 2.5 * dt;
    cam.pitch = (cam.pitch + entrees.stick_droit.y * 2.0 * dt).clamp(-1.4, 0.6);
    let pivot = avatar.translation + Vec3::Y * 1.6;
    let direction = Vec3::new(cam.yaw.sin() * cam.pitch.cos(), -cam.pitch.sin(), cam.yaw.cos() * cam.pitch.cos());
    transform.translation = pivot + direction * cam.distance;
    *transform = transform.looking_at(pivot, Vec3::Y);
}

/// Deplace l'avatar 2 au stick gauche, le pose au sol, et envoie ses mouvements par sa session ;
/// le bouton d'attaque cible la creature la plus proche et la frappe.
#[allow(clippy::too_many_arguments)]
pub fn deplacer_l_avatar_2_system(
    time: Res<Time>,
    entrees: Res<EntreesJoueur2>,
    sessions: Res<Sessions>,
    mut etat: ResMut<EtatJoueur2>,
    spatial_query: SpatialQuery,
    (origine_1, carte_2): (Option<Res<crate::tiles::WorldOrigin>>, Option<Res<crate::carte_2::CarteDuJoueur2>>),
    cameras: Query<&CameraJoueur2>,
    mut avatars: Query<(Entity, &mut Transform, Has<quest3d_multi::cartes::DeLaCarte2>), With<AvatarSecondaire>>,
    creatures: Query<(&crate::net_entities::RemoteEntity, &GlobalTransform), Without<AvatarSecondaire>>,
    contextes: Option<ResMut<crate::contexte_joueur::Contextes>>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:deplacer_l_avatar_2");
    let Some(guid_2) = session_en_jeu(&sessions) else { return };
    let Ok((entite, mut avatar, sur_la_carte_2)) = avatars.single_mut() else { return };
    let Ok(cam) = cameras.single() else { return };
    // TSK-991 etape 4 ter : pendant un passage d'une scene a l'autre, l'avatar de l'ancienne scene attend
    // sa sortie : ni marche ni envoi (ses coordonnees ne valent pas dans la nouvelle origine).
    if sur_la_carte_2 != carte_2.as_deref().is_some_and(|c| c.chargee()) {
        return;
    }
    let dt = time.delta_secs();
    // TSK-991 etape 4 ter : l'origine de la scene du joueur 2 (celle de sa carte quand elle est
    // chargee a part, sinon celle du joueur 1).
    let origine = crate::carte_2::origine_du_joueur_2(carte_2.as_deref(), origine_1.as_deref()).map(|(x, y)| crate::tiles::WorldOrigin { x, y });
    // TSK-991 etape 3 : teleportation imposee par le serveur a la session 2 (accusee par le routage).
    if let (Some((x, y, z)), Some(o)) = (etat.teleportation, origine.as_ref()) {
        etat.teleportation = None;
        avatar.translation = crate::coords::to_scene(x, y, z, o.x, o.y);
    }
    let deplacement = deplacement_du_stick(entrees.stick_gauche, 0.2, cam.yaw);
    let en_marche = deplacement.is_some();
    if let Some(d) = deplacement {
        let pas = d * VITESSE_DE_COURSE * dt;
        let mut cible = avatar.translation + pas;
        // Au sol : un rayon depuis deux yards au-dessus.
        let filtre = SpatialQueryFilter::default().with_excluded_entities([entite]);
        if let Some(sol) = spatial_query.cast_ray(cible + Vec3::Y * 2.0, Dir3::NEG_Y, 6.0, true, &filtre) {
            cible.y = cible.y + 2.0 - sol.distance;
        }
        avatar.translation = cible;
        etat.orientation = d.x.atan2(d.z);
        avatar.rotation = Quat::from_rotation_y(etat.orientation);
    }
    let maintenant = time.elapsed_secs();
    let transition = transition(etat.en_marche, en_marche);
    let battement = en_marche && maintenant - etat.dernier_envoi >= BATTEMENT_S;
    let opcode = transition.or_else(|| battement.then_some(opcodes::MSG_MOVE_HEARTBEAT));
    etat.en_marche = en_marche;
    if let Some(o) = origine.as_ref() {
        let (wx, wy) = crate::coords::to_world(avatar.translation.x, avatar.translation.z, o.x, o.y);
        let orientation = crate::net_movement::orientation_serveur(avatar.rotation, crate::camera_follow::M2_YAW_OFF);
        let voulu = Some((wx, wy, avatar.translation.y, orientation));
        if etat.position_monde != voulu {
            etat.position_monde = voulu;
        }
    }
    let Some(session) = sessions.secondaires.iter().find(|s| matches!(s.statut, StatutDeSession::EnJeu { .. })) else { return };
    let Ok(verrou) = session.handle.lock() else { return };
    let Some(handle) = verrou.as_ref() else { return };
    if let (Some(opcode), Some(origine)) = (opcode, origine.as_ref()) {
        let (wx, wy) = crate::coords::to_world(avatar.translation.x, avatar.translation.z, origine.x, origine.y);
        let info = MovementInfo {
            x: wx,
            y: wy,
            z: avatar.translation.y,
            orientation: crate::net_movement::orientation_serveur(avatar.rotation, crate::camera_follow::M2_YAW_OFF),
            flags: if en_marche { drapeaux::FORWARD } else { 0 },
            ..Default::default()
        };
        let _ = handle.commands_tx.send(WorldCommand::Mouvement { opcode, info });
        etat.dernier_envoi = maintenant;
    }
    if entrees.attaque {
        let position = avatar.translation;
        let plus_proche = creatures
            .iter()
            .filter(|(r, _)| r.guid != guid_2 && matches!(r.name_key, Some(crate::net_entities::NameKey::Creature(_))))
            .map(|(r, t)| (r.guid, t.translation().distance(position)))
            .filter(|(_, d)| *d <= PORTEE_DE_CIBLAGE)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(g, _)| g);
        if let Some(cible) = plus_proche {
            etat.cible = Some(cible);
            // TSK-991 etape 8 : la cible du contexte 2 (cadre de cible de sa VM, `UseAction`).
            if let Some(c) = contextes.and_then(|c| c.into_inner().du_joueur_mut(1).map(|c| &mut c.cible)) {
                c.0 = Some(cible);
            }
            let _ = handle.commands_tx.send(WorldCommand::SetSelection(cible));
            let _ = handle.commands_tx.send(WorldCommand::AttackSwing(cible));
            info!("[ecran partage] joueur 2 attaque 0x{cible:X}");
        }
    }
}

/// TSK-991 etape 4 : l'ecran d'attente du joueur 2 et le centre de streaming de son avatar. Le
/// monde (tuiles) se charge autour des deux joueurs tant qu'ils sont sur la meme carte ; sur deux
/// cartes, la carte 1 ne suit que le joueur 1 : la carte du joueur 2 chargee a part (etape 4 ter,
/// `carte_2.rs`), il joue ; sans donnees pour sa carte, il voit l'ecran d'attente.
#[allow(clippy::type_complexity, clippy::too_many_arguments)] // systeme Bevy, un parametre par ressource ou requete
pub fn vue_du_joueur_2_system(
    ecran: Res<EcranPartage>,
    sessions: Res<Sessions>,
    statut: Option<Res<crate::net_shared::WorldStatusRes>>,
    mut centre: ResMut<crate::tiles::CentreDuJoueur2>,
    carte_2: Option<Res<crate::carte_2::CarteDuJoueur2>>,
    avatars: Query<&Transform, With<AvatarSecondaire>>,
    cameras_2: Query<(), With<CameraJoueur2>>,
    mut pieces: Query<(&crate::hud_joueur_2::PieceDuHud, Option<&mut Visibility>, Option<&mut Text>)>,
    courante: Option<ResMut<VueCouranteDuJoueur2>>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:vue_du_joueur_2");
    let session = sessions.secondaires.iter().find(|s| s.indice == 1);
    let actif = ecran.actif && session.is_some() && !cameras_2.is_empty();
    let carte_1 = crate::sessions::carte_principale(statut.as_deref());
    let avatar = avatars.iter().next().map(|t| t.translation);
    // TSK-991 etape 4 bis : avant le jeu, la connexion ; apres un refus ou une coupure, l'erreur.
    let vue = match session.map(|s| &s.statut) {
        Some(StatutDeSession::Echec(texte)) => VueJoueur2::Erreur(texte.clone()),
        Some(StatutDeSession::Connexion | StatutDeSession::ChoixDuPersonnage) => {
            let s = session.expect("session");
            VueJoueur2::Connexion(quest3d_multi::connexion::texte_de_connexion(&s.compte, s.personnage.as_deref()))
        }
        _ => etat_de_la_vue_2(carte_1, session.and_then(|s| s.carte), avatar.is_some(), carte_2.as_deref().is_some_and(|c| c.chargee())),
    };
    // TSK-991 etape 4 ter : sur deux cartes, la carte 1 ne se charge pas autour du joueur 2 (sa carte
    // a son propre chargement, `carte_2.rs`).
    let meme_carte = quest3d_multi::routage::meme_carte(carte_1, session.and_then(|s| s.carte));
    let voulu = if actif && vue == VueJoueur2::Jeu && meme_carte { avatar } else { None };
    if centre.0 != voulu {
        centre.0 = voulu;
    }
    // TSK-991 etape 7 : l'interface FrameXML du joueur 2 ne se montre que sur la vue de jeu.
    if let Some(mut c) = courante {
        let v = actif.then(|| vue.clone());
        if c.0 != v {
            c.0 = v;
        }
    }
    if !actif {
        return;
    }
    for (piece, visibilite, texte) in &mut pieces {
        match piece {
            crate::hud_joueur_2::PieceDuHud::Attente => {
                if let Some(mut v) = visibilite {
                    let v_voulu = if vue == VueJoueur2::Jeu { Visibility::Hidden } else { Visibility::Inherited };
                    if *v != v_voulu {
                        *v = v_voulu;
                    }
                }
            }
            crate::hud_joueur_2::PieceDuHud::AttenteTexte => {
                if let Some(mut t) = texte {
                    let t_voulu = texte_d_attente(vue.clone());
                    if t.0 != t_voulu {
                        t.0 = t_voulu;
                    }
                }
            }
            _ => {}
        }
    }
}

/// TSK-991 etape 4 : le preregleur graphique de l'ecran partage, impose tant que la vue 2 est
/// montee (et reimpose toutes les deux secondes si un reglage en a ete change au panneau),
/// restaure a son demontage. Rien n'est enregistre (comme `--solo`).
#[derive(Resource, Default, Debug)]
pub struct PrereglageEcranPartage {
    /// Valeurs d'avant, tant que le preregleur est impose.
    pub avant: Option<Vec<(&'static str, String)>>,
    /// Lecture de chaque CVar juste apres son imposition (`prereglage_classique::relire`) : la
    /// reference du controle des deux secondes.
    pub lues: Vec<(&'static str, String)>,
    pub prochain_controle: f32,
}

pub fn prereglage_ecran_partage_system(world: &mut World) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:prereglage_ecran_partage");
    let actif = world.get_resource::<EcranPartage>().is_some_and(|e| e.actif) && world.query_filtered::<(), With<CameraJoueur2>>().iter(world).next().is_some();
    let impose = world.get_resource::<PrereglageEcranPartage>().is_some_and(|p| p.avant.is_some());
    if !actif && !impose {
        return;
    }
    let registre = world.get_resource::<quest3d_features::FeatureCvarRegistry>().cloned().unwrap_or_else(crate::options_quest3d::registre);
    let valeurs = crate::prereglage_classique::prereglage_ecran_partage();
    let maintenant = world.get_resource::<Time>().map_or(0.0, |t| t.elapsed_secs());
    match (actif, impose) {
        (true, false) => {
            let avant = crate::prereglage_classique::imposer(world, &registre, &valeurs);
            let lues = crate::prereglage_classique::relire(world, &registre, &valeurs);
            info!("[ecran partage] preregleur impose ({} reglages, restaures a la sortie)", avant.len());
            let mut p = world.get_resource_or_insert_with(PrereglageEcranPartage::default);
            p.avant = Some(avant);
            p.lues = lues;
            p.prochain_controle = maintenant + 2.0;
        }
        (true, true) => {
            if maintenant >= world.resource::<PrereglageEcranPartage>().prochain_controle {
                let lues = std::mem::take(&mut world.resource_mut::<PrereglageEcranPartage>().lues);
                let reimposes = crate::prereglage_classique::reimposer(world, &registre, &valeurs, &lues);
                if !reimposes.is_empty() {
                    info!("[ecran partage] {} reglage(s) change(s) pendant l'ecran partage : reimpose(s) : {}", reimposes.len(), reimposes.join(", "));
                }
                let mut p = world.resource_mut::<PrereglageEcranPartage>();
                p.lues = lues;
                p.prochain_controle = maintenant + 2.0;
            }
        }
        (false, true) => {
            let avant = world.resource_mut::<PrereglageEcranPartage>().avant.take().unwrap_or_default();
            crate::prereglage_classique::restaurer(world, &registre, &avant);
            info!("[ecran partage] preregleur retire, {} reglages restaures", avant.len());
        }
        (false, false) => {}
    }
}

/// TSK-991 (essai du 2026-12-03 : 6 images/s) : cout par image de la passe de la carte 2 et de la pile
/// du joueur 2, cumule par `carte_2::carte_du_joueur_2_system` et
/// `pile_joueur_2::executer_la_pile_joueur_2_system`.
#[derive(Resource, Default)]
pub struct MesureDuJoueur2(pub quest3d_multi::mesure::MesureParImage);

/// Une ligne au journal toutes les 10 s tant que la vue du joueur 2 est montee.
/// TSK-991 (essai du 2026-12-03, 2e) : temps **reel** (`Time<Real>`) ; `Res<Time>` (virtuel) est borne a
/// 250 ms par image et donnait « 4,0 i/s, 250,0 ms » pour des images de ~325 ms.
#[allow(clippy::type_complexity)]
pub fn journal_du_cout_par_image_system(
    time: Res<Time<Real>>,
    cameras_2: Query<(), With<CameraJoueur2>>,
    mut mesure: ResMut<MesureDuJoueur2>,
    vue: Query<(&Camera, &GlobalTransform, Option<&bevy::camera::visibility::RenderLayers>), With<CameraJoueur2>>,
    terrains: Query<(&GlobalTransform, Option<&bevy::camera::visibility::RenderLayers>, &InheritedVisibility, Has<crate::carte_2::DeLaCarte2>), With<crate::tiles::TerrainDeTuile>>,
    avatar_2: Query<&GlobalTransform, With<crate::sessions::AvatarSecondaire>>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:journal_du_cout_par_image");
    if cameras_2.is_empty() {
        if mesure.0 != quest3d_multi::mesure::MesureParImage::default() {
            mesure.0 = Default::default();
        }
        return;
    }
    if let Some(ligne) = mesure.bypass_change_detection().0.image(time.delta_secs()) {
        info!("{ligne}");
        // TSK-991 (vue bleue du joueur 2, essai du 2026-12-03 soir) : ce que la camera 2 peut voir.
        for (camera, t, couches) in &vue {
            let c = t.translation();
            let couches_cam = couches.cloned().unwrap_or_default();
            let (mut total, mut carte_2, mut sur_sa_couche, mut visibles, mut proche) = (0, 0, 0, 0, f32::MAX);
            for (gt, couches_t, vis, de_la_carte_2) in &terrains {
                total += 1;
                carte_2 += usize::from(de_la_carte_2);
                let voit = couches_cam.intersects(couches_t.unwrap_or(&Default::default()));
                sur_sa_couche += usize::from(voit);
                if voit {
                    visibles += usize::from(vis.get());
                    proche = proche.min(gt.translation().distance(c));
                }
            }
            let avatar = avatar_2.iter().next().map(|a| a.translation());
            info!(
                "[ecran partage] vue du joueur 2 : camera active {} ordre {} en {:.0?}, couches {:?} ; terrains {total} (carte 2 : {carte_2}, sur ses couches : {sur_sa_couche}, visibles : {visibles}, le plus proche a {:.0} m) ; avatar 2 en {:.0?}",
                camera.is_active, camera.order, c, couches_cam, if proche == f32::MAX { -1.0 } else { proche }, avatar
            );
        }
    }
}

/// TSK-991 : le plugin de la souris du joueur 1 n'est ajoute que si l'ecran partage est demande
/// (ressource deja posee, sinon `QUEST3D_ECRAN_PARTAGE`).
pub fn souris_du_joueur_1_voulue(ecran: Option<EcranPartage>) -> bool {
    ecran.unwrap_or_default().actif
}

/// TSK-991 : les systemes de l'ecran partage. Tous sont sans effet tant que `EcranPartage.actif`
/// est faux ou qu'aucune session secondaire n'est en jeu (aucune camera 2 n'existe alors).
pub struct EcranPartagePlugin;

/// TSK-991 (2026-12-04) : une ligne au demarrage qui dit ce que le client a recu pour le jeu a deux
/// (ecran partage, compte, presence du mot de passe, personnage, manette du joueur 2), pour qu'un
/// lancement a deux qui ne demarre pas se diagnostique d'un coup d'oeil. Jamais le mot de passe.
pub fn resume_du_jeu_a_deux(ecran_partage: Option<&str>, compte: Option<&str>, mdp_present: bool, personnage: Option<&str>, manette: Option<&str>) -> String {
    let valeur = |v: Option<&str>| v.map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
    match valeur(compte) {
        None => format!("[ecran partage] demarrage : jeu a un joueur (pas de compte du joueur 2 recu ; ecran partage : {})", valeur(ecran_partage).unwrap_or_else(|| "non demande".into())),
        Some(c) => format!(
            "[ecran partage] demarrage : jeu a deux demande (ecran partage : {} ; joueur 2 : compte {c}, mot de passe {}, personnage {}, manette {})",
            valeur(ecran_partage).unwrap_or_else(|| "non demande".into()),
            if mdp_present { "recu" } else { "ABSENT" },
            valeur(personnage).unwrap_or_else(|| "le premier du compte".into()),
            valeur(manette).unwrap_or_else(|| "la premiere branchee".into()),
        ),
    }
}

fn annoncer_le_jeu_a_deux_system() {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:annoncer_le_jeu_a_deux");
    let lire = |n: &str| quest3d_plateforme::env::var(n).ok();
    let mdp_present = lire("QUEST3D_SESSION2_MDP").is_some_and(|m| !m.is_empty());
    info!(
        "{}",
        resume_du_jeu_a_deux(
            lire("QUEST3D_ECRAN_PARTAGE").as_deref(),
            lire("QUEST3D_SESSION2_COMPTE").as_deref(),
            mdp_present,
            lire("QUEST3D_SESSION2_PERSONNAGE").as_deref(),
            lire("QUEST3D_MANETTE_JOUEUR2").as_deref(),
        )
    );
}

impl Plugin for EcranPartagePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, annoncer_le_jeu_a_deux_system);
        app.init_resource::<FormatDuJoueur1>()
            .init_resource::<ManetteDuJoueur2>()
            .init_resource::<DonneesJoueur2>()
            .init_resource::<crate::routage_joueur_2::FileDuJoueur2>()
            .init_resource::<crate::tiles::CentreDuJoueur2>()
            .init_resource::<PrereglageEcranPartage>()
            .init_resource::<VueCouranteDuJoueur2>()
            .init_resource::<crate::contexte_joueur::Contextes>()
            .init_resource::<crate::carte_2::FileDeLaCarte2>()
            .init_resource::<crate::carte_2::CarteDuJoueur2>()
            .add_systems(
                Update,
                (
                    monter_la_camera_2_system,
                    viewports_system,
                    suivre_l_avatar_2_system,
                    // TSK-991 etape 4 ter : la position de l'avatar 2 est lue avec l'origine d'avant un
                    // changement de carte du joueur 1 (`sync_login_position_system` la repose).
                    deplacer_l_avatar_2_system.before(crate::sync_login_position_system),
                    crate::routage_joueur_2::gestionnaire_du_joueur_2_system,
                    // TSK-991 etape 9 : apres sa marche et ses evenements (depart annonce par le serveur).
                    crate::routage_joueur_2::interrompre_l_incantation_du_joueur_2_system
                        .after(crate::routage_joueur_2::gestionnaire_du_joueur_2_system)
                        .after(deplacer_l_avatar_2_system),
                    crate::sessions::reconnecter_le_joueur_2_system,
                    crate::hud_joueur_2::hud_joueur_2_system,
                    vue_du_joueur_2_system,
                    vibration_du_joueur_2_system,
                    crate::contexte_joueur::preparer_le_contexte_du_joueur_2_system,
                )
                    .run_if(in_state(crate::AppState::InGame)),
            )
            // Hors `InGame` aussi : la sortie du jeu demonte la vue 2.
            .add_systems(Update, (demonter_l_ecran_partage_system, prereglage_ecran_partage_system).chain());
        ajouter_les_recopies(app);
        // TSK-991 (decisions 5 et 8 du 2026-12-02) : la souris du joueur 1 rapportee a sa moitie de
        // fenetre, par le crate `quest3d-multi`, sans toucher `quest3d-gui`. Ajoute seulement si
        // l'ecran partage est demande au lancement : sinon aucun systeme du crate n'existe.
        if souris_du_joueur_1_voulue(app.world().get_resource::<EcranPartage>().copied()) {
            app.add_plugins(quest3d_multi::interface::joueur_1::SourisDuJoueur1Plugin);
            // TSK-991 etape 4 ter : la carte du joueur 2 quand elle differe de celle du joueur 1. Comme
            // la souris, seulement si l'ecran partage est demande : a un joueur, ni passe ni observateur.
            crate::carte_2::ajouter_les_observateurs(app);
            crate::carte_2::enregistrer_les_systemes(app.world_mut());
            // TSK-991 etapes 5 et 6 : VM Lua reduite du joueur 2 (chargee hors du thread principal) et
            // pile du joueur 2 (contexte echange sans marque de changement). Comme la carte 2 : rien a un joueur.
            crate::pile_joueur_2::ajouter(app);
            // TSK-991 etapes 7 et 8 : interface FrameXML du joueur 2 dans sa moitie et a sa manette.
            crate::interface_joueur_2::ajouter(app);
            // TSK-991 etape 9 : plaques, icones de role, `!`/`?`, fleches et bulles dans la vue du joueur 2.
            crate::marques_joueur_2::ajouter(app);
            app.add_systems(
                Update,
                (
                    crate::carte_2::carte_du_joueur_2_system
                        .after(crate::tiles::stream_tiles_system)
                        .after(crate::tiles::poser_les_etapes_differees_system)
                        .after(crate::net_entities::apply_object_updates_system)
                        .after(crate::sessions::session_secondaire_system)
                        .after(crate::net_movement::world_events_system)
                        .after(deplacer_l_avatar_2_system),
                )
                    .run_if(in_state(crate::AppState::InGame)),
            );
            // TSK-991 decision 17 : ciel, lumiere, brouillard et meteo propres a chaque joueur (remplace la
            // copie du ciel du joueur 1 autour de la camera 2 de l'etape 4 ter).
            crate::ciel_joueur_2::ajouter(app);
            // TSK-991 decision 19 : sons de combat et d'interface du joueur 2.
            crate::son_a_deux::ajouter(app);
            // TSK-991 (essai du 2026-12-03) : cout par image de la carte 2 et de la pile du joueur 2.
            app.init_resource::<MesureDuJoueur2>()
                .add_systems(Last, journal_du_cout_par_image_system.after(crate::pile_joueur_2::executer_la_pile_joueur_2_system));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_resume_du_jeu_a_deux_ne_montre_jamais_le_mot_de_passe() {
        let un = resume_du_jeu_a_deux(None, None, false, None, None);
        assert!(un.contains("jeu a un joueur") && un.contains("non demande"), "{un}");
        let deux = resume_du_jeu_a_deux(Some("verticale"), Some(" LULUTEST "), true, None, Some(""));
        assert!(deux.contains("ecran partage : verticale") && deux.contains("compte LULUTEST") && deux.contains("mot de passe recu"), "{deux}");
        assert!(deux.contains("le premier du compte") && deux.contains("la premiere branchee"), "{deux}");
        let sans_mdp = resume_du_jeu_a_deux(Some("verticale"), Some("qa2"), false, Some("Perso"), Some("2"));
        assert!(sans_mdp.contains("mot de passe ABSENT") && sans_mdp.contains("personnage Perso") && sans_mdp.contains("manette 2"), "{sans_mdp}");
    }

    /// Une `App` sans rendu : fenetre, camera 1 (avec ses reglages), camera d'interface, une
    /// session 2 en jeu et son avatar.
    fn app_partagee(actif: bool) -> App {
        use bevy::camera::visibility::RenderLayers;
        use bevy::camera::Exposure;
        use bevy::core_pipeline::tonemapping::Tonemapping;
        use bevy::pbr::DistanceFog;
        let mut app = App::new();
        app.add_plugins(bevy::state::app::StatesPlugin)
            .insert_state(crate::AppState::InGame)
            .insert_resource(EcranPartage { actif })
            .init_resource::<EntreesJoueur2>()
            .init_resource::<EtatJoueur2>()
            .init_resource::<crate::sessions::Possession>()
            .init_resource::<FormatDuJoueur1>();
        let mut sessions = Sessions::default();
        let mut session = crate::sessions::SessionSecondaire::nouvelle(1, "deux".into(), None, StatutDeSession::EnJeu { guid: 2 }, None);
        session.carte = Some(0);
        sessions.secondaires.push(session);
        app.insert_resource(sessions);
        app.add_systems(Update, (monter_la_camera_2_system, viewports_system).chain());
        app.init_resource::<crate::tiles::CentreDuJoueur2>()
            .init_resource::<PrereglageEcranPartage>()
            .init_resource::<quest3d_features::FeatureCvarRegistry>()
            .init_resource::<Time>()
            .insert_resource(crate::net_shared::WorldStatusRes(crate::net_shared::WorldStatus::InWorld { player_guid: 1, map_id: 0 }));
        app.add_systems(Update, vue_du_joueur_2_system.after(monter_la_camera_2_system));
        app.add_systems(Update, (demonter_l_ecran_partage_system, prereglage_ecran_partage_system).chain());
        ajouter_les_recopies(&mut app);
        app.world_mut().spawn((Window { resolution: bevy::window::WindowResolution::new(1920, 1080), ..default() }, PrimaryWindow));
        app.world_mut().spawn((
            Camera3d::default(),
            Camera::default(),
            PrimaryCamera,
            Exposure { ev100: 7.0 },
            Tonemapping::SomewhatBoringDisplayTransform,
            DistanceFog::default(),
            RenderLayers::from_layers(&[0, 3]),
        ));
        app.world_mut().spawn((Camera2d, Camera { order: 1, ..default() }, quest3d_gui::GuiCamera));
        app.world_mut().spawn((Transform::from_xyz(10.0, 0.0, 5.0), AvatarSecondaire));
        app
    }

    fn camera_2(app: &mut App) -> Option<Entity> {
        app.world_mut().query_filtered::<Entity, With<CameraJoueur2>>().iter(app.world()).next()
    }

    /// TSK-991 etape 1 : ordre `ORDRE_CAMERA_2` (3 depuis l'essai du 2026-12-03), reglages de rendu de la camera 1 recopies (couche de l'eau,
    /// exposition, tonemapping, brouillard), moities gauche / droite, interface du joueur 1 a
    /// gauche et camera d'interface par defaut ; a l'arret, tout revient a la fenetre entiere.
    #[test]
    fn la_vue_2_recopie_les_reglages_et_partage_la_fenetre() {
        use bevy::camera::visibility::RenderLayers;
        use bevy::camera::Exposure;
        use bevy::pbr::DistanceFog;
        let mut app = app_partagee(true);
        app.update();
        app.update();
        let c2 = camera_2(&mut app).expect("camera 2 montee");
        let w = app.world();
        assert_eq!(w.get::<Camera>(c2).unwrap().order, ORDRE_CAMERA_2);
        // TSK-991 decision 17 : plus la couche de son ciel.
        assert_eq!(w.get::<RenderLayers>(c2), Some(&RenderLayers::from_layers(&[0, 3, quest3d_multi::ciel::COUCHE_CIEL_2])), "l'eau (couche 3) est visible du joueur 2");
        assert_eq!(w.get::<Exposure>(c2).map(|e| e.ev100), Some(7.0));
        assert!(w.get::<DistanceFog>(c2).is_some());
        assert_eq!(
            w.get::<bevy::core_pipeline::tonemapping::Tonemapping>(c2),
            Some(&bevy::core_pipeline::tonemapping::Tonemapping::SomewhatBoringDisplayTransform)
        );
        let vp2 = w.get::<Camera>(c2).unwrap().viewport.clone().unwrap();
        assert_eq!((vp2.physical_position, vp2.physical_size), (UVec2::new(960, 0), UVec2::new(960, 1080)));
        let app_w = app.world_mut();
        let vp1 = app_w.query_filtered::<&Camera, With<PrimaryCamera>>().single(app_w).unwrap().viewport.clone().unwrap();
        assert_eq!((vp1.physical_position, vp1.physical_size), (UVec2::ZERO, UVec2::new(960, 1080)));
        let (gui, defaut) = app_w.query_filtered::<(&Camera, Has<IsDefaultUiCamera>), With<quest3d_gui::GuiCamera>>().single(app_w).unwrap();
        assert_eq!(gui.viewport.as_ref().map(|v| v.physical_size), Some(UVec2::new(960, 1080)));
        assert!(defaut, "IsDefaultUiCamera sur l'interface du joueur 1");
        assert_eq!(app_w.resource::<FormatDuJoueur1>().0, Some(960.0 / 1080.0));
        // TSK-991 etape 2 : le HUD natif du joueur 2 vise sa camera.
        let cible = app_w.query_filtered::<&bevy::ui::UiTargetCamera, With<HudJoueur2>>().single(app_w).unwrap();
        assert_eq!(cible.entity(), c2);
        assert!(app_w.query::<&crate::hud_joueur_2::PieceDuHud>().iter(app_w).count() >= 6 * 3 + 9);
        // Un reglage change sur la camera 1 (CVar) suit sur la camera 2.
        let c1 = app_w.query_filtered::<Entity, With<PrimaryCamera>>().single(app_w).unwrap();
        app_w.entity_mut(c1).insert(Exposure { ev100: 9.0 });
        app_w.entity_mut(c1).remove::<DistanceFog>();
        app.update();
        assert_eq!(app.world().get::<Exposure>(c2).map(|e| e.ev100), Some(9.0));
        assert!(app.world().get::<DistanceFog>(c2).is_none());
        // TSK-991 etape 4 bis : une session 2 en erreur garde sa vue (le joueur 2 y lit l'erreur).
        app.world_mut().resource_mut::<Sessions>().secondaires[0].statut = StatutDeSession::Echec("coupure".into());
        app.update();
        assert!(camera_2(&mut app).is_some(), "la vue reste montee sur l'erreur");
        // Arret : le joueur 2 ferme sa session.
        app.world_mut().resource_mut::<Sessions>().secondaires.clear();
        app.update();
        assert!(camera_2(&mut app).is_none());
        let app_w = app.world_mut();
        assert_eq!(app_w.query::<&crate::hud_joueur_2::PieceDuHud>().iter(app_w).count(), 0, "HUD retire avec ses enfants");
        assert!(app_w.query_filtered::<&Camera, With<PrimaryCamera>>().single(app_w).unwrap().viewport.is_none());
        let (gui, defaut) = app_w.query_filtered::<(&Camera, Has<IsDefaultUiCamera>), With<quest3d_gui::GuiCamera>>().single(app_w).unwrap();
        assert!(gui.viewport.is_none() && !defaut);
        assert_eq!(app_w.resource::<FormatDuJoueur1>().0, None);
    }

    /// TSK-991 / § 4 de la conception : sans `EcranPartage`, aucune camera 2, rien ne change.
    #[test]
    fn sans_ecran_partage_aucune_camera_2() {
        let mut app = app_partagee(false);
        app.update();
        app.update();
        assert!(camera_2(&mut app).is_none());
        let app_w = app.world_mut();
        assert!(app_w.query_filtered::<&Camera, With<PrimaryCamera>>().single(app_w).unwrap().viewport.is_none());
        let defaut = app_w.query_filtered::<Has<IsDefaultUiCamera>, With<quest3d_gui::GuiCamera>>().single(app_w).unwrap();
        assert!(!defaut);
        assert_eq!(app_w.resource::<FormatDuJoueur1>().0, None);
    }

    fn attente(app: &mut App) -> (Visibility, String) {
        use crate::hud_joueur_2::PieceDuHud;
        let w = app.world_mut();
        let v = w.query::<(&PieceDuHud, &Visibility)>().iter(w).find(|(p, _)| **p == PieceDuHud::Attente).map(|(_, v)| *v).unwrap();
        let t = w.query::<(&PieceDuHud, &Text)>().iter(w).find(|(p, _)| **p == PieceDuHud::AttenteTexte).map(|(_, t)| t.0.clone()).unwrap();
        (v, t)
    }

    /// TSK-991 etape 4 : meme carte, le streaming suit aussi l'avatar 2 ; deux cartes, le joueur 2
    /// voit l'ecran d'attente (sans plantage) et seul le joueur 1 est servi ; retour sur la meme
    /// carte, le jeu reprend.
    #[test]
    fn deux_cartes_donnent_l_ecran_d_attente_et_un_seul_centre() {
        let mut app = app_partagee(true);
        app.update();
        app.update();
        assert_eq!(app.world().resource::<crate::tiles::CentreDuJoueur2>().0, Some(Vec3::new(10.0, 0.0, 5.0)));
        assert_eq!(attente(&mut app).0, Visibility::Hidden);
        // Le joueur 2 passe sur Kalimdor (carte 1) ; son avatar sort de la scene.
        app.world_mut().resource_mut::<Sessions>().secondaires[0].carte = Some(1);
        let w = app.world_mut();
        let avatar = w.query_filtered::<Entity, With<AvatarSecondaire>>().single(w).unwrap();
        w.despawn(avatar);
        app.update();
        assert_eq!(app.world().resource::<crate::tiles::CentreDuJoueur2>().0, None, "un seul centre : le joueur 1");
        let (v, t) = attente(&mut app);
        assert_eq!(v, Visibility::Inherited);
        assert!(t.contains("autre carte (carte 1)"), "{t}");
        assert!(camera_2(&mut app).is_some(), "la vue reste montee");
        // Le joueur 1 le rejoint : meme carte, avatar de retour.
        app.world_mut().resource_mut::<crate::net_shared::WorldStatusRes>().0 = crate::net_shared::WorldStatus::InWorld { player_guid: 1, map_id: 1 };
        app.update();
        assert_eq!(attente(&mut app).1, texte_d_attente(VueJoueur2::SansAvatar));
        app.world_mut().spawn((Transform::from_xyz(-3.0, 1.0, 2.0), AvatarSecondaire));
        app.update();
        assert_eq!(attente(&mut app).0, Visibility::Hidden);
        assert_eq!(app.world().resource::<crate::tiles::CentreDuJoueur2>().0, Some(Vec3::new(-3.0, 1.0, 2.0)));
        assert_eq!(etat_de_la_vue_2(None, Some(4), true, false), VueJoueur2::Jeu, "carte principale inconnue : comme avant");
    }

    /// TSK-991 etape 4 ter : la carte du joueur 2 chargee a part, l'ecran d'attente disparait, la
    /// camera 2 ne voit plus que la couche de la carte 2 (et plus l'eau ni le monde du joueur 1), la
    /// carte 1 ne se charge pas autour du joueur 2 ; la carte 2 demontee, tout revient.
    #[test]
    fn la_carte_2_chargee_rend_le_jeu_au_joueur_2_sur_sa_couche() {
        use bevy::camera::visibility::RenderLayers;
        let mut app = app_partagee(true);
        app.init_resource::<crate::carte_2::CarteDuJoueur2>();
        app.update();
        app.update();
        let c2 = camera_2(&mut app).unwrap();
        assert_eq!(app.world().get::<RenderLayers>(c2), Some(&RenderLayers::from_layers(&[0, 3, quest3d_multi::ciel::COUCHE_CIEL_2])));
        app.world_mut().resource_mut::<Sessions>().secondaires[0].carte = Some(1);
        app.world_mut().resource_mut::<crate::carte_2::CarteDuJoueur2>().monde = Some(crate::carte_2::MondeDeLaCarte2::nouveau(1, Some("Kalimdor")));
        app.update();
        app.update();
        assert_eq!(attente(&mut app).0, Visibility::Hidden, "plus d'ecran d'attente");
        assert_eq!(app.world().get::<RenderLayers>(c2), Some(&crate::carte_2::couches_de_la_carte_2().with(quest3d_multi::ciel::COUCHE_CIEL_2)), "la camera 2 ne voit que sa carte (et son ciel)");
        assert_eq!(app.world().resource::<crate::tiles::CentreDuJoueur2>().0, None, "la carte 1 ne suit que le joueur 1");
        app.world_mut().resource_mut::<crate::carte_2::CarteDuJoueur2>().monde = None;
        app.world_mut().resource_mut::<Sessions>().secondaires[0].carte = Some(0);
        app.update();
        app.update();
        assert_eq!(app.world().get::<RenderLayers>(c2), Some(&RenderLayers::from_layers(&[0, 3, quest3d_multi::ciel::COUCHE_CIEL_2])), "meme carte : couches de la camera 1");
        assert_eq!(app.world().resource::<crate::tiles::CentreDuJoueur2>().0, Some(Vec3::new(10.0, 0.0, 5.0)));
    }

    /// TSK-991 etape 4 : le preregleur est impose au montage de la vue 2 et restaure au demontage.
    #[test]
    fn le_preregleur_ecran_partage_est_impose_puis_restaure() {
        #[derive(Resource)]
        struct Ombres(String);
        let mut app = app_partagee(true);
        let mut registre = quest3d_features::FeatureCvarRegistry::default();
        registre.ajouter(quest3d_features::CvarFeature {
            nom: "quest3dShadows",
            libelle: "",
            panneau: "",
            genre: quest3d_features::GenreCvar::Booleen,
            lire: |w| w.resource::<Ombres>().0.clone(),
            ecrire: |w, v| w.resource_mut::<Ombres>().0 = v.to_string(),
        });
        app.insert_resource(registre).insert_resource(Ombres("1".into()));
        app.update();
        app.update();
        assert!(camera_2(&mut app).is_some());
        assert_eq!(app.world().resource::<Ombres>().0, "0", "impose pendant l'ecran partage");
        assert!(app.world().resource::<PrereglageEcranPartage>().avant.is_some());
        app.world_mut().resource_mut::<Sessions>().secondaires.clear();
        app.update();
        assert_eq!(app.world().resource::<Ombres>().0, "1", "restaure a la sortie");
        assert!(app.world().resource::<PrereglageEcranPartage>().avant.is_none());
        // Sans ecran partage : jamais touche.
        let mut app = app_partagee(false);
        app.insert_resource(Ombres("1".into()));
        app.update();
        assert!(app.world().resource::<PrereglageEcranPartage>().avant.is_none());
    }

    /// TSK-991 etape 4 bis : la moitie du joueur 2 montre sa connexion, puis son refus ; le joueur 1
    /// garde sa moitie ; B ferme la session 2 et rend toute la fenetre au joueur 1 ; Start (sans
    /// identifiants en memoire, ici) ne rouvre rien.
    #[test]
    fn la_moitie_du_joueur_2_montre_sa_connexion_et_ses_refus() {
        let mut app = app_partagee(true);
        app.add_systems(Update, crate::sessions::reconnecter_le_joueur_2_system.before(demonter_l_ecran_partage_system));
        {
            let mut sessions = app.world_mut().resource_mut::<Sessions>();
            sessions.secondaires[0].statut = StatutDeSession::Connexion;
            sessions.secondaires[0].personnage = Some("Mage".into());
        }
        let w = app.world_mut();
        let avatar = w.query_filtered::<Entity, With<AvatarSecondaire>>().single(w).unwrap();
        w.despawn(avatar);
        app.update();
        app.update();
        assert!(camera_2(&mut app).is_some(), "vue montee des la connexion");
        let (v, t) = attente(&mut app);
        assert_eq!(v, Visibility::Inherited);
        assert_eq!(t, "Joueur 2 : connexion du compte deux (Mage)...");
        assert_eq!(app.world().resource::<crate::tiles::CentreDuJoueur2>().0, None);
        // Refus : le texte de l'erreur et l'invite.
        let refus = quest3d_multi::connexion::ErreurJoueur2::EntreeRefusee(0x42).texte_avec_invite();
        app.world_mut().resource_mut::<Sessions>().secondaires[0].statut = StatutDeSession::Echec(refus.clone());
        app.update();
        let (v, t) = attente(&mut app);
        assert_eq!((v, t.as_str()), (Visibility::Inherited, refus.as_str()));
        assert!(t.contains("ALREADY_ONLINE") && t.contains("Start : se reconnecter"), "{t}");
        let w = app.world_mut();
        let vp1 = w.query_filtered::<&Camera, With<PrimaryCamera>>().single(w).unwrap().viewport.clone().unwrap();
        assert_eq!(vp1.physical_size, UVec2::new(960, 1080), "le joueur 1 garde sa moitie");
        // Start sans identifiants : rien ne change.
        app.world_mut().resource_mut::<EntreesJoueur2>().menu = true;
        app.update();
        app.world_mut().resource_mut::<EntreesJoueur2>().menu = false;
        assert!(matches!(app.world().resource::<Sessions>().secondaires[0].statut, StatutDeSession::Echec(_)));
        // B : la session 2 est fermee, le joueur 1 reprend toute la fenetre.
        app.world_mut().resource_mut::<EntreesJoueur2>().retour = true;
        app.update();
        assert!(app.world().resource::<Sessions>().secondaires.is_empty());
        assert!(camera_2(&mut app).is_none());
        let w = app.world_mut();
        assert!(w.query_filtered::<&Camera, With<PrimaryCamera>>().single(w).unwrap().viewport.is_none());
    }

    #[test]
    fn seule_la_manette_du_joueur_touche_vibre() {
        let manettes = [10, 11];
        assert_eq!(manettes_a_faire_vibrer(false, 0, &manettes), vec![10, 11], "a un joueur : toutes, comme avant");
        assert_eq!(manettes_a_faire_vibrer(true, 1, &manettes), vec![10], "joueur 2 : la premiere manette");
        assert!(manettes_a_faire_vibrer(true, 0, &manettes).is_empty(), "joueur 1 au clavier");
        assert!(manettes_a_faire_vibrer::<u8>(true, 1, &[]).is_empty());
        assert_eq!(crate::manette::vibration_pour((100, 100), (100, 100)), None);
        assert_eq!(crate::manette::vibration_pour((100, 100), (99, 100)), Some((0.2, 126)));
        assert_eq!(crate::manette::vibration_pour((100, 100), (50, 120)), None, "maximum change");
    }

    #[test]
    fn sans_variable_l_ecran_partage_est_inactif() {
        quest3d_plateforme::env::remove_var("QUEST3D_ECRAN_PARTAGE");
        assert!(!EcranPartage::default().actif);
    }

    /// TSK-991 : hors ecran partage, aucun systeme de `quest3d-multi` (souris du joueur 1) n'est
    /// ajoute ; avec, il l'est.
    #[test]
    fn la_souris_du_joueur_1_ne_se_branche_qu_en_ecran_partage() {
        assert!(!souris_du_joueur_1_voulue(Some(EcranPartage { actif: false })));
        assert!(souris_du_joueur_1_voulue(Some(EcranPartage { actif: true })));
        let mut app = App::new();
        app.insert_resource(EcranPartage { actif: false });
        if souris_du_joueur_1_voulue(app.world().get_resource::<EcranPartage>().copied()) {
            app.add_plugins(quest3d_multi::interface::joueur_1::SourisDuJoueur1Plugin);
        }
        assert!(app.world().get_resource::<quest3d_multi::interface::joueur_1::SourisDuJoueur1>().is_none());
    }

    /// TSK-991 (2e essai du 2026-12-03) : la mesure suit le temps reel. Images de 400 ms : le temps
    /// virtuel (`Res<Time>`) les bornait a 250 ms, le journal ecrivait « 4,0 i/s ».
    #[test]
    fn tsk991_le_cout_par_image_se_mesure_au_temps_reel() {
        use bevy::time::TimeUpdateStrategy;
        let mut app = App::new();
        app.add_plugins(bevy::time::TimePlugin)
            .insert_resource(TimeUpdateStrategy::ManualDuration(std::time::Duration::from_millis(400)))
            .init_resource::<MesureDuJoueur2>()
            .add_systems(Last, journal_du_cout_par_image_system);
        app.world_mut().spawn(CameraJoueur2::default());
        for _ in 0..6 {
            app.update();
        }
        let m = &app.world().resource::<MesureDuJoueur2>().0;
        let virtuel = app.world().resource::<Time<Virtual>>().delta_secs();
        assert!(virtuel <= quest3d_multi::mesure::DELTA_VIRTUEL_MAX_S + 1e-6, "temps virtuel borne : {virtuel}");
        assert_eq!(m.images, 6);
        assert!(m.ecoule_s >= 5.0 * 0.4 - 1e-3, "temps reel cumule : {} s", m.ecoule_s);
        assert!((m.pire_image_s - 0.4).abs() < 1e-3, "pire image : {}", m.pire_image_s);
    }
}
