//! TSK-941 -- vehicules cote client : tables `Vehicle.dbc` / `VehicleSeat.dbc` /
//! `VehicleUIIndicator.dbc` / `VehicleUIIndSeat.dbc`, et l'avatar qui suit son vehicule.
//!
//! Le serveur deplace le passager par une spline locale au vehicule (`SMSG_MONSTER_MOVE_TRANSPORT`
//! pour le GUID du joueur) : `net_entities` la range dans `AvatarSurVehicule`, et
//! `suivre_le_vehicule_system` recompose chaque image la pose de l'avatar depuis celle du vehicule.
//! A la descente, la spline de sortie (`SMSG_MONSTER_MOVE`) donne la pose imposee du joueur.

use std::collections::HashMap;

use bevy::prelude::*;
use quest3d_lua::state::SiegeDeVehicule;

use crate::camera_follow::{Avatar, M2_YAW_OFF};
use crate::net_entities::{MovementInterpolation, RemoteEntity, TrackedEntities};
use quest3d_formats::dbc::DbcTable;
use quest3d_mpq::MpqSet;

/// `Vehicle.dbc` (40 colonnes en 3.3.5a : id, drapeaux, vitesses, sieges 6 a 13, ..., indicateur
/// d'interface en 36) et `VehicleSeat.dbc` (58 colonnes : id, drapeaux A en 1, drapeaux B en 45).
#[derive(Resource, Default, Clone)]
pub struct TablesDeVehicules {
    /// id de vehicule -> (sieges, indicateur d'interface).
    pub vehicules: HashMap<u32, (Vec<u32>, u32)>,
    /// id de siege -> (drapeaux A, drapeaux B).
    pub sieges: HashMap<u32, (u32, u32)>,
    /// id d'indicateur -> texture de fond.
    pub indicateurs: HashMap<u32, String>,
    /// id d'indicateur -> (siege virtuel, x, y).
    pub sieges_d_indicateur: HashMap<u32, Vec<(u32, f32, f32)>>,
}

impl TablesDeVehicules {
    pub fn load(mpq: &MpqSet) -> Self {
        let lire = |chemin: &str| -> Option<DbcTable> {
            let octets = mpq.read(chemin)?;
            DbcTable::parse(&octets).ok()
        };
        let mut tables = Self::default();
        match lire(r"DBFilesClient\Vehicle.dbc") {
            Some(t) if t.field_count == 40 => {
                for r in (0..t.record_count).filter_map(|i| t.get_row_by_index(i)) {
                    let sieges: Vec<u32> = (6..14).map(|c| r.get_u32(c)).filter(|s| *s != 0).collect();
                    tables.vehicules.insert(r.get_u32(0), (sieges, r.get_u32(36)));
                }
            }
            Some(t) => warn!("[vehicules] Vehicle.dbc : {} colonnes, disposition inconnue", t.field_count),
            None => warn!("[vehicules] Vehicle.dbc introuvable"),
        }
        match lire(r"DBFilesClient\VehicleSeat.dbc") {
            Some(t) if t.field_count >= 46 => {
                for r in (0..t.record_count).filter_map(|i| t.get_row_by_index(i)) {
                    tables.sieges.insert(r.get_u32(0), (r.get_u32(1), r.get_u32(45)));
                }
            }
            Some(t) => warn!("[vehicules] VehicleSeat.dbc : {} colonnes, disposition inconnue", t.field_count),
            None => warn!("[vehicules] VehicleSeat.dbc introuvable"),
        }
        if let Some(t) = lire(r"DBFilesClient\VehicleUIIndicator.dbc") {
            for r in (0..t.record_count).filter_map(|i| t.get_row_by_index(i)) {
                tables.indicateurs.insert(r.get_u32(0), r.get_string(1).to_string());
            }
        }
        if let Some(t) = lire(r"DBFilesClient\VehicleUIIndSeat.dbc") {
            for r in (0..t.record_count).filter_map(|i| t.get_row_by_index(i)) {
                tables.sieges_d_indicateur.entry(r.get_u32(1)).or_default().push((r.get_u32(2), r.get_f32(3), r.get_f32(4)));
            }
        }
        info!("[vehicules] {} vehicules, {} sieges, {} indicateurs", tables.vehicules.len(), tables.sieges.len(), tables.indicateurs.len());
        tables
    }

    /// Les sieges d'un vehicule et son indicateur, pour l'etat Lua.
    #[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
    pub fn sieges_de(&self, id: u32) -> (Vec<SiegeDeVehicule>, (u32, String, Vec<(u32, f32, f32)>)) {
        let Some((sieges, indicateur)) = self.vehicules.get(&id) else { return (Vec::new(), (0, String::new(), Vec::new())) };
        let sieges = sieges
            .iter()
            .map(|s| {
                let (a, b) = self.sieges.get(s).copied().unwrap_or((0, 0));
                SiegeDeVehicule { id: *s, drapeaux: a, drapeaux_b: b, passager: 0 }
            })
            .collect();
        let texture = self.indicateurs.get(indicateur).cloned().unwrap_or_default();
        let positions = self.sieges_d_indicateur.get(indicateur).cloned().unwrap_or_default();
        (sieges, (*indicateur, texture, positions))
    }
}

/// L'avatar est passager : vehicule (GUID), pose locale serveur (x, y, z) et orientation locale.
#[derive(Resource, Default, Clone, Copy)]
pub struct AvatarSurVehicule(pub Option<(u64, Vec3, f32)>);

/// Chaque image : l'avatar passager suit son vehicule.
pub fn suivre_le_vehicule_system(
    sur_vehicule: Res<AvatarSurVehicule>,
    tracked: Res<TrackedEntities>,
    vehicules: Query<&Transform, (With<RemoteEntity>, Without<Avatar>)>,
    mut avatar: Query<&mut Transform, With<Avatar>>,
) {
    let Ok(mut avatar) = avatar.single_mut() else { return };
    let Some((vehicule, local, orientation)) = sur_vehicule.0 else { return };
    let Some(entity) = tracked.0.get(&vehicule) else { return };
    let Ok(pose) = vehicules.get(*entity) else { return };
    // Decalage local serveur (x, y, z) -> axes de la scene (`to_scene` sans origine), tourne par le vehicule.
    let decalage = Vec3::new(-local.y, local.z, -local.x);
    avatar.translation = pose.translation + pose.rotation * decalage;
    avatar.rotation = pose.rotation * Quat::from_rotation_y(orientation);
}

/// Vitesse de rotation d'un vehicule pilote (rad/s), celle du personnage dans le client.
const VITESSE_DE_ROTATION: f32 = std::f32::consts::PI;

/// TSK-943 -- le joueur pilote (`ControleDuJoueur::pilote`) : avant / arriere deplacent le
/// vehicule dans son axe, gauche / droite le font tourner, il reste colle au sol. La vitesse est
/// celle que le serveur annonce pour le vehicule (`VitessesDesUnites`). `send_movement_system`
/// envoie ensuite sa pose sous son GUID, et l'avatar passager le suit (`suivre_le_vehicule_system`).
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn piloter_le_vehicule_system(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Res<crate::keybindings::KeyBindings>,
    controle: Res<crate::settings::ControleDuJoueur>,
    tracked: Res<TrackedEntities>,
    vitesses: Option<Res<crate::settings::VitessesDesUnites>>,
    spatial_query: avian3d::prelude::SpatialQuery,
    mut intention: Option<ResMut<crate::net_movement::IntentionDeMouvement>>,
    mut vehicules: Query<(&mut Transform, Has<MovementInterpolation>), (With<RemoteEntity>, Without<Avatar>)>,
    mut commands: Commands,
) {
    let Some(vehicule) = controle.pilote() else { return };
    let Some(&entity) = tracked.0.get(&vehicule) else { return };
    let Ok((mut pose, interpole)) = vehicules.get_mut(entity) else { return };
    if interpole {
        // Le serveur ne deplace plus ce vehicule : c'est le joueur.
        commands.entity(entity).remove::<MovementInterpolation>();
    }
    use crate::keybindings::{action_pressed, Action};
    let a = |action| action_pressed(&bindings, &keys, action);
    let (avant, arriere, gauche, droite) = (a(Action::MoveForward), a(Action::MoveBackward), a(Action::StrafeLeft), a(Action::StrafeRight));
    let dt = time.delta_secs();
    let mut orientation = crate::net_movement::orientation_serveur(pose.rotation, M2_YAW_OFF);
    if gauche != droite {
        orientation += if gauche { VITESSE_DE_ROTATION } else { -VITESSE_DE_ROTATION } * dt;
        orientation = orientation.rem_euclid(std::f32::consts::TAU);
        pose.rotation = Quat::from_rotation_y(orientation + M2_YAW_OFF);
    }
    let vitesse = vitesses
        .as_ref()
        .and_then(|v| v.vitesse(vehicule, quest3d_net::world::speed_change::TypeVitesse::Course))
        .unwrap_or(7.0);
    // Vecteur monde (cos o, sin o) -> scene (-sin o, 0, -cos o).
    let devant = Vec3::new(-orientation.sin(), 0.0, -orientation.cos());
    let sens = if avant && !arriere { 1.0 } else if arriere && !avant { -0.5 } else { 0.0 };
    let deplacement = devant * vitesse * sens * dt;
    if sens != 0.0 {
        pose.translation += deplacement;
        // Au sol : premiere surface praticable sous le vehicule.
        let origine = pose.translation + Vec3::Y * 4.0;
        let touches = spatial_query.ray_hits(origine, Dir3::NEG_Y, 12.0, 8, true, &avian3d::prelude::SpatialQueryFilter::default());
        if let Some(h) = touches.iter().filter(|h| h.normal.y >= 0.5).min_by(|a, b| a.distance.total_cmp(&b.distance)) {
            pose.translation.y = origine.y - h.distance;
        }
    }
    if let Some(ref mut i) = intention {
        **i = crate::net_movement::IntentionDeMouvement {
            avant: avant && !arriere,
            arriere: arriere && !avant,
            vitesse_xy: if sens != 0.0 { vitesse * sens.abs() } else { 0.0 },
            ..Default::default()
        };
    }
}
