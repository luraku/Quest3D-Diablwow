//! TSK-944 -- trajectoire imposee au joueur par le serveur : `SMSG_MONSTER_MOVE` adresse a son
//! propre GUID (vol en taxi, charge, descente de vehicule). L'avatar la parcourt a vitesse
//! constante, la camera le suit, le clavier ne compte plus (`ControleDuJoueur::en_trajectoire`), et
//! `CMSG_MOVE_SPLINE_DONE` part a l'arrivee, comme le client.
//!
//! Ce que le serveur envoie pour un vol en taxi (AzerothCore `FlightPathMovementGenerator`) : une
//! seule spline `Flying` sur tout le trajet, points bruts, vitesse de vol fixe ; la monture vient de
//! `UNIT_FIELD_MOUNTDISPLAYID` (`monture_serveur`).

use bevy::prelude::*;

use crate::camera_follow::{Avatar, M2_YAW_OFF};
use crate::net_shared::WorldConnection;
use crate::settings::ControleDuJoueur;
use crate::tiles::WorldOrigin;

#[derive(Resource, Default)]
pub struct TrajectoireImposee {
    /// Points de la scene restant a atteindre, dans l'ordre.
    points: Vec<Vec3>,
    /// Vitesse (unites de scene par seconde), deduite de la longueur et de la duree annoncee.
    vitesse: f32,
    duree_s: f32,
    /// Depart : pose de l'avatar au premier passage.
    depart: Option<Vec3>,
    compteur: u32,
}

impl TrajectoireImposee {
    /// Pose une nouvelle trajectoire (points de la scene, duree serveur).
    pub fn poser(&mut self, points: Vec<Vec3>, duration_ms: u32) {
        self.points = points;
        self.duree_s = (duration_ms as f32 / 1000.0).max(0.05);
        self.vitesse = 0.0;
        self.depart = None;
        self.compteur = self.compteur.wrapping_add(1);
    }

    pub fn active(&self) -> bool {
        !self.points.is_empty()
    }

    fn demarrer(&mut self, depuis: Vec3) {
        let mut longueur = 0.0;
        let mut prec = depuis;
        for p in &self.points {
            longueur += prec.distance(*p);
            prec = *p;
        }
        self.vitesse = (longueur / self.duree_s).max(0.01);
        self.depart = Some(depuis);
    }

    /// Avance de `dt` secondes depuis `position` ; rend la nouvelle position et la direction
    /// parcourue, ou `None` quand la trajectoire est finie (la derniere position est alors le but).
    fn avancer(&mut self, position: Vec3, dt: f32) -> (Vec3, Option<Vec3>) {
        let mut reste = self.vitesse * dt;
        let mut pos = position;
        let mut direction = None;
        while let Some(&but) = self.points.first() {
            let d = pos.distance(but);
            if d <= reste {
                reste -= d;
                pos = but;
                self.points.remove(0);
                if d > 1e-4 {
                    direction = Some((but - position).normalize());
                }
            } else {
                let dir = (but - pos) / d;
                pos += dir * reste;
                direction = Some(dir);
                break;
            }
        }
        (pos, direction)
    }
}

/// Chaque image : l'avatar avance sur la trajectoire ; a la fin, `CMSG_MOVE_SPLINE_DONE`.
pub fn suivre_la_trajectoire_imposee_system(
    time: Res<Time>,
    mut trajectoire: ResMut<TrajectoireImposee>,
    mut controle: ResMut<ControleDuJoueur>,
    origin: Option<Res<WorldOrigin>>,
    world_conn: Option<Res<WorldConnection>>,
    mut avatar: Query<&mut Transform, With<Avatar>>,
) {
    if !trajectoire.active() {
        if controle.en_trajectoire {
            controle.en_trajectoire = false;
        }
        return;
    }
    let Ok(mut avatar) = avatar.single_mut() else { return };
    controle.en_trajectoire = true;
    if trajectoire.depart.is_none() {
        trajectoire.demarrer(avatar.translation);
        info!("[trajectoire] depart : {} point(s), {:.1} u/s pendant {:.1} s", trajectoire.points.len(), trajectoire.vitesse, trajectoire.duree_s);
    }
    let (pos, direction) = trajectoire.avancer(avatar.translation, time.delta_secs());
    avatar.translation = pos;
    if let Some(d) = direction {
        if Vec2::new(d.x, d.z).length_squared() > 1e-6 {
            avatar.rotation = Quat::from_rotation_y((-d.x).atan2(-d.z) + M2_YAW_OFF);
        }
    }
    if trajectoire.active() {
        return;
    }
    controle.en_trajectoire = false;
    info!("[trajectoire] arrivee (compteur {})", trajectoire.compteur);
    let (Some(origin), Some(conn)) = (origin, world_conn) else { return };
    let (wx, wy) = crate::coords::to_world(pos.x, pos.z, origin.x, origin.y);
    let info = quest3d_net::world::movement::MovementInfo {
        x: wx,
        y: wy,
        z: pos.y,
        orientation: crate::net_movement::orientation_serveur(avatar.rotation, M2_YAW_OFF),
        ..Default::default()
    };
    if let Some(handle) = conn.handle.lock().ok().and_then(|g| g.as_ref().map(|h| h.commands_tx.clone())) {
        let _ = handle.send(quest3d_net::world::WorldCommand::SplineTerminee { info, compteur: trajectoire.compteur });
    }
}

/// TSK-1130 : `UnitOnTaxi("player")` suit la trajectoire imposee (vol en taxi).
/// Aussi `IsFlying` / `IsSwimming`, d'apres l'intention de mouvement envoyee au serveur.
pub fn publier_le_taxi_au_lua_system(
    controle: Option<Res<crate::settings::ControleDuJoueur>>,
    intention: Option<Res<crate::net_movement::IntentionDeMouvement>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
) {
    let taxi = controle.is_some_and(|c| c.en_trajectoire);
    let (vol, nage, chute) = intention.map(|i| (i.vol, i.nage, i.en_l_air && !i.vol)).unwrap_or_default();
    let Some(engine) = lua_runtime.as_ref().and_then(|r| r.0.try_read().ok()) else { return };
    let actuel = { let s = engine.state.read(); (s.sur_un_taxi, s.en_vol, s.a_la_nage, s.en_chute) };
    if actuel != (taxi, vol, nage, chute) {
        let mut s = engine.state.write();
        (s.sur_un_taxi, s.en_vol, s.a_la_nage, s.en_chute) = (taxi, vol, nage, chute);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_trajectoire_avance_a_vitesse_constante_et_se_termine() {
        let mut t = TrajectoireImposee::default();
        t.poser(vec![Vec3::new(10.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 10.0)], 2000);
        assert!(t.active());
        t.demarrer(Vec3::ZERO);
        assert!((t.vitesse - 10.0).abs() < 1e-3);
        let (p, d) = t.avancer(Vec3::ZERO, 0.5);
        assert_eq!(p, Vec3::new(5.0, 0.0, 0.0));
        assert_eq!(d, Some(Vec3::X));
        // Le coin est franchi dans la meme image.
        let (p, _) = t.avancer(p, 1.0);
        assert!((p - Vec3::new(10.0, 0.0, 5.0)).length() < 1e-4);
        let (p, _) = t.avancer(p, 5.0);
        assert_eq!(p, Vec3::new(10.0, 0.0, 10.0));
        assert!(!t.active());
    }
}
