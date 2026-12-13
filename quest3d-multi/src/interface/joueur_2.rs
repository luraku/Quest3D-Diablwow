//! L'interface FrameXML du joueur 2 (TSK-991, etapes 5 a 8 de la conception, decision 5 du
//! 2026-12-02 : jamais dans `quest3d-gui`).
//!
//! Etape 5 (ici) : la seconde machine Lua, **reduite** aux familles du HUD de combat
//! ([`FAMILLES_REDUITES`]), chargee hors du thread principal ([`ChargementHorsThread`]) avec les
//! budgets TSK-1419 du moteur (`LuaEngine::new` les pose ; chaque famille se charge dans le budget
//! d'un chargement), et sa memoire relevee ([`MesureDeLaVm2`]). Le chargement lui-meme (les
//! fonctions `init_ui_family` / `mount_ui_family`) est celui du binaire, passe en fermeture : ce
//! crate ne depend ni du binaire ni de `quest3d-lua`.
//!
//! Etape 6 : la pile du joueur 2 ([`PileJoueur2`]), un programme Bevy dedie que le binaire remplit
//! des systemes de synchronisation Lua et execute sous le contexte du joueur 2
//! (`crate::contexte::echanger_sans_marque`) ; [`pile_voulue`] dit quand elle tourne.
//!
//! Etape 7 : rendu de l'arene du joueur 2 dans la moitie droite : camera d'interface 2
//! ([`CameraInterfaceJoueur2`], couche [`super::rendu::COUCHE_INTERFACE_2`]), entites propres
//! ([`super::rendu`]), ecran virtuel de la moitie ([`ecran_de_la_vue_2`]), HUD natif retire quand
//! l'interface est dessinee ([`InterfaceJoueur2::remplace_le_hud_natif`]).
//!
//! Etape 8 : la manette du joueur 2 sur son interface : curseur virtuel borne a la moitie droite
//! ([`CurseurDuJoueur2`]) et ses clics ([`entrees_de_l_interface_2`]), menu du jeu
//! ([`MenuDuJoueur2`]), portee des boutons mesuree depuis l'avatar 2 ([`origine_de_la_portee`]) ;
//! boutons de barre et cycle de cible : `crate::entrees`.

use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Mutex;

use bevy::camera::visibility::RenderLayers;
use bevy::camera::ScalingMode;
use bevy::ecs::schedule::ScheduleLabel;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use quest3d_gui::input::{
    appuyer, commencer_le_glisser, deplacement_du_cadre, deplacer_le_cadre, purger_les_indices, quitter_la_fenetre, relacher, suivre_la_glissiere, survoler,
    topmost_widget_at, GuiInputEvent, SourisDeLImage,
};
use quest3d_gui::widget::Rect;
use quest3d_gui::{ui_scale, GuiState};

use super::curseur::{curseur_dans_la_zone, ZoneDeLInterface};
use super::rendu::{EntreesInterface2, COUCHE_INTERFACE_2};

/// Les familles FrameXML de la VM 2, dans l'ordre de montage du joueur 1 (`montage_lua.rs` : les
/// sacs d'abord, les barres d'action apres les cadres d'unite, les familles a la demande ensuite, la
/// discussion en dernier) ; noms de `UiFamily::as_str`. TSK-991 decision 22 (2026-12-03) : sacs, menu
/// du jeu, dialogues (`QuestFrame`, `GossipFrame`), journal et suivi des quetes, butin, discussion en
/// plus des cinq familles du HUD de combat (etape 5).
pub const FAMILLES_REDUITES: [&str; 11] = ["Bags", "PlayerFrame", "TargetFrame", "CastingBar", "ActionBars", "Buffs", "GameMenu", "Dialogue", "Quest", "Loot", "Chat"];

/// Cadres racines attendus dans la VM 2 une fois les familles reduites chargees.
pub const CADRES_REDUITS: [&str; 14] = [
    "PlayerFrame",
    "TargetFrame",
    "CastingBarFrame",
    "MainMenuBar",
    "ActionButton1",
    "BuffFrame",
    // TSK-991 decision 22.
    "ContainerFrame1",
    "GameMenuFrame",
    "QuestFrame",
    "QuestLogFrame",
    "WatchFrame",
    "LootFrame",
    "GroupLootFrame1",
    "ChatFrame1",
];

/// TSK-991 decision 21 : du menu du jeu FrameXML, la VM 2 ne monte que `GameMenuFrame` (ni les
/// panneaux d'options, ni l'aide, ni les raccourcis : leurs boutons y sont desactives).
pub const RACINES_DU_MENU_2: [&str; 1] = ["GameMenuFrame"];

/// Evenements d'entree en jeu diffuses une fois a la VM 2 quand elle prend son personnage, dans
/// l'ordre du client.
pub const EVENEMENTS_D_ENTREE: [&str; 3] = ["VARIABLES_LOADED", "PLAYER_LOGIN", "PLAYER_ENTERING_WORLD"];

/// La pile du joueur 2 : les systemes de synchronisation Lua de ses familles, chacun instance
/// distincte de celui du joueur 1 (ses `Local` lui sont propres), executes une fois par image sous
/// le contexte du joueur 2, apres la pile normale.
#[derive(ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
pub struct PileJoueur2;

/// La pile du joueur 2 tourne seulement en ecran partage, session 2 en jeu, contexte du joueur 2
/// cree et VM 2 chargee. A un joueur, jamais.
pub fn pile_voulue(ecran_partage: bool, session_2_en_jeu: bool, contexte_2: bool, vm_2_prete: bool) -> bool {
    ecran_partage && session_2_en_jeu && contexte_2 && vm_2_prete
}

/// Le chargement de la VM 2 est demande des que l'ecran partage a une session 2 et un contexte 2
/// (avant l'entree en jeu de la session : le chargement prend du temps), une seule fois.
pub fn chargement_voulu(ecran_partage: bool, session_2: bool, contexte_2: bool, deja_lance: bool) -> bool {
    ecran_partage && session_2 && contexte_2 && !deja_lance
}

/// Memoire et duree du chargement de la VM 2 (`Lua::used_memory`, octets).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MesureDeLaVm2 {
    /// Moteur neuf (API enregistree, aucun FrameXML).
    pub vide: usize,
    /// Apres chaque famille : (nom, memoire apres elle, erreur eventuelle).
    pub familles: Vec<(String, usize, Option<String>)>,
    /// Apres chargement et montage, apres un ramassage complet.
    pub apres: usize,
    pub duree_ms: f64,
    /// Interruptions du budget TSK-1419 pendant le chargement (attendu : 0).
    pub interruptions: u64,
}

fn mio(octets: usize) -> f64 {
    octets as f64 / (1024.0 * 1024.0)
}

impl MesureDeLaVm2 {
    /// Ce que coute la VM 2 de plus qu'un moteur vide.
    pub fn surcout(&self) -> usize {
        self.apres.saturating_sub(self.vide)
    }

    /// La ligne ecrite au journal (`[vm2] ...`).
    pub fn ligne_du_journal(&self) -> String {
        let familles: Vec<String> = self
            .familles
            .iter()
            .map(|(nom, octets, erreur)| match erreur {
                Some(e) => format!("{nom} {:.1} Mio (erreur : {e})", mio(*octets)),
                None => format!("{nom} {:.1} Mio", mio(*octets)),
            })
            .collect();
        format!(
            "[vm2] VM Lua du joueur 2 chargee hors du thread principal en {:.0} ms : {:.1} Mio (moteur vide {:.1} Mio, familles +{:.1} Mio) ; apres chaque famille : {} ; interruptions du budget : {}",
            self.duree_ms,
            mio(self.apres),
            mio(self.vide),
            mio(self.surcout()),
            familles.join(", "),
            self.interruptions
        )
    }
}

/// Un travail lance sur un fil a part, dont le resultat est releve sans attendre (une fois).
/// `Sync` (recepteur sous verrou) pour vivre dans une ressource.
pub struct ChargementHorsThread<T> {
    recepteur: Mutex<Option<Receiver<T>>>,
}

impl<T: Send + 'static> ChargementHorsThread<T> {
    /// Lance `travail` sur un fil nomme.
    pub fn lancer(nom: &str, travail: impl FnOnce() -> T + Send + 'static) -> Self {
        let (tx, rx) = channel();
        let lance = std::thread::Builder::new().name(nom.to_string()).spawn(move || {
            let _ = tx.send(travail());
        });
        if let Err(e) = lance {
            bevy::log::error!("[vm2] fil {nom} non lance : {e}");
        }
        Self { recepteur: Mutex::new(Some(rx)) }
    }

    /// Le resultat s'il est arrive (rendu une seule fois) ; `None` tant qu'il ne l'est pas ou s'il
    /// l'a deja ete, ou si le fil est mort sans rien rendre.
    pub fn relever(&self) -> Option<T> {
        let mut verrou = self.recepteur.lock().unwrap_or_else(|e| e.into_inner());
        let rx = verrou.as_ref()?;
        match rx.try_recv() {
            Ok(v) => {
                *verrou = None;
                Some(v)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                bevy::log::error!("[vm2] le fil de chargement s'est arrete sans resultat");
                *verrou = None;
                None
            }
        }
    }

    /// Vrai tant que le resultat n'a pas ete releve.
    pub fn en_cours(&self) -> bool {
        self.recepteur.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }
}

// ---------------------------------------------------------------------------------------------
// Etape 7 : camera d'interface, ecran virtuel de la moitie droite, HUD natif en repli.
// ---------------------------------------------------------------------------------------------

/// Ordre de la camera d'interface du joueur 2 : apres la camera 3D du joueur 2 (-1, son HUD natif
/// et son ecran d'attente `bevy_ui`), la camera 3D du joueur 1 (0), la `GuiCamera` du joueur 1 (1) et
/// le voile de cinematique (2) ; 3 est pris par les fenetres secondaires. Unique sur la fenetre.
pub const ORDRE_CAMERA_INTERFACE_2: isize = 4;

/// La camera 2D de l'interface FrameXML du joueur 2 (moitie droite, couche `COUCHE_INTERFACE_2`).
/// Elle ne porte pas `quest3d_gui::GuiCamera` : les systemes du joueur 1 qui en attendent une seule
/// (`single_mut`) ne la voient pas.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct CameraInterfaceJoueur2;

/// La camera d'interface du joueur 2, inactive jusqu'a ce que son interface soit voulue. Comme la
/// `GuiCamera` du joueur 1 (`src/gui_bridge.rs`, `setup_gui_camera_system`) : sans effacement,
/// hauteur virtuelle fixe ; plus sa couche.
pub fn camera_d_interface_2() -> impl Bundle {
    (
        Camera2d,
        Camera { order: ORDRE_CAMERA_INTERFACE_2, clear_color: ClearColorConfig::None, is_active: false, ..default() },
        Projection::Orthographic(OrthographicProjection {
            scaling_mode: ScalingMode::FixedVertical { viewport_height: ui_scale::hauteur_virtuelle() },
            ..OrthographicProjection::default_2d()
        }),
        RenderLayers::layer(COUCHE_INTERFACE_2),
        CameraInterfaceJoueur2,
        Name::new("camera interface joueur 2"),
    )
}

/// Etat de l'interface FrameXML du joueur 2, pose par le binaire a chaque image.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct InterfaceJoueur2 {
    /// VM 2 chargee, pile du joueur 2 voulue et vue du joueur 2 en jeu (pas d'ecran d'attente).
    pub voulue: bool,
    /// Au moins une entite de son interface existe (premier passage du rendu fait).
    pub dessinee: bool,
    /// TSK-991 etape 9 : la vue du joueur 2 montre le jeu (pas d'ecran d'attente). Sa camera
    /// d'interface dessine alors aussi ses marques au-dessus des tetes (plaques, icones de role,
    /// `!`/`?`, fleches, bulles) et son curseur virtuel, meme si sa VM n'est pas chargee (HUD natif).
    pub vue_en_jeu: bool,
}

impl InterfaceJoueur2 {
    /// Le HUD natif du joueur 2 (etape 2) laisse la place a l'interface FrameXML quand elle est
    /// voulue et dessinee ; il reste le repli si la VM 2 n'est pas chargee (echec, memoire) ou si
    /// rien n'est dessine.
    pub fn remplace_le_hud_natif(&self) -> bool {
        self.voulue && self.dessinee
    }

    /// TSK-991 etape 9 : la camera d'interface 2 est active quand l'interface FrameXML est voulue ou
    /// que la vue montre le jeu (marques du joueur 2 et curseur virtuel), jamais sur l'ecran d'attente.
    pub fn camera_active(&self) -> bool {
        self.voulue || self.vue_en_jeu
    }
}

/// Le rectangle racine (`UIParent`) de l'interface du joueur 2 pour une vue de `taille` pixels :
/// l'espace virtuel au format de sa moitie (`ui_scale::ecran_virtuel`, echelle globale comprise,
/// 0,65 sous le preregleur de l'ecran partage).
pub fn ecran_de_la_vue_2(taille: Vec2) -> Rect {
    ui_scale::ecran_virtuel(taille.x, taille.y)
}

/// Faut-il refaire la mise en page de l'arene du joueur 2 (meme tolerance que
/// `ecran_large::suivre_le_format_system` pour le joueur 1) ?
pub fn ecran_a_refaire(actuel: Rect, voulu: Rect) -> bool {
    (actuel.w - voulu.w).abs() > 0.5 || (actuel.h - voulu.h).abs() > 0.5
}

/// La zone de la fenetre (pixels logiques) de la moitie droite, d'apres la fenetre.
pub fn zone_de_la_moitie_droite(window: &Window) -> ZoneDeLInterface {
    let taille = UVec2::new(window.physical_width(), window.physical_height());
    let (p, t) = crate::vues::viewport_de(1, taille);
    let f = if window.scale_factor() > 0.0 { window.scale_factor() } else { 1.0 };
    ZoneDeLInterface { origine: p.as_vec2() / f, taille: t.as_vec2() / f }
}

/// Place la camera d'interface 2 sur la moitie droite, l'active quand son interface est voulue, et
/// suit l'echelle de l'interface (hauteur virtuelle).
pub fn poser_la_camera_d_interface_2_system(
    etat: Res<InterfaceJoueur2>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut cameras: Query<(&mut Camera, &mut Projection), With<CameraInterfaceJoueur2>>,
) {
    let Ok(window) = windows.single() else { return };
    let taille = UVec2::new(window.physical_width(), window.physical_height());
    if taille.x == 0 || taille.y == 0 {
        return;
    }
    let (position, t) = crate::vues::viewport_de(1, taille);
    for (mut camera, mut projection) in &mut cameras {
        if camera.viewport.as_ref().is_none_or(|v| v.physical_position != position || v.physical_size != t) {
            camera.viewport = Some(bevy::camera::Viewport { physical_position: position, physical_size: t, ..default() });
        }
        if camera.is_active != etat.camera_active() {
            camera.is_active = etat.camera_active();
        }
        let hauteur = ui_scale::hauteur_virtuelle();
        if let Projection::Orthographic(o) = &mut *projection {
            if !matches!(o.scaling_mode, ScalingMode::FixedVertical { viewport_height } if viewport_height == hauteur) {
                o.scaling_mode = ScalingMode::FixedVertical { viewport_height: hauteur };
            }
        }
    }
}

/// Dans la pile du joueur 2 (`GuiState` en place = celui du joueur 2) : l'arene est mise en page sur
/// l'ecran virtuel de la moitie droite, a la premiere image et a chaque changement de fenetre ou
/// d'echelle. Les reexports des systemes de synchronisation (`ecran_virtuel` de la fenetre entiere)
/// donnent le meme ecran tant que le format est borne a celui d'une moitie (`FormatDuJoueur1`, pose
/// par le partage de la fenetre) ; ce systeme rattrape les ecarts (echelle 0,65 posee apres le
/// chargement de la VM 2, redimensionnement).
pub fn ecran_de_la_vue_2_system(windows: Query<&Window, With<PrimaryWindow>>, mut state: ResMut<GuiState>) {
    let Ok(window) = windows.single() else { return };
    let voulu = ecran_de_la_vue_2(zone_de_la_moitie_droite(window).taille);
    if state.arena.nodes.is_empty() || !ecran_a_refaire(state.screen, voulu) {
        return;
    }
    let arene = state.arena.clone();
    state.load(arene, voulu);
}

// ---------------------------------------------------------------------------------------------
// Etape 8 : curseur virtuel, clics sur l'interface, menu du jeu, portee des boutons.
// ---------------------------------------------------------------------------------------------

/// Le curseur virtuel de la manette du joueur 2 (clic du stick droit), en pixels logiques de la
/// fenetre, toujours dans sa moitie.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq)]
pub struct CurseurDuJoueur2 {
    pub actif: bool,
    pub position: Option<Vec2>,
}

impl CurseurDuJoueur2 {
    /// Point de depart : la position gardee si elle est dans la zone, sinon son centre.
    fn depart(&self, zone: ZoneDeLInterface) -> Vec2 {
        self.position.filter(|p| zone.contient(*p)).unwrap_or(zone.origine + zone.taille * 0.5)
    }

    /// Bascule le mode curseur ; a l'activation, le curseur part du centre de la moitie (ou de sa
    /// derniere position dans la moitie).
    pub fn basculer(&mut self, zone: ZoneDeLInterface) {
        self.actif = !self.actif;
        if self.actif {
            self.position = Some(self.depart(zone));
        }
    }

    /// Deplace le curseur au stick (y vers le haut : l'ecran descend), borne a la zone (bord droit
    /// et bas exclus, comme `ZoneDeLInterface::contient`).
    pub fn deplacer(&mut self, stick: Vec2, vitesse: f32, dt: f32, zone: ZoneDeLInterface) {
        if !self.actif {
            return;
        }
        let p = self.depart(zone) + Vec2::new(stick.x, -stick.y) * vitesse * dt;
        self.position = Some(borner_a_la_zone(p, zone));
    }

    /// Le point d'interface (unites, origine bas-gauche) sous le curseur, `None` hors mode curseur.
    pub fn point_d_interface(&self, zone: ZoneDeLInterface) -> Option<Vec2> {
        if !self.actif {
            return None;
        }
        self.position.and_then(|p| curseur_dans_la_zone(p, zone))
    }
}

/// Borne un point (pixels logiques) a la zone, bord droit et bas exclus.
pub fn borner_a_la_zone(p: Vec2, zone: ZoneDeLInterface) -> Vec2 {
    let fin = zone.origine + zone.taille - Vec2::splat(0.5);
    p.clamp(zone.origine, fin.max(zone.origine))
}

/// Position de scene (repere de la camera d'interface 2, origine au centre de l'ecran virtuel) d'un
/// point d'interface : meme conversion que `to_world` du rendu.
pub fn point_vers_scene(point: Vec2, ecran: Rect) -> Vec2 {
    Vec2::new(point.x - ecran.w * 0.5, point.y - ecran.h * 0.5)
}

/// Double de `quest3d_gui::input::gui_input_system` (`quest3d-gui/src/input.rs:420`) pour
/// l'interface du joueur 2, comme `super::joueur_1::entrees_du_joueur_1_system` pour le joueur 1 :
/// memes etapes avec les fonctions publiques de `quest3d-gui`, mais son etat d'entree
/// ([`EntreesInterface2`]), ses boutons (A et B de sa manette en mode curseur) et son point
/// (curseur virtuel ; `None` = hors mode curseur, traite comme un curseur hors de la fenetre). Les
/// evenements sont **rendus** au lieu d'etre ecrits dans `Messages<GuiInputEvent>` : le pont du
/// joueur 1 (`bridge_gui_input_system`) les enverrait a la VM 1. Pas de focus de saisie (le joueur 2
/// n'a pas de clavier, conception § 2.6).
pub fn entrees_de_l_interface_2(state: &mut GuiState, entrees: &mut EntreesInterface2, point: Option<Vec2>, maintenant: f32) -> Vec<GuiInputEvent> {
    let mut sortie = Vec::new();
    let EntreesInterface2 { etat, boutons } = entrees;
    purger_les_indices(&state.arena, etat);
    let Some(point) = point else {
        quitter_la_fenetre(state, etat, &mut sortie);
        return sortie;
    };
    let current = topmost_widget_at(state, point);
    if survoler(state, etat, current, &mut sortie) {
        state.dirty = true;
    }
    let souris = SourisDeLImage::lire(boutons, maintenant);
    let _focus = appuyer(state, etat, souris, current, point, &mut sortie);
    suivre_la_glissiere(state, etat, souris, point, &mut sortie);
    commencer_le_glisser(state, etat, souris, point, &mut sortie);
    if let Some((cadre, delta)) = deplacement_du_cadre(etat, souris, point) {
        deplacer_le_cadre(state, cadre, delta);
    }
    relacher(state, etat, souris, current, point, &mut sortie);
    sortie
}

/// Le choix du menu du jeu du joueur 2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChoixDuMenu2 {
    Reprendre,
    /// Bascule le curseur virtuel (cliquer dans son interface).
    Curseur,
    /// Ferme la session 2 : le joueur 1 reprend toute la fenetre.
    Quitter,
}

pub const CHOIX_DU_MENU_2: [ChoixDuMenu2; 3] = [ChoixDuMenu2::Reprendre, ChoixDuMenu2::Curseur, ChoixDuMenu2::Quitter];

impl ChoixDuMenu2 {
    pub fn libelle(self) -> &'static str {
        match self {
            ChoixDuMenu2::Reprendre => "Reprendre",
            ChoixDuMenu2::Curseur => "Curseur (cliquer dans l'interface)",
            ChoixDuMenu2::Quitter => "Quitter la partie a deux",
        }
    }
}

/// Les touches de la manette du joueur 2 lues par son menu (appuis de l'image).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TouchesDuMenu {
    pub start: bool,
    pub haut: bool,
    pub bas: bool,
    pub valider: bool,
    pub fermer: bool,
}

/// Le menu du jeu du joueur 2 (Start) : ouvert, il prend la manette (croix, A, B) ; Start ou B le
/// ferment.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct MenuDuJoueur2 {
    pub ouvert: bool,
    pub choix: usize,
}

impl MenuDuJoueur2 {
    /// Applique les touches de l'image ; rend le choix valide (le menu se ferme alors).
    pub fn appuyer(&mut self, t: TouchesDuMenu) -> Option<ChoixDuMenu2> {
        if !self.ouvert {
            if t.start {
                self.ouvert = true;
                self.choix = 0;
            }
            return None;
        }
        if t.start || t.fermer {
            self.ouvert = false;
            return None;
        }
        let n = CHOIX_DU_MENU_2.len();
        if t.haut {
            self.choix = (self.choix + n - 1) % n;
        }
        if t.bas {
            self.choix = (self.choix + 1) % n;
        }
        if t.valider {
            self.ouvert = false;
            return Some(CHOIX_DU_MENU_2[self.choix.min(n - 1)]);
        }
        None
    }
}

// ---------------------------------------------------------------------------------------------
// TSK-991 decision 21 (2026-12-03) : le menu du jeu FrameXML (`GameMenuFrame`) du joueur 2, a la
// place de son menu natif quand son interface FrameXML est affichee.
// ---------------------------------------------------------------------------------------------

/// Ce que devient un bouton de `GameMenuFrame` dans la VM 2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EtatDuBouton2 {
    /// Agit sur le joueur 2 seul.
    Actif,
    /// Visible mais grise, sans effet : il toucherait des reglages globaux lus par le joueur 1.
    Desactive,
    /// Deja masque par le FrameXML (bouton propre au Mac, classement) ; masque et desactive ici aussi.
    Masque,
}

/// Les boutons de `GameMenuFrame` (`Interface/FrameXML/GameMenuFrame.xml`, client 3.3.5a, dans
/// l'ordre du menu) et le choix fait pour le joueur 2, avec sa raison. Le menu 3.3.5a n'a pas de
/// bouton « Aide » (l'aide s'ouvre par le micro-bouton `HelpMicroButton` vers `HelpFrame`, absent
/// de la VM 2 : son clic ne fait rien).
pub const BOUTONS_DU_MENU_2: [(&str, EtatDuBouton2, &str); 10] = [
    ("GameMenuButtonOptions", EtatDuBouton2::Desactive, "Options video : reglages graphiques globaux (un seul rendu ; preregleur de l'ecran partage impose), lus par le joueur 1"),
    ("GameMenuButtonSoundOptions", EtatDuBouton2::Desactive, "Son : une seule sortie audio et ses volumes, reglee par le joueur 1"),
    ("GameMenuButtonUIOptions", EtatDuBouton2::Desactive, "Interface : variables (CVars) et reglages d'interface du client, ceux du joueur 1"),
    ("GameMenuButtonMacOptions", EtatDuBouton2::Masque, "Options Mac : reglages du client, deja masque hors Mac"),
    ("GameMenuButtonKeybindings", EtatDuBouton2::Desactive, "Raccourcis : le clavier est au joueur 1, le joueur 2 joue a la manette"),
    ("GameMenuButtonMacros", EtatDuBouton2::Desactive, "Macros : fichier des macros du compte (`macros-cache.txt`) ecrit par le client du joueur 1"),
    ("GameMenuButtonRatings", EtatDuBouton2::Masque, "Classement : deja masque par le FrameXML"),
    ("GameMenuButtonLogout", EtatDuBouton2::Actif, "Deconnexion : ferme la session 2 seulement (quitter la partie a deux) ; le joueur 1 reprend toute la fenetre"),
    ("GameMenuButtonQuit", EtatDuBouton2::Desactive, "Quitter le jeu : fermerait le client, donc la partie du joueur 1 ; utiliser Deconnexion"),
    ("GameMenuButtonContinue", EtatDuBouton2::Actif, "Reprendre : ferme le menu du joueur 2"),
];

/// Le script Lua execute dans la VM 2 apres le chargement de `GameMenuFrame` : boutons desactives
/// (et gardes desactives a chaque affichage : `GameMenuButtonQuit` se reactive dans son `OnShow`),
/// sans clic ; boutons masques ; `ShowUIPanel` / `HideUIPanel` de repli si `UIParent.lua` n'est pas
/// charge (le clic de « Reprendre » et de « Deconnexion » les appelle).
pub fn script_du_menu_2() -> String {
    let mut s = String::from(
        "if not ShowUIPanel then ShowUIPanel = function(f) if f and f.Show then f:Show() end end end\n\
         if not HideUIPanel then HideUIPanel = function(f) if f and f.Hide then f:Hide() end end end\n",
    );
    for (nom, etat, _) in BOUTONS_DU_MENU_2 {
        match etat {
            EtatDuBouton2::Actif => {}
            EtatDuBouton2::Desactive | EtatDuBouton2::Masque => {
                s.push_str(&format!(
                    "do local b = _G[\"{nom}\"] if b then b:Disable() b:SetScript(\"OnClick\", nil) b:SetScript(\"OnShow\", function(self) self:Disable() end){} end end\n",
                    if etat == EtatDuBouton2::Masque { " b:Hide()" } else { "" }
                ));
            }
        }
    }
    s
}

/// Ouvre le menu s'il est ferme, le ferme sinon (Start).
pub const SCRIPT_BASCULER_LE_MENU_2: &str = "if GameMenuFrame then if GameMenuFrame:IsShown() then HideUIPanel(GameMenuFrame) else ShowUIPanel(GameMenuFrame) end end";
/// Ferme le menu (B).
pub const SCRIPT_FERMER_LE_MENU_2: &str = "if GameMenuFrame and GameMenuFrame:IsShown() then HideUIPanel(GameMenuFrame) end";

/// Ce que la manette demande au menu FrameXML du joueur 2 a cette image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DemandeAuMenu2 {
    Basculer,
    Fermer,
}

/// Le menu FrameXML du joueur 2 : demande de la manette (appliquee dans sa pile), etat lu dans sa VM
/// a chaque passage de la pile, curseur virtuel pose par l'ouverture du menu.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct MenuFrameXmlDuJoueur2 {
    pub demande: Option<DemandeAuMenu2>,
    /// `GameMenuFrame:IsShown()` au dernier passage de la pile.
    pub ouvert: bool,
    /// Le curseur virtuel a ete active par l'ouverture du menu (il se retire a sa fermeture).
    pub curseur_du_menu: bool,
}

impl MenuFrameXmlDuJoueur2 {
    /// Start bascule le menu ; B le ferme s'il est ouvert (sinon B garde son role : cible, clic droit).
    /// Rend vrai si la manette est prise par le menu a cette image (l'avatar s'arrete).
    pub fn appuyer(&mut self, start: bool, retour: bool) -> bool {
        if start {
            self.demande = Some(DemandeAuMenu2::Basculer);
        } else if retour && self.ouvert {
            self.demande = Some(DemandeAuMenu2::Fermer);
        }
        self.ouvert || self.demande.is_some()
    }

    /// Le curseur suit le menu : active a son ouverture (s'il ne l'etait pas), retire a sa fermeture
    /// s'il avait ete active par lui. Rend le nouvel etat voulu du curseur, `None` sans changement.
    pub fn curseur_voulu(&mut self, curseur_actif: bool) -> Option<bool> {
        if self.ouvert && !curseur_actif {
            self.curseur_du_menu = true;
            return Some(true);
        }
        if !self.ouvert && self.curseur_du_menu {
            self.curseur_du_menu = false;
            return curseur_actif.then_some(false);
        }
        None
    }
}

/// D'ou se mesure la portee des boutons de barre (`sync_lua_action_bars_system` du binaire) : depuis
/// l'avatar du joueur dont le contexte est en place (`Contextes::actif`). Dans la pile du joueur 2,
/// son avatar seulement (jamais celui du joueur 1, absent ou non) ; ailleurs, l'avatar du joueur 1
/// (comportement d'avant).
pub fn origine_de_la_portee(joueur_actif: u8, avatar_1: Option<Vec3>, avatar_2: Option<Vec3>) -> Option<Vec3> {
    if joueur_actif == 1 {
        avatar_2
    } else {
        avatar_1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_pile_ne_tourne_qu_en_ecran_partage_avec_tout_pret() {
        assert!(pile_voulue(true, true, true, true));
        for i in 0..4 {
            let mut v = [true; 4];
            v[i] = false;
            assert!(!pile_voulue(v[0], v[1], v[2], v[3]), "condition {i} manquante");
        }
        assert!(chargement_voulu(true, true, true, false));
        assert!(!chargement_voulu(false, true, true, false), "a un joueur, rien n'est charge");
        assert!(!chargement_voulu(true, false, true, false));
        assert!(!chargement_voulu(true, true, true, true), "une seule fois");
    }

    #[test]
    fn le_chargement_hors_thread_rend_son_resultat_une_fois() {
        let c = ChargementHorsThread::lancer("essai", || std::thread::current().name().map(str::to_string));
        let debut = std::time::Instant::now();
        let r = loop {
            if let Some(r) = c.relever() {
                break r;
            }
            assert!(debut.elapsed().as_secs() < 10, "le fil ne rend rien");
            std::thread::sleep(std::time::Duration::from_millis(2));
        };
        assert_eq!(r.as_deref(), Some("essai"), "travail fait sur le fil nomme, pas sur celui du test");
        assert!(!c.en_cours());
        assert_eq!(c.relever(), None);
    }

    #[test]
    fn la_mesure_s_ecrit_au_journal() {
        let m = MesureDeLaVm2 { vide: 1 << 20, familles: vec![("PlayerFrame".into(), 3 << 20, None), ("Buffs".into(), 5 << 20, Some("absent".into()))], apres: 9 << 20, duree_ms: 120.0, interruptions: 0 };
        assert_eq!(m.surcout(), 8 << 20);
        let l = m.ligne_du_journal();
        assert!(l.contains("9.0 Mio") && l.contains("+8.0 Mio") && l.contains("PlayerFrame 3.0 Mio") && l.contains("Buffs 5.0 Mio (erreur : absent)"), "{l}");
        assert_eq!(FAMILLES_REDUITES.len(), 11);
    }
    const L: f32 = 1920.0;
    const H: f32 = 1080.0;

    fn zone_droite() -> ZoneDeLInterface {
        ZoneDeLInterface { origine: Vec2::new(960.0, 0.0), taille: Vec2::new(960.0, 1080.0) }
    }

    /// TSK-991 etape 8 (conception § 3) : le curseur virtuel du joueur 2 part du centre de sa moitie,
    /// reste borne a la moitie droite, et son point d'interface est celui de `curseur_dans_la_zone`
    /// rapporte a la moitie droite (centre de la moitie = centre de son interface ; coins).
    #[test]
    fn tsk991_8_le_curseur_virtuel_reste_dans_la_moitie_droite() {
        let _g = crate::interface::curseur::tests::GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        ui_scale::borner_le_format(Some(960.0 / H));
        let zone = zone_droite();
        let mut c = CurseurDuJoueur2::default();
        assert_eq!(c.point_d_interface(zone), None, "hors mode curseur : pas de point");
        c.deplacer(Vec2::X, 900.0, 1.0, zone);
        assert_eq!(c.position, None, "inactif : ne bouge pas");
        c.basculer(zone);
        assert_eq!(c.position, Some(Vec2::new(1440.0, 540.0)), "centre de la moitie droite");
        let ecran = ecran_de_la_vue_2(zone.taille);
        let centre = c.point_d_interface(zone).unwrap();
        assert!((centre - Vec2::new(ecran.w * 0.5, ecran.h * 0.5)).length() < 1e-2, "{centre} / {ecran:?}");
        // Le stick pousse a gauche tres loin : bute sur le bord de la moitie droite (pas dans celle du joueur 1).
        c.deplacer(Vec2::new(-1.0, 0.0), 900.0, 10.0, zone);
        assert_eq!(c.position.unwrap().x, 960.0);
        let bord = c.point_d_interface(zone).unwrap();
        assert!(bord.x.abs() < 1e-3, "bord gauche de sa moitie = x 0 de son interface : {bord}");
        // En haut a droite : coin haut-droit de son interface (y vers le haut).
        c.deplacer(Vec2::new(1.0, 1.0), 900.0, 10.0, zone);
        let p = c.position.unwrap();
        assert!(p.x < L && p.x > L - 1.0 && p.y == 0.0, "{p}");
        let coin = c.point_d_interface(zone).unwrap();
        assert!((coin.x - ecran.w).abs() < 1.0 && (coin.y - ecran.h).abs() < 1e-3, "{coin}");
        // Une fois borne, il est toujours dans la zone : un point d'interface existe.
        assert!(zone.contient(p));
        // Desactive puis reactive : il reprend sa place.
        c.basculer(zone);
        assert!(!c.actif && c.point_d_interface(zone).is_none());
        c.basculer(zone);
        assert_eq!(c.position, Some(p));
        // Conversion vers la scene de la camera d'interface 2 : centre de l'ecran = origine.
        assert_eq!(point_vers_scene(Vec2::new(ecran.w * 0.5, ecran.h * 0.5), ecran), Vec2::ZERO);
        ui_scale::borner_le_format(None);
    }

    /// TSK-991 etape 7 : l'ecran virtuel de la vue 2 est celui d'une moitie (format de la moitie,
    /// echelle globale comprise) ; il est le meme que celui de la fenetre entiere des que le format
    /// est borne a la moitie (reexports des systemes de synchronisation).
    #[test]
    fn tsk991_7_l_ecran_de_la_vue_2_est_celui_de_la_moitie() {
        let _g = crate::interface::curseur::tests::GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        ui_scale::borner_le_format(Some(960.0 / H));
        ui_scale::regler_l_echelle(0.65);
        let e = ecran_de_la_vue_2(Vec2::new(960.0, H));
        assert!((e.h - 768.0 / 0.65).abs() < 1e-2, "{e:?}");
        assert!((e.w - e.h * 960.0 / H).abs() < 1e-2, "format de la moitie : {e:?}");
        assert!(e.w >= 1024.0, "la barre d'action principale (1024 unites) tient dans la moitie : {e:?}");
        assert!(!ecran_a_refaire(e, ui_scale::ecran_virtuel(L, H)), "meme ecran que les reexports sur la fenetre");
        ui_scale::regler_l_echelle(1.0);
        assert!(ecran_a_refaire(e, ecran_de_la_vue_2(Vec2::new(960.0, H))), "l'echelle change : a refaire");
        ui_scale::borner_le_format(None);
        let w = {
            let mut w = Window::default();
            w.resolution.set(L, H);
            w.resolution.set_scale_factor_override(Some(1.0));
            w
        };
        assert_eq!(zone_de_la_moitie_droite(&w), zone_droite());
    }

    /// TSK-991 etape 7 : le HUD natif reste le repli tant que l'interface n'est pas voulue et dessinee.
    #[test]
    fn tsk991_7_le_hud_natif_reste_le_repli() {
        assert!(InterfaceJoueur2 { voulue: true, dessinee: true, vue_en_jeu: true }.remplace_le_hud_natif());
        assert!(!InterfaceJoueur2 { voulue: false, dessinee: true, vue_en_jeu: true }.remplace_le_hud_natif(), "VM 2 en echec ou ecran d'attente");
        assert!(!InterfaceJoueur2 { voulue: true, dessinee: false, vue_en_jeu: true }.remplace_le_hud_natif(), "rien de dessine encore");
        assert!(!InterfaceJoueur2::default().remplace_le_hud_natif());
    }

    /// TSK-991 etape 7 : la camera d'interface 2 prend la moitie droite, ne s'active que si son
    /// interface est voulue, et suit l'echelle.
    #[test]
    fn tsk991_7_la_camera_d_interface_2_est_a_droite() {
        let _g = crate::interface::curseur::tests::GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut app = App::new();
        app.init_resource::<InterfaceJoueur2>().add_systems(Update, poser_la_camera_d_interface_2_system);
        let mut w = Window::default();
        w.resolution.set(L, H);
        w.resolution.set_scale_factor_override(Some(1.0));
        app.world_mut().spawn((w, PrimaryWindow));
        let cam = app.world_mut().spawn(camera_d_interface_2()).id();
        app.update();
        let c = app.world().get::<Camera>(cam).unwrap();
        assert!(!c.is_active);
        let v = c.viewport.as_ref().unwrap();
        assert_eq!((v.physical_position, v.physical_size), (UVec2::new(960, 0), UVec2::new(960, 1080)));
        assert_eq!(c.order, ORDRE_CAMERA_INTERFACE_2);
        assert_eq!(app.world().get::<RenderLayers>(cam), Some(&RenderLayers::layer(COUCHE_INTERFACE_2)));
        assert!(app.world().get::<quest3d_gui::GuiCamera>(cam).is_none(), "pas une seconde GuiCamera");
        // TSK-991 etape 9 : la vue en jeu sans VM 2 (HUD natif) active la camera, pour les marques.
        app.world_mut().resource_mut::<InterfaceJoueur2>().vue_en_jeu = true;
        app.update();
        assert!(app.world().get::<Camera>(cam).unwrap().is_active, "marques du joueur 2 sous le HUD natif");
        app.world_mut().resource_mut::<InterfaceJoueur2>().vue_en_jeu = false;
        app.update();
        assert!(!app.world().get::<Camera>(cam).unwrap().is_active, "ecran d'attente : rien");
        app.world_mut().resource_mut::<InterfaceJoueur2>().voulue = true;
        ui_scale::regler_l_echelle(0.65);
        app.update();
        ui_scale::regler_l_echelle(1.0);
        assert!(app.world().get::<Camera>(cam).unwrap().is_active);
        let Some(Projection::Orthographic(o)) = app.world().get::<Projection>(cam) else { panic!() };
        assert!(matches!(o.scaling_mode, ScalingMode::FixedVertical { viewport_height } if (viewport_height - 768.0 / 0.65).abs() < 1e-3));
    }

    /// TSK-991 etape 8 : un clic du curseur virtuel (A) sur un bouton de l'interface du joueur 2 donne
    /// ses evenements, rendus (pas ecrits pour le pont du joueur 1) ; hors mode curseur, rien.
    #[test]
    fn tsk991_8_le_clic_du_curseur_virtuel_atteint_l_interface_2() {
        use quest3d_gui::widget::{FrameStrata, WidgetArena, WidgetKind, WidgetNode};
        let _g = crate::interface::curseur::tests::GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
        ui_scale::borner_le_format(Some(960.0 / H));
        let zone = zone_droite();
        let ecran = ecran_de_la_vue_2(zone.taille);
        let mut arena = WidgetArena::default();
        let mut n = WidgetNode::new("ActionButton1", Some(WidgetKind::CheckButton));
        n.strata = FrameStrata::Medium;
        let i = arena.push(n);
        let mut state = GuiState { arena, screen: ecran, ..Default::default() };
        state.rects.insert(i, Rect { x: ecran.w * 0.5 - 20.0, y: ecran.h * 0.5 - 20.0, w: 40.0, h: 40.0 });
        let mut entrees = EntreesInterface2::default();
        let mut c = CurseurDuJoueur2::default();
        assert_eq!(entrees_de_l_interface_2(&mut state, &mut entrees, c.point_d_interface(zone), 0.0).len(), 0);
        c.basculer(zone);
        let noms = |v: Vec<GuiInputEvent>| v.into_iter().map(|e| format!("{}@{}", e.script, e.widget_name)).collect::<Vec<_>>();
        entrees.boutons.press(MouseButton::Left);
        let a = noms(entrees_de_l_interface_2(&mut state, &mut entrees, c.point_d_interface(zone), 0.0));
        entrees.boutons.clear();
        entrees.boutons.release(MouseButton::Left);
        let b = noms(entrees_de_l_interface_2(&mut state, &mut entrees, c.point_d_interface(zone), 0.1));
        assert_eq!(a, ["OnEnter@ActionButton1", "OnMouseDown@ActionButton1"]);
        assert_eq!(b, ["OnMouseUp@ActionButton1", "OnClick@ActionButton1"]);
        // Le curseur quitte le mode : le survol quitte le bouton.
        c.basculer(zone);
        entrees.boutons.clear();
        assert_eq!(noms(entrees_de_l_interface_2(&mut state, &mut entrees, c.point_d_interface(zone), 0.2)), ["OnLeave@ActionButton1"]);
        ui_scale::borner_le_format(None);
    }

    /// TSK-991 etape 8 : menu du jeu du joueur 2 (Start), navigation a la croix, A valide, B ferme.
    #[test]
    fn tsk991_8_le_menu_du_joueur_2() {
        let mut m = MenuDuJoueur2::default();
        let t = |f: fn(&mut TouchesDuMenu)| {
            let mut t = TouchesDuMenu::default();
            f(&mut t);
            t
        };
        assert_eq!(m.appuyer(t(|t| t.valider = true)), None, "ferme : A ne fait rien");
        assert!(!m.ouvert);
        assert_eq!(m.appuyer(t(|t| t.start = true)), None);
        assert!(m.ouvert && m.choix == 0);
        m.appuyer(t(|t| t.haut = true));
        assert_eq!(m.choix, CHOIX_DU_MENU_2.len() - 1, "la croix tourne");
        m.appuyer(t(|t| t.bas = true));
        m.appuyer(t(|t| t.bas = true));
        assert_eq!(m.appuyer(t(|t| t.valider = true)), Some(ChoixDuMenu2::Curseur));
        assert!(!m.ouvert, "un choix ferme le menu");
        m.appuyer(t(|t| t.start = true));
        assert_eq!(m.appuyer(t(|t| t.fermer = true)), None);
        assert!(!m.ouvert, "B ferme");
        m.appuyer(t(|t| t.start = true));
        m.appuyer(t(|t| t.start = true));
        assert!(!m.ouvert, "Start ferme");
        assert_eq!(ChoixDuMenu2::Quitter.libelle(), "Quitter la partie a deux");
    }

    /// TSK-991 etape 8 : la portee des boutons se mesure depuis l'avatar du joueur dont le contexte
    /// est en place ; dans la pile du joueur 2, jamais depuis celui du joueur 1.
    #[test]
    fn tsk991_8_la_portee_se_mesure_depuis_l_avatar_du_joueur_actif() {
        let (a1, a2) = (Some(Vec3::X), Some(Vec3::Z));
        assert_eq!(origine_de_la_portee(0, a1, a2), a1, "joueur 1 : comme avant");
        assert_eq!(origine_de_la_portee(0, a1, None), a1);
        assert_eq!(origine_de_la_portee(1, a1, a2), a2);
        assert_eq!(origine_de_la_portee(1, a1, None), None, "avatar 2 absent : pas de repli sur le joueur 1");
    }

    /// TSK-991 decision 21 : chaque bouton de `GameMenuFrame` a un choix documente ; seuls Reprendre et
    /// Deconnexion agissent (sur le joueur 2) ; Quitter le jeu, options, raccourcis et macros sont
    /// desactives et le restent a chaque affichage ; le menu 3.3.5a n'a pas de bouton d'aide.
    #[test]
    fn tsk991_21_les_boutons_du_menu_2_sont_choisis_un_par_un() {
        let actifs: Vec<&str> = BOUTONS_DU_MENU_2.iter().filter(|(_, e, _)| *e == EtatDuBouton2::Actif).map(|(n, _, _)| *n).collect();
        assert_eq!(actifs, ["GameMenuButtonLogout", "GameMenuButtonContinue"]);
        for (nom, etat, raison) in BOUTONS_DU_MENU_2 {
            assert!(!raison.is_empty(), "{nom} : raison documentee");
            let script = script_du_menu_2();
            let ligne = script.lines().find(|l| l.contains(&format!("\"{nom}\"")));
            match etat {
                EtatDuBouton2::Actif => assert!(ligne.is_none(), "{nom} reste tel quel"),
                EtatDuBouton2::Desactive => {
                    let l = ligne.unwrap_or_default();
                    assert!(l.contains("b:Disable()") && l.contains("\"OnClick\", nil") && l.contains("self:Disable()") && !l.contains("b:Hide()"), "{nom} : {l}");
                }
                EtatDuBouton2::Masque => assert!(ligne.is_some_and(|l| l.contains("b:Hide()") && l.contains("b:Disable()")), "{nom}"),
            }
        }
        for bouton in ["GameMenuButtonQuit", "GameMenuButtonOptions", "GameMenuButtonSoundOptions", "GameMenuButtonUIOptions", "GameMenuButtonKeybindings", "GameMenuButtonMacros"] {
            assert!(BOUTONS_DU_MENU_2.iter().any(|(n, e, _)| *n == bouton && *e == EtatDuBouton2::Desactive), "{bouton}");
        }
        assert!(!BOUTONS_DU_MENU_2.iter().any(|(n, _, _)| n.contains("Help")), "pas de bouton d'aide dans GameMenuFrame 3.3.5a");
        assert!(FAMILLES_REDUITES.contains(&"GameMenu") && CADRES_REDUITS.contains(&"GameMenuFrame"));
        assert_eq!(RACINES_DU_MENU_2, ["GameMenuFrame"]);
    }

    /// TSK-991 decision 21 : Start bascule le menu FrameXML, B le ferme s'il est ouvert ; le curseur
    /// virtuel s'active a l'ouverture et se retire a la fermeture s'il avait ete pose par le menu.
    #[test]
    fn tsk991_21_start_bascule_le_menu_2_et_le_curseur_le_suit() {
        let mut m = MenuFrameXmlDuJoueur2::default();
        assert!(!m.appuyer(false, true), "menu ferme : B garde son role");
        assert_eq!(m.demande, None);
        assert!(m.appuyer(true, false), "Start prend la manette");
        assert_eq!(m.demande, Some(DemandeAuMenu2::Basculer));
        // La pile applique la demande et releve l'etat de la VM 2.
        m.demande = None;
        m.ouvert = true;
        assert_eq!(m.curseur_voulu(false), Some(true), "ouverture : curseur active");
        assert_eq!(m.curseur_voulu(true), None);
        assert!(m.appuyer(false, true));
        assert_eq!(m.demande, Some(DemandeAuMenu2::Fermer));
        m.demande = None;
        m.ouvert = false;
        assert_eq!(m.curseur_voulu(true), Some(false), "fermeture : curseur retire");
        assert_eq!(m.curseur_voulu(false), None);
        // Curseur deja actif avant le menu : il reste a la fermeture.
        let mut m = MenuFrameXmlDuJoueur2 { ouvert: true, ..Default::default() };
        assert_eq!(m.curseur_voulu(true), None);
        m.ouvert = false;
        assert_eq!(m.curseur_voulu(true), None);
    }
}
