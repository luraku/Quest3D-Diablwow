//! TSK-786 -- declencheurs de zone (`AreaTrigger.dbc`) : portails d'instance, auberges, quetes.
//!
//! Le client signale le declencheur qu'il touche (`CMSG_AREATRIGGER`) ; le serveur
//! reverifie la distance (`Player::IsInAreaTriggerRadius`) et decide seul de la
//! suite (transfert, refus, groupe, cle). Un refus arrive en `SMSG_TRANSFER_ABORTED`
//! ou `SMSG_AREA_TRIGGER_MESSAGE` ; rien n'est suppose reussi avant `SMSG_NEW_WORLD`.

use crate::packet::Packet;
use crate::world::opcodes;

/// Une ligne de `AreaTrigger.dbc` (10 colonnes : id, carte, x, y, z, rayon, longueur, largeur, hauteur, lacet).
#[derive(Debug, Clone, PartialEq)]
pub struct Declencheur {
    pub id: u32,
    pub carte: u32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    /// Une sphere si > 0, sinon la boite ci-dessous.
    pub rayon: f32,
    pub longueur: f32,
    pub largeur: f32,
    pub hauteur: f32,
    pub lacet: f32,
}

impl Declencheur {
    /// Meme test que le serveur : sphere si le rayon est positif, sinon boite tournee de `lacet`.
    pub fn contient(&self, carte: u32, x: f32, y: f32, z: f32) -> bool {
        if carte != self.carte {
            return false;
        }
        let (dx, dy, dz) = (x - self.x, y - self.y, z - self.z);
        if self.rayon > 0.0 {
            return (dx * dx + dy * dy + dz * dz).sqrt() <= self.rayon;
        }
        let (s, c) = self.lacet.sin_cos();
        let local_x = dx * c + dy * s;
        let local_y = dy * c - dx * s;
        local_x.abs() <= self.longueur / 2.0 && local_y.abs() <= self.largeur / 2.0 && dz.abs() <= self.hauteur / 2.0
    }
}

/// `CMSG_AREATRIGGER` : l'identifiant du declencheur touche.
pub fn construire(id: u32) -> Packet {
    let mut p = Packet::new(opcodes::CMSG_AREATRIGGER);
    p.write_u32(id);
    p
}

#[derive(Debug, Clone, PartialEq)]
pub enum EvenementDeclencheur {
    /// `SMSG_TRANSFER_ABORTED` : `raison` du serveur (2 plein, 3 introuvable, 4 trop d'instances, 6 combat de boss,
    /// 7 extension, 8 difficulte, 9 message propre, 10 trop d'instances du royaume, 11 groupe requis).
    TransfertRefuse { carte: u32, raison: u8, argument: u8 },
    /// `SMSG_AREA_TRIGGER_MESSAGE` : texte du serveur (niveau, cle, quete...).
    Message(String),
    /// `SMSG_TRANSFER_PENDING` : le serveur prepare un transfert vers `carte`.
    TransfertEnCours { carte: u32 },
}

pub fn parse(opcode: u16, mut p: Packet) -> Option<EvenementDeclencheur> {
    match opcode {
        opcodes::SMSG_TRANSFER_ABORTED => {
            if !p.has_remaining(5) {
                return None;
            }
            let carte = p.read_u32();
            let raison = p.read_u8();
            // Seules les raisons 7, 8 et 9 portent un octet de plus.
            let argument = if matches!(raison, 7..=9) && p.has_remaining(1) { p.read_u8() } else { 0 };
            Some(EvenementDeclencheur::TransfertRefuse { carte, raison, argument })
        }
        opcodes::SMSG_AREA_TRIGGER_MESSAGE => {
            if !p.has_remaining(4) {
                return None;
            }
            let _longueur = p.read_u32();
            Some(EvenementDeclencheur::Message(p.read_string()))
        }
        opcodes::SMSG_TRANSFER_PENDING => {
            if !p.has_remaining(4) {
                return None;
            }
            Some(EvenementDeclencheur::TransfertEnCours { carte: p.read_u32() })
        }
        _ => None,
    }
}

/// Texte du refus, tel que le client d'origine l'affiche.
pub fn texte_du_refus(raison: u8) -> &'static str {
    match raison {
        2 => "Transfert annule : l'instance est pleine.",
        3 | 12..=14 => "Transfert annule : instance introuvable.",
        4 => "Vous etes entre dans trop d'instances recemment.",
        6 => "Impossible d'entrer pendant qu'une rencontre est en cours.",
        7 => "Il vous faut l'extension requise pour acceder a cette zone.",
        8 => "Cette difficulte n'est pas disponible pour cette zone.",
        9 => "Vous ne pouvez pas quitter cet endroit pour le moment.",
        10 => "Impossible de lancer d'autres instances, reessayez plus tard.",
        11 => "Il faut etre en groupe pour entrer ici.",
        _ => "Transfert annule.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sphere() -> Declencheur {
        Declencheur { id: 1, carte: 0, x: 100.0, y: 200.0, z: 50.0, rayon: 5.0, longueur: 0.0, largeur: 0.0, hauteur: 0.0, lacet: 0.0 }
    }

    #[test]
    fn la_sphere_tient_compte_de_la_carte_et_de_la_distance() {
        let d = sphere();
        assert!(d.contient(0, 103.0, 200.0, 54.0));
        assert!(!d.contient(0, 106.0, 200.0, 50.0));
        assert!(!d.contient(1, 100.0, 200.0, 50.0), "autre carte");
    }

    #[test]
    fn la_boite_tourne_avec_son_lacet() {
        // Boite longue (20) le long de l'axe X local, etroite (4), tournee d'un quart de tour.
        let d = Declencheur { rayon: 0.0, longueur: 20.0, largeur: 4.0, hauteur: 10.0, lacet: std::f32::consts::FRAC_PI_2, ..sphere() };
        assert!(d.contient(0, 100.0, 208.0, 50.0), "le long de l'axe tourne");
        assert!(!d.contient(0, 108.0, 200.0, 50.0), "sur l'ancien axe X");
        assert!(!d.contient(0, 100.0, 200.0, 56.0), "au dessus de la hauteur");
    }

    #[test]
    fn l_ordre_porte_l_identifiant() {
        let p = construire(2214);
        assert_eq!((p.opcode, p.data.as_slice()), (opcodes::CMSG_AREATRIGGER, &2214u32.to_le_bytes()[..]));
    }

    #[test]
    fn le_refus_lit_l_argument_seulement_pour_les_raisons_qui_en_portent() {
        let mut p = Packet::new(opcodes::SMSG_TRANSFER_ABORTED);
        p.write_u32(533);
        p.write_u8(8);
        p.write_u8(1);
        assert_eq!(parse(opcodes::SMSG_TRANSFER_ABORTED, p), Some(EvenementDeclencheur::TransfertRefuse { carte: 533, raison: 8, argument: 1 }));
        let mut q = Packet::new(opcodes::SMSG_TRANSFER_ABORTED);
        q.write_u32(533);
        q.write_u8(2);
        assert_eq!(parse(opcodes::SMSG_TRANSFER_ABORTED, q), Some(EvenementDeclencheur::TransfertRefuse { carte: 533, raison: 2, argument: 0 }));
        assert_eq!(parse(opcodes::SMSG_TRANSFER_ABORTED, Packet::new(opcodes::SMSG_TRANSFER_ABORTED)), None);
    }

    #[test]
    fn le_message_du_serveur_se_lit() {
        let mut p = Packet::new(opcodes::SMSG_AREA_TRIGGER_MESSAGE);
        p.write_u32(10);
        p.write_string("Niveau 80 requis");
        assert_eq!(parse(opcodes::SMSG_AREA_TRIGGER_MESSAGE, p), Some(EvenementDeclencheur::Message("Niveau 80 requis".into())));
    }
}
