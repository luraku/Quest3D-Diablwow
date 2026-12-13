//! TSK-975 -- manette (Bevy `gilrs`) : stick gauche = deplacement, stick droit = camera (ou
//! curseur virtuel en mode interface, bascule par le clic du stick droit), gachettes comme
//! modificateurs pour deux fois six actions de barre, boutons de facade (A saut, B cible, X
//! interagir, Y sacs), Start menu, Select carte du monde, vibration quand le joueur perd de la
//! vie. Les actions passent par `keybindings::action_pressed` (ensembles `MANETTE_*`), donc
//! chaque systeme du jeu les voit comme des touches.

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use bevy::input::gamepad::{Gamepad, GamepadButton, GamepadRumbleIntensity, GamepadRumbleRequest};
use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use crate::keybindings::Action;

fn tenues() -> &'static Mutex<HashSet<Action>> {
    static T: OnceLock<Mutex<HashSet<Action>>> = OnceLock::new();
    T.get_or_init(|| Mutex::new(HashSet::new()))
}

fn declenchees() -> &'static Mutex<HashSet<Action>> {
    static D: OnceLock<Mutex<HashSet<Action>>> = OnceLock::new();
    D.get_or_init(|| Mutex::new(HashSet::new()))
}

pub fn manette_tient(action: Action) -> bool {
    tenues().lock().is_ok_and(|t| t.contains(&action))
}

pub fn manette_a_declenche(action: Action) -> bool {
    declenchees().lock().is_ok_and(|d| d.contains(&action))
}

/// TSK-1104 : une autre source que la manette (les commandes tactiles sous Android) pose les
/// actions tenues ; celles absentes de `precedentes` sont declenchees a cette image. Sans manette
/// branchee, `lire_la_manette_system` ne touche pas a ces ensembles.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn poser_les_actions(actions: HashSet<Action>, precedentes: &HashSet<Action>) {
    let nouvelles: HashSet<Action> = actions.difference(precedentes).copied().collect();
    if let (Ok(mut t), Ok(mut d)) = (tenues().lock(), declenchees().lock()) {
        *t = actions;
        *d = nouvelles;
    }
}

#[derive(Resource, Debug, Clone, PartialEq)]
pub struct Manette {
    pub active: bool,
    pub zone_morte: f32,
    /// Radians par seconde a plein stick.
    pub vitesse_camera: f32,
    pub vibration: bool,
    /// Pixels par seconde du curseur virtuel a plein stick.
    pub vitesse_curseur: f32,
}

impl Default for Manette {
    fn default() -> Self {
        Self { active: true, zone_morte: 0.2, vitesse_camera: 2.5, vibration: true, vitesse_curseur: 900.0 }
    }
}

/// Etat d'une image a l'autre.
#[derive(Resource, Default)]
pub struct EtatManette {
    pub mode_curseur: bool,
    pub precedentes: HashSet<Action>,
    pub clic_gauche: bool,
    pub clic_droit: bool,
    pub derniere_vie: Option<(u32, u32)>,
}

/// Rotation de camera demandee par le stick droit (radians a appliquer cette image).
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq)]
pub struct CameraManette(pub Vec2);

/// Les actions tenues selon les axes et boutons (pure, testable).
pub fn actions_de(stick_gauche: Vec2, zone_morte: f32, bouton: impl Fn(GamepadButton) -> bool, mode_curseur: bool) -> HashSet<Action> {
    let mut a = HashSet::new();
    if stick_gauche.y > zone_morte {
        a.insert(Action::MoveForward);
    }
    if stick_gauche.y < -zone_morte {
        a.insert(Action::MoveBackward);
    }
    if stick_gauche.x < -zone_morte {
        a.insert(Action::StrafeLeft);
    }
    if stick_gauche.x > zone_morte {
        a.insert(Action::StrafeRight);
    }
    let modificateur = bouton(GamepadButton::LeftTrigger2) || bouton(GamepadButton::LeftTrigger);
    // Dix emplacements : croix 1..4 (7..10 avec la gachette gauche), RB 5, RT 6.
    let barre = |n: u8| -> Action {
        match n {
            1 => Action::ActionBar1,
            2 => Action::ActionBar2,
            3 => Action::ActionBar3,
            4 => Action::ActionBar4,
            5 => Action::ActionBar5,
            6 => Action::ActionBar6,
            7 => Action::ActionBar7,
            8 => Action::ActionBar8,
            9 => Action::ActionBar9,
            _ => Action::ActionBar10,
        }
    };
    let decalage = if modificateur { 6 } else { 0 };
    for (b, n) in [(GamepadButton::DPadUp, 1), (GamepadButton::DPadRight, 2), (GamepadButton::DPadDown, 3), (GamepadButton::DPadLeft, 4)] {
        if bouton(b) {
            a.insert(barre(n + decalage));
        }
    }
    for (b, n) in [(GamepadButton::RightTrigger, 5), (GamepadButton::RightTrigger2, 6)] {
        if bouton(b) {
            a.insert(barre(n));
        }
    }
    if !mode_curseur {
        for (b, act) in [(GamepadButton::South, Action::Jump), (GamepadButton::East, Action::TargetNearestEnemy), (GamepadButton::West, Action::Interact), (GamepadButton::North, Action::ToggleInventory)] {
            if bouton(b) {
                a.insert(act);
            }
        }
    }
    if bouton(GamepadButton::Start) {
        a.insert(Action::ToggleMenu);
    }
    if bouton(GamepadButton::Select) {
        a.insert(Action::ToggleWorldMapPanel);
    }
    a
}

/// Chaque image : lit la premiere manette, pose les ensembles d'actions, la camera ou le curseur.
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn lire_la_manette_system(
    reglages: Res<Manette>,
    time: Res<Time<Real>>,
    manettes: Query<&Gamepad>,
    mut etat: ResMut<EtatManette>,
    mut camera: ResMut<CameraManette>,
    mut fenetres: Query<&mut Window, With<PrimaryWindow>>,
    mut souris: ResMut<ButtonInput<MouseButton>>,
    ecran_partage: Option<Res<crate::ecran_partage::EcranPartage>>,
    mut joueur_2: Option<ResMut<crate::ecran_partage::EntreesJoueur2>>,
    manette_2: Option<Res<crate::ecran_partage::ManetteDuJoueur2>>,
) {
    camera.0 = Vec2::ZERO;
    // TSK-991 : en ecran partage, la manette est au joueur 2 ; le joueur 1 garde clavier et souris.
    if ecran_partage.as_deref().is_some_and(|e| e.actif) {
        if let Some(j2) = joueur_2.as_deref_mut() {
            // TSK-991 etape 10 : la manette choisie au launcher (sinon la premiere), au joueur 2 meme si
            // la manette du joueur 1 (`quest3dGamepad`) n'est pas activee.
            let toutes: Vec<&Gamepad> = manettes.iter().collect();
            *j2 = match crate::ecran_partage::manette_du_joueur_2(&toutes, manette_2.and_then(|c| c.0)) {
                Some(m) => {
                    let zone = reglages.zone_morte;
                    let gauche = m.left_stick();
                    let droit = m.right_stick();
                    // TSK-991 etape 8 : gachette gauche tenue = seconde rangee de la barre, cible precedente.
                    let modificateur = m.pressed(GamepadButton::LeftTrigger2) || m.pressed(GamepadButton::LeftTrigger);
                    let b = m.just_pressed(GamepadButton::East);
                    crate::ecran_partage::EntreesJoueur2 {
                        stick_gauche: if gauche.length() < zone { Vec2::ZERO } else { gauche },
                        stick_droit: if droit.length() < zone { Vec2::ZERO } else { droit },
                        saut: m.just_pressed(GamepadButton::South),
                        attaque: m.just_pressed(GamepadButton::West),
                        menu: m.just_pressed(GamepadButton::Start),
                        retour: b,
                        emplacements: quest3d_multi::entrees::masque_des_emplacements(|bouton| m.just_pressed(bouton), modificateur),
                        cible: match (b, modificateur) {
                            (false, _) => 0,
                            (true, false) => 1,
                            (true, true) => -1,
                        },
                        bascule_curseur: m.just_pressed(GamepadButton::RightThumb),
                        a_tenu: m.pressed(GamepadButton::South),
                        b_tenu: m.pressed(GamepadButton::East),
                        croix_haut: m.just_pressed(GamepadButton::DPadUp),
                        croix_bas: m.just_pressed(GamepadButton::DPadDown),
                        interagir: m.just_pressed(GamepadButton::North),
                    }
                }
                None => Default::default(),
            };
        }
        if !etat.precedentes.is_empty() {
            etat.precedentes.clear();
            if let (Ok(mut t), Ok(mut d)) = (tenues().lock(), declenchees().lock()) {
                t.clear();
                d.clear();
            }
        }
        return;
    }
    let Some(m) = manettes.iter().next().filter(|_| reglages.active) else {
        if !etat.precedentes.is_empty() {
            etat.precedentes.clear();
            if let (Ok(mut t), Ok(mut d)) = (tenues().lock(), declenchees().lock()) {
                t.clear();
                d.clear();
            }
        }
        return;
    };
    if m.just_pressed(GamepadButton::RightThumb) {
        etat.mode_curseur = !etat.mode_curseur;
        info!("[manette] mode {}", if etat.mode_curseur { "curseur" } else { "jeu" });
    }
    let zone = reglages.zone_morte;
    let gauche = m.left_stick();
    let gauche = if gauche.length() < zone { Vec2::ZERO } else { gauche };
    let actions = actions_de(gauche, zone, |b| m.pressed(b), etat.mode_curseur);
    let nouvelles: HashSet<Action> = actions.difference(&etat.precedentes).copied().collect();
    if let (Ok(mut t), Ok(mut d)) = (tenues().lock(), declenchees().lock()) {
        *t = actions.clone();
        *d = nouvelles;
    }
    etat.precedentes = actions;
    let droit = m.right_stick();
    let droit = if droit.length() < zone { Vec2::ZERO } else { droit };
    if etat.mode_curseur {
        if let Ok(mut w) = fenetres.single_mut() {
            if droit != Vec2::ZERO {
                let (largeur, hauteur) = (w.width(), w.height());
                let depart = w.cursor_position().unwrap_or_else(|| Vec2::new(largeur * 0.5, hauteur * 0.5));
                let pos = depart + Vec2::new(droit.x, -droit.y) * reglages.vitesse_curseur * time.delta_secs();
                w.set_cursor_position(Some(pos.clamp(Vec2::ZERO, Vec2::new(largeur - 1.0, hauteur - 1.0))));
            }
        }
        let e = &mut *etat;
        for (presse, bouton_souris, tenu) in [(m.pressed(GamepadButton::South), MouseButton::Left, &mut e.clic_gauche), (m.pressed(GamepadButton::East), MouseButton::Right, &mut e.clic_droit)] {
            if presse && !*tenu {
                souris.press(bouton_souris);
            } else if !presse && *tenu {
                souris.release(bouton_souris);
            }
            *tenu = presse;
        }
    } else {
        if etat.clic_gauche {
            souris.release(MouseButton::Left);
            etat.clic_gauche = false;
        }
        if etat.clic_droit {
            souris.release(MouseButton::Right);
            etat.clic_droit = false;
        }
        camera.0 = Vec2::new(-droit.x, -droit.y) * reglages.vitesse_camera * time.delta_secs();
    }
}

/// Force (0,2 a 1) et duree (ms) de la vibration pour une vie passee de `avant` a `apres`
/// (`(vie, max)`) ; `None` sans perte notable (moins de 1 %) ou si le maximum a change.
pub fn vibration_pour(avant: (u32, u32), apres: (u32, u32)) -> Option<(f32, u64)> {
    let ((avant_vie, avant_max), (vie, max)) = (avant, apres);
    if avant_max != max || vie >= avant_vie || max == 0 {
        return None;
    }
    let perte = (avant_vie - vie) as f32 / max as f32;
    if perte < 0.01 {
        return None;
    }
    Some(((perte * 4.0).clamp(0.2, 1.0), 120 + (perte * 600.0) as u64))
}

/// Vibration quand la vie du joueur baisse (force proportionnelle a la perte). TSK-991 : en ecran
/// partage, la manette est au joueur 2 : les degats du joueur 1 ne la font plus vibrer.
pub fn vibration_system(
    reglages: Res<Manette>,
    mut etat: ResMut<EtatManette>,
    manettes: Query<Entity, With<Gamepad>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    ecran_partage: Option<Res<crate::ecran_partage::EcranPartage>>,
    mut demandes: MessageWriter<GamepadRumbleRequest>,
) {
    let Some(rt) = lua_runtime.as_ref() else { return };
    let Ok(engine) = rt.0.read() else { return };
    let (vie, max) = {
        let st = engine.state.read();
        (st.player.health, st.player.max_health)
    };
    let avant = etat.derniere_vie.replace((vie, max));
    if !reglages.vibration || !reglages.active {
        return;
    }
    let Some((force, duree)) = avant.and_then(|a| vibration_pour(a, (vie, max))) else { return };
    let partage = ecran_partage.is_some_and(|e| e.actif);
    let toutes: Vec<Entity> = manettes.iter().collect();
    for e in crate::ecran_partage::manettes_a_faire_vibrer(partage, 0, &toutes) {
        demandes.write(GamepadRumbleRequest::Add { duration: quest3d_plateforme::time::Duration::from_millis(duree), intensity: GamepadRumbleIntensity { strong_motor: force, weak_motor: force * 0.5 }, gamepad: e });
    }
}

pub struct ManettePlugin;

impl Plugin for ManettePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Manette>()
            .init_resource::<EtatManette>()
            .init_resource::<CameraManette>()
            .init_resource::<crate::ecran_partage::EcranPartage>()
            .init_resource::<crate::ecran_partage::EntreesJoueur2>()
            .init_resource::<crate::ecran_partage::EtatJoueur2>()
            .add_systems(PreUpdate, lire_la_manette_system.after(bevy::input::InputSystems))
            .add_systems(Update, vibration_system);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn correspondance_des_boutons() {
        let aucun = |_: GamepadButton| false;
        let a = actions_de(Vec2::new(0.0, 0.9), 0.2, aucun, false);
        assert!(a.contains(&Action::MoveForward) && !a.contains(&Action::MoveBackward));
        let a = actions_de(Vec2::new(-0.5, -0.5), 0.2, aucun, false);
        assert!(a.contains(&Action::StrafeLeft) && a.contains(&Action::MoveBackward));
        // Croix haut seule : sort 1 ; avec la gachette gauche : sort 7.
        let a = actions_de(Vec2::ZERO, 0.2, |b| b == GamepadButton::DPadUp, false);
        assert!(a.contains(&Action::ActionBar1) && !a.contains(&Action::ActionBar7));
        let a = actions_de(Vec2::ZERO, 0.2, |b| matches!(b, GamepadButton::DPadUp | GamepadButton::LeftTrigger2), false);
        assert!(a.contains(&Action::ActionBar7) && !a.contains(&Action::ActionBar1));
        // A saute en jeu, pas en mode curseur (ou il clique).
        assert!(actions_de(Vec2::ZERO, 0.2, |b| b == GamepadButton::South, false).contains(&Action::Jump));
        assert!(!actions_de(Vec2::ZERO, 0.2, |b| b == GamepadButton::South, true).contains(&Action::Jump));
        assert!(actions_de(Vec2::ZERO, 0.2, |b| b == GamepadButton::Start, true).contains(&Action::ToggleMenu));
    }
}
