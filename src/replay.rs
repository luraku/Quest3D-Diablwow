//! TSK-958 / TSK-985 -- relecture d'un journal de paquets (`--replay <fichier.q3p>` ou
//! `QUEST3D_REPLAY`). Le faux `WorldHandle` de `quest3d_net::world::replay::rejouer` remplace la
//! connexion ; les positions que le joueur avait envoyees (`WorldEvent::PositionRejouee`) replacent
//! l'avatar, la camera reste libre (`Tab` : orbite, premiere personne). Commandes : pause (Pause),
//! vitesse (Page haut / Page bas), +10 s (Fin), -10 s (Inser), recommencer (Debut) ; barre de
//! position avec marqueurs en haut de l'ecran. `QUEST3D_REPLAY_VITESSE` : vitesse initiale.

use std::sync::{Arc, Mutex};

use bevy::prelude::*;
use quest3d_net::world::replay::{CommandeReplay, EtatReplay};

use crate::camera_follow::{Avatar, M2_YAW_OFF};
use crate::keybindings::{action_just_pressed, Action, KeyBindings};
use crate::net_movement::{ServerLoginPos, WorldConnection};
use crate::tiles::WorldOrigin;

#[derive(Resource, Clone)]
pub struct ReplayDemande {
    pub fichier: std::path::PathBuf,
}

/// La relecture en cours : etat partage avec le fil et canal de commandes.
#[derive(Resource)]
pub struct ReplayEnCours {
    pub etat: Arc<Mutex<EtatReplay>>,
    pub commandes: std::sync::mpsc::Sender<CommandeReplay>,
}

const VITESSES: [f32; 7] = [0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 0.0];

/// Au demarrage : la relecture prend la place de la connexion.
pub fn demarrer_le_replay_system(mut commands: Commands, demande: Res<ReplayDemande>, world_conn: Res<WorldConnection>) {
    let vitesse = quest3d_plateforme::env::var("QUEST3D_REPLAY_VITESSE").ok().and_then(|v| v.parse::<f32>().ok()).unwrap_or(1.0).max(0.0);
    info!("[replay] relecture de {} (vitesse x{vitesse})", demande.fichier.display());
    let (handle, etat, commandes) = quest3d_net::world::replay::rejouer(demande.fichier.clone(), vitesse);
    if let Ok(mut h) = world_conn.handle.lock() {
        *h = Some(handle);
    }
    commands.insert_resource(ReplayEnCours { etat, commandes });
}

/// Replace l'avatar sur la derniere position rejouee (meme convention que `sync_login_position_system`).
pub fn appliquer_la_position_rejouee_system(
    mut login_pos: ResMut<ServerLoginPos>,
    origin: Res<WorldOrigin>,
    mut avatar: Query<&mut Transform, With<Avatar>>,
) {
    let Some((x, y, z, orientation)) = login_pos.rejouee.take() else { return };
    let Ok(mut t) = avatar.single_mut() else { return };
    t.translation = crate::coords::to_scene(x, y, z, origin.x, origin.y);
    t.rotation = Quat::from_rotation_y(orientation + M2_YAW_OFF);
}

/// TSK-985 : touches de relecture.
pub fn commandes_du_replay_system(
    replay: Option<Res<ReplayEnCours>>,
    keyboard: Res<ButtonInput<KeyCode>>,
    bindings: Option<Res<KeyBindings>>,
) {
    let (Some(replay), Some(b)) = (replay, bindings) else { return };
    let Ok(etat) = replay.etat.lock().map(|e| e.clone()) else { return };
    let appuyee = |a: Action| action_just_pressed(&b, &keyboard, a);
    let cran = VITESSES.iter().position(|v| (*v - etat.vitesse).abs() < 1e-3).unwrap_or(2);
    let commande = if appuyee(Action::ReplayPause) {
        Some(CommandeReplay::Pause(!etat.pause))
    } else if appuyee(Action::ReplayFaster) {
        Some(CommandeReplay::Vitesse(VITESSES[(cran + 1).min(VITESSES.len() - 1)]))
    } else if appuyee(Action::ReplaySlower) {
        Some(CommandeReplay::Vitesse(VITESSES[cran.saturating_sub(1)]))
    } else if appuyee(Action::ReplayForward) {
        Some(CommandeReplay::Sauter((etat.position_ms + 10_000).min(etat.duree_ms)))
    } else if appuyee(Action::ReplayBack) {
        Some(CommandeReplay::Sauter(etat.position_ms.saturating_sub(10_000)))
    } else if appuyee(Action::ReplayRestart) {
        Some(CommandeReplay::Sauter(0))
    } else {
        None
    };
    if let Some(c) = commande {
        info!("[replay] {c:?}");
        let _ = replay.commandes.send(c);
    }
}

#[derive(Component)]
pub struct BarreDeReplay;

/// Le texte de la barre : position, duree, vitesse, pause, et les marqueurs sur une ligne.
pub fn texte_de_la_barre(etat: &EtatReplay) -> String {
    let mmss = |ms: u32| format!("{:02}:{:02}", ms / 60_000, ms / 1000 % 60);
    let vitesse = if etat.vitesse == 0.0 { "max".to_string() } else { format!("x{}", etat.vitesse) };
    let largeur = 40usize;
    let pos = if etat.duree_ms == 0 { 0 } else { (etat.position_ms as usize * largeur / etat.duree_ms as usize).min(largeur) };
    let mut barre: Vec<char> = (0..=largeur).map(|i| if i < pos { '=' } else if i == pos { '|' } else { '-' }).collect();
    for (ms, _) in &etat.marqueurs {
        if etat.duree_ms > 0 {
            let i = (*ms as usize * largeur / etat.duree_ms as usize).min(largeur);
            if barre[i] != '|' {
                barre[i] = '*';
            }
        }
    }
    let etiquette = if etat.termine { " fin" } else if etat.pause { " pause" } else { "" };
    let prochain = etat.marqueurs.iter().find(|(ms, _)| *ms > etat.position_ms).map(|(ms, l)| format!("  prochain : {l} a {}", mmss(*ms))).unwrap_or_default();
    format!("REPLAY {} / {} {vitesse}{etiquette}  [{}]{prochain}", mmss(etat.position_ms), mmss(etat.duree_ms), barre.into_iter().collect::<String>())
}

pub fn barre_de_replay_system(mut commands: Commands, replay: Option<Res<ReplayEnCours>>, mut barre: Query<&mut Text, With<BarreDeReplay>>) {
    let Some(replay) = replay else { return };
    let Ok(etat) = replay.etat.lock().map(|e| e.clone()) else { return };
    let texte = texte_de_la_barre(&etat);
    match barre.iter_mut().next() {
        Some(mut t) => t.0 = texte,
        None => {
            commands.spawn((
                Text::new(texte),
                TextFont { font_size: bevy::text::FontSize::Px(16.0), ..default() },
                TextColor(Color::srgba(1.0, 0.9, 0.4, 0.9)),
                Node { position_type: PositionType::Absolute, top: Val::Px(4.0), left: Val::Percent(20.0), ..default() },
                GlobalZIndex(1001),
                BarreDeReplay,
            ));
        }
    }
}

pub struct ReplayPlugin {
    pub fichier: Option<std::path::PathBuf>,
}

impl Plugin for ReplayPlugin {
    fn build(&self, app: &mut App) {
        if let Some(fichier) = self.fichier.clone() {
            app.insert_resource(ReplayDemande { fichier }).add_systems(Startup, demarrer_le_replay_system);
        }
        app.add_systems(Update, (appliquer_la_position_rejouee_system.run_if(resource_exists::<WorldOrigin>), commandes_du_replay_system, barre_de_replay_system));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_barre_montre_position_vitesse_et_marqueurs() {
        let etat = EtatReplay { position_ms: 65_000, duree_ms: 130_000, pause: true, vitesse: 2.0, marqueurs: vec![(100_000, "combat".into())], termine: false };
        let t = texte_de_la_barre(&etat);
        assert!(t.starts_with("REPLAY 01:05 / 02:10 x2 pause"), "{t}");
        assert!(t.contains('*') && t.contains('|') && t.contains("prochain : combat a 01:40"), "{t}");
    }
}
