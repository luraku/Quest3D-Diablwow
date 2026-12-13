//! TSK-941 -- vehicules (3.3.5a) : ce que le serveur dit au passager et ce que le passager demande.
//!
//! Formats d'apres AzerothCore (`Unit::_EnterVehicle`, `Vehicle::AddPassenger`, `VehicleHandler.cpp`).
//! Le deplacement du passager lui-meme arrive par `SMSG_MONSTER_MOVE_TRANSPORT` (spline locale au
//! vehicule) et le controle par `SMSG_CLIENT_CONTROL_UPDATE` : ils sont deja decodes ailleurs.

use crate::packet::Packet;
use crate::world::movement::{write_movement_info, MovementInfo};
use crate::world::opcodes;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EvenementVehicule {
    /// `SMSG_PLAYER_VEHICLE_DATA` : le joueur est passager de `vehicule` (`Vehicle.dbc` `id`) ;
    /// `id` 0 quand il en descend.
    Donnees { vehicule: u64, id: u32 },
    /// `SMSG_ON_CANCEL_EXPECTED_RIDE_VEHICLE_AURA` : l'aura de montee attendue est annulee.
    AuraAnnulee,
    /// TSK-943 : pose par l'hote, pas par le reseau -- le serveur a donne (ou repris) au joueur le
    /// controle du vehicule (`SMSG_CLIENT_CONTROL_UPDATE` pour le GUID du vehicule).
    Pilote(bool),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OrdreVehicule {
    /// `CMSG_REQUEST_VEHICLE_EXIT` (passager) ou, pour le pilote (`Some(vehicule)`),
    /// `CMSG_DISMISS_CONTROLLED_VEHICLE` avec le dernier mouvement envoye (TSK-943).
    Sortir { pilote: Option<u64> },
    SiegePrecedent,
    SiegeSuivant,
    /// `CMSG_REQUEST_VEHICLE_SWITCH_SEAT` : vehicule packe, siege (0 a 7) ; pour le pilote,
    /// `CMSG_CHANGE_SEATS_ON_CONTROLLED_VEHICLE` (vehicule packe, mouvement, accessoire packe, siege).
    ChangerDeSiege { vehicule: u64, siege: i8, pilote: bool },
    /// `CMSG_PLAYER_VEHICLE_ENTER` : monter dans le vehicule d'un autre joueur.
    Monter(u64),
    /// `CMSG_CONTROLLER_EJECT_PASSENGER`.
    Ejecter(u64),
}

pub fn parse_vehicule(opcode: u16, mut p: Packet) -> Option<EvenementVehicule> {
    match opcode {
        opcodes::SMSG_PLAYER_VEHICLE_DATA => {
            if !p.has_full_packed_guid() {
                return None;
            }
            let vehicule = p.read_packed_guid();
            if !p.has_remaining(4) {
                return None;
            }
            Some(EvenementVehicule::Donnees { vehicule, id: p.read_u32() })
        }
        opcodes::SMSG_ON_CANCEL_EXPECTED_RIDE_VEHICLE_AURA => Some(EvenementVehicule::AuraAnnulee),
        _ => None,
    }
}

/// `mouvement` : le dernier `MovementInfo` envoye (celui du vehicule quand le joueur le pilote),
/// que les ordres du pilote repetent (`HandleDismissControlledVehicle`,
/// `HandleChangeSeatsOnControlledVehicle` lisent GUID packe puis mouvement).
pub fn construire_ordre_vehicule(ordre: &OrdreVehicule, mouvement: &MovementInfo) -> Packet {
    match ordre {
        OrdreVehicule::Sortir { pilote: None } => Packet::new(opcodes::CMSG_REQUEST_VEHICLE_EXIT),
        OrdreVehicule::Sortir { pilote: Some(vehicule) } => {
            let mut p = Packet::new(opcodes::CMSG_DISMISS_CONTROLLED_VEHICLE);
            p.write_packed_guid(*vehicule);
            write_movement_info(&mut p, *mouvement);
            p
        }
        OrdreVehicule::SiegePrecedent => Packet::new(opcodes::CMSG_REQUEST_VEHICLE_PREV_SEAT),
        OrdreVehicule::SiegeSuivant => Packet::new(opcodes::CMSG_REQUEST_VEHICLE_NEXT_SEAT),
        OrdreVehicule::ChangerDeSiege { vehicule, siege, pilote: false } => {
            let mut p = Packet::new(opcodes::CMSG_REQUEST_VEHICLE_SWITCH_SEAT);
            p.write_packed_guid(*vehicule);
            p.write_u8(*siege as u8);
            p
        }
        OrdreVehicule::ChangerDeSiege { vehicule, siege, pilote: true } => {
            let mut p = Packet::new(opcodes::CMSG_CHANGE_SEATS_ON_CONTROLLED_VEHICLE);
            p.write_packed_guid(*vehicule);
            write_movement_info(&mut p, *mouvement);
            p.write_packed_guid(*vehicule);
            p.write_u8(*siege as u8);
            p
        }
        OrdreVehicule::Monter(guid) => {
            let mut p = Packet::new(opcodes::CMSG_PLAYER_VEHICLE_ENTER);
            p.write_u64(*guid);
            p
        }
        OrdreVehicule::Ejecter(guid) => {
            let mut p = Packet::new(opcodes::CMSG_CONTROLLER_EJECT_PASSENGER);
            p.write_u64(*guid);
            p
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn donnees_de_vehicule_et_ordres() {
        let mut p = Packet::new(opcodes::SMSG_PLAYER_VEHICLE_DATA);
        p.write_packed_guid(0xF130_0000_0000_0042);
        p.write_u32(321);
        assert_eq!(parse_vehicule(opcodes::SMSG_PLAYER_VEHICLE_DATA, p), Some(EvenementVehicule::Donnees { vehicule: 0xF130_0000_0000_0042, id: 321 }));
        let m = MovementInfo::default();
        let p = construire_ordre_vehicule(&OrdreVehicule::ChangerDeSiege { vehicule: 0x42, siege: 2, pilote: false }, &m);
        assert_eq!(p.opcode, opcodes::CMSG_REQUEST_VEHICLE_SWITCH_SEAT);
        assert_eq!(p.data, vec![0x01, 0x42, 0x02]);
        assert_eq!(construire_ordre_vehicule(&OrdreVehicule::Sortir { pilote: None }, &m).opcode, opcodes::CMSG_REQUEST_VEHICLE_EXIT);
    }

    /// TSK-943 : les ordres du pilote repetent le dernier mouvement du vehicule.
    #[test]
    fn les_ordres_du_pilote_portent_le_mouvement() {
        let m = MovementInfo { x: 1.0, y: 2.0, z: 3.0, ..Default::default() };
        let p = construire_ordre_vehicule(&OrdreVehicule::Sortir { pilote: Some(0x42) }, &m);
        assert_eq!(p.opcode, opcodes::CMSG_DISMISS_CONTROLLED_VEHICLE);
        // GUID packe (2 octets) + mouvement sans transport ni saut : flags 4, flags2 2, temps 4,
        // position 12, orientation 4, duree de chute 4 = 30 octets.
        assert_eq!(p.data.len(), 2 + 30);
        let p = construire_ordre_vehicule(&OrdreVehicule::ChangerDeSiege { vehicule: 0x42, siege: 1, pilote: true }, &m);
        assert_eq!(p.opcode, opcodes::CMSG_CHANGE_SEATS_ON_CONTROLLED_VEHICLE);
        assert_eq!(p.data.len(), 2 + 30 + 2 + 1);
        assert_eq!(p.data[p.data.len() - 1], 1);
    }
}
