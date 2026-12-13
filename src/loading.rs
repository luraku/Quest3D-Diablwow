//! TSK-736 / DEC-040 -- `AppState::Loading` : le monde se monte masque, derriere
//! un ecran de chargement, avant le passage a `InGame`.
//!
//! Critere : files de spawn videes sur 6 iterations consecutives, minimum 1,5 s, plafond 30 s, sol sous le
//! joueur pret (TSK-1451 : reglages propres a Quest3D). Le critere (`CritereChargement`) est pur : il ne lit ni
//! l'ECS ni le rendu, pour etre teste seul.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use bevy::prelude::*;

use crate::AppState;

pub const DUREE_MINIMALE: f32 = 1.5;
pub const DUREE_PLAFOND: f32 = 30.0;
pub const ITERATIONS_INACTIVES: u32 = 6;

/// Image de l'ecran de chargement, remplacable (chemin sous `assets/`). Absente
/// ou illisible : fond uni, la barre reste lisible.
const IMAGE_CHARGEMENT: &str = "ui/chargement.png";

/// Pourquoi le plafond a ete atteint (jamais silencieux, cf. C04).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sortie {
    Prete,
    Plafond { travail_en_attente: bool, sol_absent: bool },
}

#[derive(Debug, Clone)]
pub struct CritereChargement {
    minimum: f32,
    plafond: f32,
    iterations_requises: u32,
    ecoule: f32,
    inactives: u32,
}

impl Default for CritereChargement {
    fn default() -> Self {
        Self::new(DUREE_MINIMALE, plafond_du_mode(), ITERATIONS_INACTIVES)
    }
}

/// TSK-1386 : en Retail, les tuiles absentes du client local viennent du CDN (plusieurs dizaines de secondes chacune au
/// premier passage) : on attend le sol jusqu'a 5 minutes plutot que de lacher le joueur dans le vide.
fn plafond_du_mode() -> f32 {
    if crate::connection::protocole_de_depart() == crate::connection::PROTOCOLE_RETAIL { 300.0 } else { DUREE_PLAFOND }
}

impl CritereChargement {
    pub fn new(minimum: f32, plafond: f32, iterations_requises: u32) -> Self {
        Self { minimum, plafond, iterations_requises, ecoule: 0.0, inactives: 0 }
    }

    pub fn ecoule(&self) -> f32 {
        self.ecoule
    }

    /// Une iteration. `Some` quand le chargement est fini (normalement ou au
    /// plafond), `None` sinon.
    pub fn avancer(&mut self, dt: f32, travail_en_attente: bool, sol_pret: bool) -> Option<Sortie> {
        self.ecoule += dt;
        if travail_en_attente {
            self.inactives = 0;
        } else {
            self.inactives += 1;
        }
        let converge = self.inactives >= self.iterations_requises && sol_pret;
        if self.ecoule >= self.minimum && converge {
            return Some(Sortie::Prete);
        }
        if self.ecoule >= self.plafond {
            return Some(Sortie::Plafond { travail_en_attente, sol_absent: !sol_pret });
        }
        None
    }
}

/// TSK-1200 : rayon (en tuiles, distance de Tchebychev) autour de la tuile du joueur dans lequel la
/// file de placements retient l'ecran de chargement. La file ne porte qu'une tuile a la fois et
/// `stream_tiles_system` pose la tuile prechargee suivante des que la precedente est vide : sans ce
/// rayon, tout le rayon de vue (25 tuiles et plus) devait etre peuple sans interruption de 5 trames
/// avant de sortir, ce qui dependait du hasard (une lecture de tuile plus lente cree le trou) et
/// pouvait durer plus que le plafond. Les tuiles lointaines se peuplent ensuite en jeu, comme a
/// chaque deplacement.
pub const RAYON_PLACEMENTS_BLOQUANTS: i32 = 1;

/// TSK-1200 : la file de placements retient-elle l'ecran ? Oui si elle porte une tuile a moins de
/// `RAYON_PLACEMENTS_BLOQUANTS` de celle du joueur, ou si l'une des deux est inconnue (prudence).
pub fn placements_bloquants(tuile_joueur: Option<(i32, i32)>, tuile_file: Option<(i32, i32)>, restants: usize) -> bool {
    if restants == 0 {
        return false;
    }
    match (tuile_joueur, tuile_file) {
        (Some(j), Some(f)) => (j.0 - f.0).abs().max((j.1 - f.1).abs()) <= RAYON_PLACEMENTS_BLOQUANTS,
        _ => true,
    }
}

/// TSK-1200 : seules les creations d'entites sont du travail de chargement. Mouvements, splines et
/// valeurs arrivent du serveur en continu (PNJ qui marchent) : les compter remettait a zero le
/// compteur d'iterations inactives a chaque paquet, sans fin dans une zone peuplee.
pub fn creations_en_attente(file: &std::collections::VecDeque<quest3d_net::world::update_object::ObjectUpdate>) -> usize {
    file.iter().filter(|u| matches!(u, quest3d_net::world::update_object::ObjectUpdate::Create { .. })).count()
}

/// TSK-1200 : nombre de trames ou chaque categorie de travail etait presente pendant le chargement
/// (journal de sortie, pour savoir ce qui a retenu l'ecran).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SuiviDesAttentes {
    pub trames: u32,
    /// File de placements d'une tuile proche du joueur (bloquante).
    pub placements_proches: u32,
    /// File de placements d'une tuile lointaine (non bloquante depuis TSK-1200).
    pub placements_lointains: u32,
    /// Creations d'entites en attente (bloquantes).
    pub creations: u32,
    /// Mises a jour hors creation restees en file (non bloquantes depuis TSK-1200).
    pub autres_mises_a_jour: u32,
    /// Sol sous le joueur absent.
    pub sol_absent: u32,
}

impl SuiviDesAttentes {
    pub fn noter(&mut self, placements_proches: bool, placements_lointains: bool, creations: bool, autres: bool, sol_absent: bool) {
        self.trames += 1;
        self.placements_proches += placements_proches as u32;
        self.placements_lointains += placements_lointains as u32;
        self.creations += creations as u32;
        self.autres_mises_a_jour += autres as u32;
        self.sol_absent += sol_absent as u32;
    }

    pub fn resume(&self) -> String {
        format!(
            "trames={} dont placements proches={} placements lointains={} creations={} autres mises a jour={} sol absent={}",
            self.trames, self.placements_proches, self.placements_lointains, self.creations, self.autres_mises_a_jour, self.sol_absent
        )
    }
}

/// Nombre d'elements nommes par categorie dans le journal du plafond.
const ELEMENTS_AU_JOURNAL: usize = 8;

/// TSK-1200 : ce qui reste en attente quand le plafond est atteint, par categorie, avec les premiers
/// elements (chemins de modeles, entites) : le prochain essai dit quelle file retenait l'ecran.
pub fn rapport_d_attente(
    file_placements: &crate::tiles::PlacementSpawnQueue,
    prechauffe: &crate::tiles::PrechauffeModeles,
    updates: &std::collections::VecDeque<quest3d_net::world::update_object::ObjectUpdate>,
    streamed: &crate::tiles::StreamedTiles,
    tuile_joueur: Option<(i32, i32)>,
    sol_pret: bool,
    suivi: &SuiviDesAttentes,
) -> String {
    use quest3d_net::world::update_object::ObjectUpdate;
    let (attendent_modele, premiers_placements) = file_placements.apercu(prechauffe, ELEMENTS_AU_JOURNAL);
    let bloquants = placements_bloquants(tuile_joueur, file_placements.tuile(), file_placements.restants());
    let creations: Vec<String> = updates
        .iter()
        .filter_map(|u| match u {
            ObjectUpdate::Create { guid, object_type, fields, .. } => {
                Some(format!("{object_type:?} 0x{guid:X} entry={:?} display={:?}", fields.entry, fields.display_id))
            }
            _ => None,
        })
        .take(ELEMENTS_AU_JOURNAL)
        .collect();
    let nb_creations = creations_en_attente(updates);
    let (en_vol, premiers_en_vol) = prechauffe.apercu(ELEMENTS_AU_JOURNAL);
    let (posees, prechargees, lecture) = streamed.etat_du_flux();
    format!(
        "placements : tuile={:?} restants={} bloquants={bloquants} attendent leur modele={attendent_modele} premiers={premiers_placements:?} | \
         creations : {nb_creations} premieres={creations:?} autres mises a jour={} | \
         prechauffe : {en_vol} en vol premiers={premiers_en_vol:?} | \
         tuiles : posees={posees} prechargees={prechargees} lecture en cours={lecture:?} | \
         joueur : tuile={tuile_joueur:?} sol pret={sol_pret} | {}",
        file_placements.tuile(),
        file_placements.restants(),
        updates.len() - nb_creations,
        suivi.resume()
    )
}

/// Etapes reelles du chargement : la barre en est la fraction accomplie.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Etapes {
    pub terrain: bool,
    pub avatar: bool,
    pub hud: bool,
    pub spawns: bool,
}

impl Etapes {
    pub fn fraction(self) -> f32 {
        [self.terrain, self.avatar, self.hud, self.spawns].iter().filter(|e| **e).count() as f32 / 4.0
    }
}

#[derive(Resource)]
pub struct ChargementEnCours {
    pub critere: CritereChargement,
    /// Progression affichee : monotone, bornee a [0,1].
    pub progression: f32,
    /// TSK-1200 : ce qui a retenu l'ecran, trame par trame.
    pub suivi: SuiviDesAttentes,
}

impl ChargementEnCours {
    pub fn nouvelle() -> Self {
        Self { critere: CritereChargement::default(), progression: 0.0, suivi: SuiviDesAttentes::default() }
    }

    pub fn mettre_a_jour(&mut self, etapes: Etapes) -> f32 {
        self.progression = self.progression.max(etapes.fraction()).clamp(0.0, 1.0);
        self.progression
    }
}

#[derive(Component)]
pub struct EcranChargement;
#[derive(Component)]
pub struct BarreChargement;
#[derive(Component)]
pub struct TexteChargement;

/// Dimensions de `ui/chargement.png` (remplacable : garder le ratio 3:2 ou rogner).
const IMAGE_LARGEUR: f32 = 1536.0;
const IMAGE_HAUTEUR: f32 = 1024.0;
const LARGEUR_BARRE: f32 = 600.0;
const HAUTEUR_BARRE: f32 = 24.0;
/// La camera 2D coupe a +-1000 ; la profondeur du HUD reste sous 200.
const Z_ECRAN: f32 = 900.0;

/// `OnEnter(Loading)`.
pub fn demarrer_chargement(mut commands: Commands, asset_server: Res<AssetServer>, windows: Query<&Window>) {
    // Espace virtuel de la camera 2D : hauteur fixe, largeur selon la fenetre.
    let h_virt = quest3d_gui::ui_scale::hauteur_virtuelle();
    let aspect = windows.iter().next().map_or(16.0 / 9.0, |w| w.width() / w.height().max(1.0));
    let w_virt = h_virt * aspect;
    commands.insert_resource(ChargementEnCours::nouvelle());
    // Barre en bas : le centre de l'image porte le logo et la scene.
    let y_barre = -h_virt / 2.0 + 70.0;
    // Un fichier absent donnerait une erreur de chargement a chaque lancement :
    // on ne demande l'image que si elle existe.
    let racine = quest3d_plateforme::env::var("BEVY_ASSET_ROOT").unwrap_or_else(|_| ".".into());
    let existe = std::path::Path::new(&racine).join("assets").join(IMAGE_CHARGEMENT).existe();
    let mut fond = Sprite::from_color(Color::BLACK, Vec2::splat(20000.0));
    let mut image = None;
    if existe {
        let h: Handle<Image> = asset_server.load(IMAGE_CHARGEMENT);
        // Remplit l'ecran en gardant les proportions (rogne le surplus).
        let echelle = (w_virt / IMAGE_LARGEUR).max(h_virt / IMAGE_HAUTEUR);
        image = Some(Sprite { image: h, custom_size: Some(Vec2::new(IMAGE_LARGEUR * echelle, IMAGE_HAUTEUR * echelle)), ..default() });
    } else {
        info!("[chargement] {IMAGE_CHARGEMENT} absent : fond uni");
    }
    fond.custom_size = Some(Vec2::splat(20000.0));
    commands.spawn((EcranChargement, fond, Transform::from_xyz(0.0, 0.0, Z_ECRAN)));
    if let Some(s) = image {
        commands.spawn((EcranChargement, s, Transform::from_xyz(0.0, 0.0, Z_ECRAN + 1.0)));
    }
    commands.spawn((
        EcranChargement,
        Sprite::from_color(Color::srgb(0.15, 0.15, 0.15), Vec2::new(LARGEUR_BARRE + 6.0, HAUTEUR_BARRE + 6.0)),
        Transform::from_xyz(0.0, y_barre, Z_ECRAN + 2.0),
    ));
    commands.spawn((
        EcranChargement,
        BarreChargement,
        Sprite {
            color: Color::srgb(0.9, 0.7, 0.1),
            custom_size: Some(Vec2::new(0.0, HAUTEUR_BARRE)),
            ..default()
        },
        bevy::sprite::Anchor::CENTER_LEFT,
        Transform::from_xyz(-LARGEUR_BARRE / 2.0, y_barre, Z_ECRAN + 3.0),
    ));
    commands.spawn((
        EcranChargement,
        Sprite::from_color(Color::srgba(0.0, 0.0, 0.0, 0.65), Vec2::new(260.0, 30.0)),
        Transform::from_xyz(0.0, y_barre + 32.0, Z_ECRAN + 3.5),
    ));
    commands.spawn((
        EcranChargement,
        TexteChargement,
        Text2d::new("Chargement... 0 %"),
        TextColor(Color::WHITE),
        Transform::from_xyz(0.0, y_barre + 30.0, Z_ECRAN + 4.0),
    ));
}

/// `OnExit(Loading)`, quel que soit l'etat suivant (InGame ou MainMenu).
pub fn retirer_chargement(mut commands: Commands, ecran: Query<Entity, With<EcranChargement>>) {
    for e in &ecran {
        commands.entity(e).despawn();
    }
    commands.remove_resource::<ChargementEnCours>();
}

/// Mesure les etapes sur le monde reel puis avance le critere.
#[allow(clippy::too_many_arguments)]
pub fn chargement_system(
    mut commands: Commands,
    time: Res<Time<Real>>,
    mut capture_faite: Local<bool>,
    etat: Option<ResMut<ChargementEnCours>>,
    file_placements: Res<crate::tiles::PlacementSpawnQueue>,
    updates: Res<crate::net_entities::PendingObjectUpdates>,
    prechauffe: Res<crate::tiles::PrechauffeModeles>,
    streamed: Res<crate::tiles::StreamedTiles>,
    login_pos: Res<crate::net_movement::ServerLoginPos>,
    avatar: Query<(), With<crate::camera_follow::Avatar>>,
    gui: Res<quest3d_gui::GuiState>,
    mut next_state: ResMut<NextState<AppState>>,
    mut barre: Query<&mut Sprite, With<BarreChargement>>,
    mut texte: Query<&mut Text2d, With<TexteChargement>>,
) {
    let Some(mut etat) = etat else { return };
    let tuile_joueur = login_pos.pos.map(|(x, y, _)| crate::coords::world_to_tile(x, y));
    let sol_pret = login_pos.applied && tuile_joueur.is_some_and(|t| streamed.contient(t));
    // TSK-1200 : seules les creations et les placements des tuiles proches retiennent l'ecran ; le reste
    // est note pour le journal de sortie.
    let restants = file_placements.restants();
    let placements_proches = placements_bloquants(tuile_joueur, file_placements.tuile(), restants);
    let creations = creations_en_attente(&updates.0);
    let travail = placements_proches || creations > 0;
    etat.suivi.noter(
        placements_proches,
        restants > 0 && !placements_proches,
        creations > 0,
        updates.0.len() > creations,
        !sol_pret,
    );
    let etapes = Etapes { terrain: sol_pret, avatar: !avatar.is_empty(), hud: !gui.rects.is_empty(), spawns: !travail };
    let progression = etat.mettre_a_jour(etapes);
    for mut s in &mut barre {
        s.custom_size = Some(Vec2::new(LARGEUR_BARRE * progression, HAUTEUR_BARRE));
    }
    for mut t in &mut texte {
        t.0 = format!("Chargement... {} %", (progression * 100.0).round() as u32);
    }
    // Preuve de rendu (TSK-736 C02/C06) : `QUEST3D_CAPTURE_CHARGEMENT=<chemin>`
    // photographie l'ecran pendant `Loading`, ce que le harnais ne fait pas
    // (il attend `InGame`).
    if !*capture_faite && etat.critere.ecoule() >= 0.5 {
        if let Ok(chemin) = quest3d_plateforme::env::var("QUEST3D_CAPTURE_CHARGEMENT") {
            commands
                .spawn(bevy::render::view::screenshot::Screenshot::primary_window())
                .observe(bevy::render::view::screenshot::save_to_disk(chemin));
            *capture_faite = true;
        }
    }
    // TSK-1386 : en Retail, le decor arrive du CDN pendant des minutes ; le sol sous le joueur suffit pour entrer.
    let travail_bloquant = travail && !(sol_pret && plafond_du_mode() > DUREE_PLAFOND);
    match etat.critere.avancer(time.delta_secs(), travail_bloquant, sol_pret) {
        None => {}
        Some(Sortie::Prete) => {
            info!("[chargement] monde pret en {:.1}s ({})", etat.critere.ecoule(), etat.suivi.resume());
            next_state.set(AppState::InGame);
        }
        Some(Sortie::Plafond { travail_en_attente, sol_absent }) => {
            warn!(
                "[chargement] plafond de {:.0}s atteint, entree en jeu forcee : travail en attente = {travail_en_attente}, sol du joueur absent = {sol_absent}",
                etat.critere.ecoule()
            );
            warn!(
                "[chargement] en attente au plafond : {}",
                rapport_d_attente(&file_placements, &prechauffe, &updates.0, &streamed, tuile_joueur, sol_pret, &etat.suivi)
            );
            next_state.set(AppState::InGame);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tour(c: &mut CritereChargement, n: usize, travail: bool, sol: bool) -> Option<Sortie> {
        let mut r = None;
        for _ in 0..n {
            r = c.avancer(1.0 / 60.0, travail, sol);
        }
        r
    }

    /// Files vides des le debut : on attend quand meme le minimum de duree.
    #[test]
    fn la_duree_minimale_est_respectee_files_vides() {
        let mut c = CritereChargement::default();
        assert_eq!(tour(&mut c, 60, false, true), None, "1 s < 2 s");
        assert_eq!(tour(&mut c, 70, false, true), Some(Sortie::Prete));
    }

    /// Une rafale de spawns remet le compteur a zero : sortie seulement apres
    /// 5 iterations vides consecutives.
    #[test]
    fn une_rafale_de_spawns_retarde_la_sortie() {
        let mut c = CritereChargement::new(0.0, 25.0, 5);
        assert_eq!(tour(&mut c, 4, false, true), None);
        assert_eq!(tour(&mut c, 1, true, true), None, "travail : compteur remis a zero");
        assert_eq!(tour(&mut c, 4, false, true), None);
        assert_eq!(tour(&mut c, 1, false, true), Some(Sortie::Prete));
    }

    /// Sol jamais pret : le plafond sort, avec le motif.
    #[test]
    fn le_plafond_dit_pourquoi() {
        let mut c = CritereChargement::new(2.0, 25.0, 5);
        assert_eq!(tour(&mut c, 60 * 24, false, false), None);
        assert_eq!(
            tour(&mut c, 120, false, false),
            Some(Sortie::Plafond { travail_en_attente: false, sol_absent: true })
        );
        let mut c = CritereChargement::new(2.0, 25.0, 5);
        assert_eq!(
            tour(&mut c, 60 * 26, true, true),
            Some(Sortie::Plafond { travail_en_attente: true, sol_absent: false })
        );
    }

    /// Sol pret mais files jamais vides : pas de sortie avant le plafond.
    #[test]
    fn le_sol_pret_ne_suffit_pas() {
        let mut c = CritereChargement::default();
        assert_eq!(tour(&mut c, 60 * 10, true, true), None);
    }

    /// TSK-1200 -- la file de placements d'une tuile lointaine ne retient pas l'ecran ; celle de la
    /// tuile du joueur ou d'une voisine, oui ; tuile inconnue : prudence.
    #[test]
    fn tsk1200_seules_les_tuiles_proches_retiennent_l_ecran() {
        let joueur = Some((32, 48));
        assert!(!placements_bloquants(joueur, Some((32, 48)), 0), "file vide");
        assert!(placements_bloquants(joueur, Some((32, 48)), 10));
        assert!(placements_bloquants(joueur, Some((33, 47)), 10), "voisine en diagonale");
        assert!(!placements_bloquants(joueur, Some((34, 48)), 10), "deux tuiles plus loin");
        assert!(!placements_bloquants(joueur, Some((30, 50)), 10));
        assert!(placements_bloquants(None, Some((34, 48)), 10), "joueur sans position");
        assert!(placements_bloquants(joueur, None, 10), "file sans tuile");
    }

    /// TSK-1200 -- mouvements, splines et disparitions ne sont pas du travail de chargement.
    #[test]
    fn tsk1200_les_mouvements_ne_comptent_pas_comme_travail() {
        use quest3d_net::world::update_object::{ObjectUpdate, Position};
        let pos = Position { x: 0.0, y: 0.0, z: 0.0, orientation: 0.0, transport: None };
        let file: std::collections::VecDeque<ObjectUpdate> = vec![
            ObjectUpdate::Movement { guid: 1, position: pos },
            ObjectUpdate::Spline { guid: 2, points: Vec::new(), duration_ms: 1000 },
            ObjectUpdate::OutOfRange(vec![3]),
            ObjectUpdate::TransportProgress { guid: 4, progress_ms: 10, position: None },
        ]
        .into();
        assert_eq!(creations_en_attente(&file), 0);
        assert_eq!(creations_en_attente(&std::collections::VecDeque::new()), 0);
    }

    /// TSK-1200 -- une file realimentee en continu (paquets de mouvement du serveur a chaque trame,
    /// tuiles lointaines posees l'une apres l'autre) ne retient plus l'ecran jusqu'au plafond.
    #[test]
    fn tsk1200_une_file_realimentee_en_continu_ne_bloque_pas() {
        use quest3d_net::world::update_object::{ObjectUpdate, Position};
        let pos = Position { x: 0.0, y: 0.0, z: 0.0, orientation: 0.0, transport: None };
        let joueur = Some((32, 48));
        let mut c = CritereChargement::new(DUREE_MINIMALE, DUREE_PLAFOND, ITERATIONS_INACTIVES);
        let mut suivi = SuiviDesAttentes::default();
        let mut sortie = None;
        for trame in 0..(60.0 * DUREE_PLAFOND) as u32 {
            // Chaque trame : un mouvement recu, et une tuile lointaine differente en file.
            let file: std::collections::VecDeque<ObjectUpdate> = vec![ObjectUpdate::Movement { guid: trame as u64, position: pos }].into();
            let tuile_file = Some((34 + (trame / 100 % 3) as i32, 46 + (trame / 300 % 5) as i32));
            let proches = placements_bloquants(joueur, tuile_file, 500);
            let creations = creations_en_attente(&file);
            suivi.noter(proches, !proches, creations > 0, file.len() > creations, false);
            if let Some(s) = c.avancer(1.0 / 60.0, proches || creations > 0, true) {
                sortie = Some((s, c.ecoule()));
                break;
            }
        }
        let (s, t) = sortie.expect("sortie");
        assert_eq!(s, Sortie::Prete);
        assert!(t < DUREE_MINIMALE + 0.1, "sortie a {t}s");
        assert_eq!(suivi.placements_proches, 0);
        assert_eq!(suivi.autres_mises_a_jour, suivi.trames);
        // Ancien critere (toute file non vide = travail) : plafond, comme dans les 3 parties de TSK-1200.
        let mut ancien = CritereChargement::new(DUREE_MINIMALE, DUREE_PLAFOND, ITERATIONS_INACTIVES);
        assert!(matches!(tour(&mut ancien, 60 * (DUREE_PLAFOND as usize + 1), true, true), Some(Sortie::Plafond { travail_en_attente: true, .. })));
    }

    /// TSK-1200 -- le journal du plafond nomme ce qui reste en attente, par categorie.
    #[test]
    fn tsk1200_le_rapport_du_plafond_detaille_les_files() {
        use quest3d_net::world::update_object::{ObjectUpdate, Position};
        let pos = Position { x: 0.0, y: 0.0, z: 0.0, orientation: 0.0, transport: None };
        let file: std::collections::VecDeque<ObjectUpdate> = vec![ObjectUpdate::Movement { guid: 1, position: pos }].into();
        let mut suivi = SuiviDesAttentes::default();
        suivi.noter(true, false, false, true, false);
        let r = rapport_d_attente(
            &crate::tiles::PlacementSpawnQueue::default(),
            &crate::tiles::PrechauffeModeles::default(),
            &file,
            &crate::tiles::StreamedTiles::default(),
            Some((32, 48)),
            true,
            &suivi,
        );
        for attendu in [
            "placements : tuile=None restants=0 bloquants=false",
            "creations : 0 premieres=[] autres mises a jour=1",
            "prechauffe : 0 en vol",
            "tuiles : posees=0 prechargees=0 lecture en cours=None",
            "joueur : tuile=Some((32, 48)) sol pret=true",
            "trames=1 dont placements proches=1",
        ] {
            assert!(r.contains(attendu), "{attendu:?} absent de {r:?}");
        }
    }

    #[test]
    fn la_progression_est_monotone_et_bornee() {
        let mut e = ChargementEnCours::nouvelle();
        let a = e.mettre_a_jour(Etapes { terrain: true, avatar: true, hud: false, spawns: false });
        assert_eq!(a, 0.5);
        let b = e.mettre_a_jour(Etapes::default());
        assert_eq!(b, 0.5, "ne recule pas");
        let c = e.mettre_a_jour(Etapes { terrain: true, avatar: true, hud: true, spawns: true });
        assert_eq!(c, 1.0);
        assert!((0.0..=1.0).contains(&e.progression));
    }
}
