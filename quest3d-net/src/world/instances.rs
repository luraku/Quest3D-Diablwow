//! TSK-788 -- sauvegardes de raid et d'instance, reinitialisation, difficulte.
//!
//! Formats d'apres AzerothCore (`Player::SendRaidInfo`, `Player::SendRaidInfoMessage`,
//! `InstancePackets.h`, `MiscHandler.cpp`). Le GUID d'instance est celui du
//! serveur : le client ne fabrique ni identifiant de copie ni echeance.

use crate::packet::Packet;
use crate::world::opcodes;

/// Un geste du joueur vers le serveur.
#[derive(Debug, Clone, PartialEq)]
pub enum OrdreInstance {
    /// `CMSG_REQUEST_RAID_INFO` : le serveur repond par `SMSG_RAID_INSTANCE_INFO`.
    DemanderSauvegardes,
    /// `CMSG_RESET_INSTANCES` : le chef (ou le joueur seul) remet ses donjons a zero.
    Reinitialiser,
    /// `MSG_SET_DUNGEON_DIFFICULTY` : 0 normal, 1 heroique.
    DifficulteDonjon(u32),
    /// `MSG_SET_RAID_DIFFICULTY` : 0 10 normal, 1 25 normal, 2 10 heroique, 3 25 heroique.
    DifficulteRaid(u32),
    /// TSK-939 -- `CMSG_INSTANCE_LOCK_RESPONSE` : accepter (se lier a l'instance) ou refuser
    /// (etre teleporte au cimetiere) la proposition de verrou.
    RepondreVerrou(bool),
}

/// Une sauvegarde permanente du joueur.
#[derive(Debug, Clone, PartialEq)]
pub struct VerrouInstance {
    pub carte: u32,
    pub difficulte: u32,
    /// GUID d'instance du serveur : identite de la copie, jamais l'identifiant de carte.
    pub instance: u64,
    pub verrouille: bool,
    pub etendu: bool,
    /// Secondes restantes avant la reinitialisation, a la reception.
    pub reste: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum EvenementInstance {
    Sauvegardes(Vec<VerrouInstance>),
    /// `SMSG_RAID_INSTANCE_MESSAGE` : 1 avertissement en heures, 2 en minutes, 3 imminent, 4 bienvenue.
    Message { genre: u32, carte: u32, difficulte: u32, reste: u32, verrouille: bool, etendu: bool },
    /// `SMSG_INSTANCE_RESET` : l'instance de cette carte a ete reinitialisee.
    Reinitialisee { carte: u32 },
    /// `SMSG_INSTANCE_RESET_FAILED` : 0 trop de joueurs dedans, 1 combat, 2 zone, 3 hors de la zone.
    ReinitEchec { raison: u32, carte: u32 },
    /// `MSG_SET_DUNGEON_DIFFICULTY` ou `MSG_SET_RAID_DIFFICULTY` en reponse.
    Difficulte { raid: bool, valeur: u32, en_groupe: bool },
    /// `SMSG_INSTANCE_SAVE_CREATED` : le joueur vient d'etre lie a l'instance.
    SauvegardeCreee,
    /// TSK-939 -- `SMSG_INSTANCE_DIFFICULTY`, a chaque entree de carte : la difficulte de la
    /// carte (0 normal / 10, 1 heroique / 25, 2 et 3 raids heroiques) et le drapeau de
    /// difficulte dynamique heroique.
    DifficulteDInstance { difficulte: u32, dynamique_heroique: bool },
    /// `SMSG_INSTANCE_LOCK_WARNING_QUERY` : le joueur entre dans une instance deja sauvegardee
    /// par son groupe ; il a `delai_ms` pour accepter le verrou (`rencontres` : masque des boss
    /// deja vaincus).
    VerrouPropose { delai_ms: u32, rencontres: u32 },
}

pub fn construire(ordre: &OrdreInstance) -> Packet {
    match ordre {
        OrdreInstance::DemanderSauvegardes => Packet::new(opcodes::CMSG_REQUEST_RAID_INFO),
        OrdreInstance::Reinitialiser => Packet::new(opcodes::CMSG_RESET_INSTANCES),
        OrdreInstance::DifficulteDonjon(v) => {
            let mut p = Packet::new(opcodes::MSG_SET_DUNGEON_DIFFICULTY);
            p.write_u32(*v);
            p
        }
        OrdreInstance::DifficulteRaid(v) => {
            let mut p = Packet::new(opcodes::MSG_SET_RAID_DIFFICULTY);
            p.write_u32(*v);
            p
        }
        OrdreInstance::RepondreVerrou(accepte) => {
            let mut p = Packet::new(opcodes::CMSG_INSTANCE_LOCK_RESPONSE);
            p.write_u8(u8::from(*accepte));
            p
        }
    }
}

/// Une entree de `SMSG_RAID_INSTANCE_INFO` fait 22 octets ; une entree tronquee met fin a la lecture.
const TAILLE_ENTREE: usize = 22;

pub fn parse(opcode: u16, mut p: Packet) -> Option<EvenementInstance> {
    match opcode {
        opcodes::SMSG_RAID_INSTANCE_INFO => {
            if !p.has_remaining(4) {
                return None;
            }
            let n = p.read_u32() as usize;
            let mut verrous = Vec::new();
            for _ in 0..n {
                if !p.has_remaining(TAILLE_ENTREE) {
                    break;
                }
                let carte = p.read_u32();
                let difficulte = p.read_u32();
                let instance = p.read_u64();
                let verrouille = p.read_u8() != 0;
                let etendu = p.read_u8() != 0;
                let reste = p.read_u32();
                verrous.push(VerrouInstance { carte, difficulte, instance, verrouille, etendu, reste });
            }
            Some(EvenementInstance::Sauvegardes(verrous))
        }
        opcodes::SMSG_RAID_INSTANCE_MESSAGE => {
            if !p.has_remaining(16) {
                return None;
            }
            let genre = p.read_u32();
            let carte = p.read_u32();
            let difficulte = p.read_u32();
            let reste = p.read_u32();
            // Les deux octets ne suivent que le message de bienvenue (genre 4).
            let (verrouille, etendu) = if genre == 4 && p.has_remaining(2) {
                (p.read_u8() != 0, p.read_u8() != 0)
            } else {
                (false, false)
            };
            Some(EvenementInstance::Message { genre, carte, difficulte, reste, verrouille, etendu })
        }
        opcodes::SMSG_INSTANCE_RESET => {
            if !p.has_remaining(4) {
                return None;
            }
            Some(EvenementInstance::Reinitialisee { carte: p.read_u32() })
        }
        opcodes::SMSG_INSTANCE_RESET_FAILED => {
            if !p.has_remaining(8) {
                return None;
            }
            Some(EvenementInstance::ReinitEchec { raison: p.read_u32(), carte: p.read_u32() })
        }
        opcodes::MSG_SET_DUNGEON_DIFFICULTY | opcodes::MSG_SET_RAID_DIFFICULTY => {
            if !p.has_remaining(12) {
                return None;
            }
            let valeur = p.read_u32();
            let _inconnu = p.read_u32();
            let en_groupe = p.read_u32() != 0;
            Some(EvenementInstance::Difficulte { raid: opcode == opcodes::MSG_SET_RAID_DIFFICULTY, valeur, en_groupe })
        }
        opcodes::SMSG_INSTANCE_SAVE_CREATED => Some(EvenementInstance::SauvegardeCreee),
        opcodes::SMSG_INSTANCE_DIFFICULTY => {
            if !p.has_remaining(4) {
                return None;
            }
            let difficulte = p.read_u32();
            let dynamique_heroique = p.has_remaining(4) && p.read_u32() != 0;
            Some(EvenementInstance::DifficulteDInstance { difficulte, dynamique_heroique })
        }
        opcodes::SMSG_INSTANCE_LOCK_WARNING_QUERY => {
            if !p.has_remaining(8) {
                return None;
            }
            let delai_ms = p.read_u32();
            let rencontres = p.read_u32();
            Some(EvenementInstance::VerrouPropose { delai_ms, rencontres })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entree(p: &mut Packet, carte: u32, diff: u32, inst: u64, etendu: u8, reste: u32) {
        p.write_u32(carte);
        p.write_u32(diff);
        p.write_u64(inst);
        p.write_u8(1);
        p.write_u8(etendu);
        p.write_u32(reste);
    }

    #[test]
    fn tsk939_difficulte_et_verrou_propose() {
        let mut p = Packet::new(opcodes::SMSG_INSTANCE_DIFFICULTY);
        p.write_u32(1);
        p.write_u32(0);
        assert_eq!(parse(opcodes::SMSG_INSTANCE_DIFFICULTY, p), Some(EvenementInstance::DifficulteDInstance { difficulte: 1, dynamique_heroique: false }));
        let mut p = Packet::new(opcodes::SMSG_INSTANCE_LOCK_WARNING_QUERY);
        p.write_u32(60_000);
        p.write_u32(0b101);
        p.write_u8(0);
        assert_eq!(parse(opcodes::SMSG_INSTANCE_LOCK_WARNING_QUERY, p), Some(EvenementInstance::VerrouPropose { delai_ms: 60_000, rencontres: 5 }));
        let r = construire(&OrdreInstance::RepondreVerrou(true));
        assert_eq!((r.opcode, r.data.as_slice()), (opcodes::CMSG_INSTANCE_LOCK_RESPONSE, &[1u8][..]));
    }

    #[test]
    fn les_sauvegardes_se_lisent_avec_le_guid_d_instance() {
        let mut p = Packet::new(opcodes::SMSG_RAID_INSTANCE_INFO);
        p.write_u32(2);
        entree(&mut p, 533, 1, 0x1F00_0000_0000_0042, 0, 86_400);
        entree(&mut p, 631, 3, 77, 1, 3_600);
        let Some(EvenementInstance::Sauvegardes(v)) = parse(opcodes::SMSG_RAID_INSTANCE_INFO, p) else { panic!() };
        assert_eq!(v.len(), 2);
        assert_eq!((v[0].carte, v[0].difficulte, v[0].instance, v[0].reste), (533, 1, 0x1F00_0000_0000_0042, 86_400));
        assert!(v[0].verrouille && !v[0].etendu);
        assert!(v[1].etendu);
    }

    #[test]
    fn une_entree_tronquee_garde_les_precedentes() {
        let mut p = Packet::new(opcodes::SMSG_RAID_INSTANCE_INFO);
        p.write_u32(2);
        entree(&mut p, 533, 1, 9, 0, 10);
        p.write_u32(631);
        let Some(EvenementInstance::Sauvegardes(v)) = parse(opcodes::SMSG_RAID_INSTANCE_INFO, p) else { panic!() };
        assert_eq!(v.len(), 1);
    }

    #[test]
    fn le_message_de_bienvenue_porte_verrou_et_extension() {
        let mut p = Packet::new(opcodes::SMSG_RAID_INSTANCE_MESSAGE);
        for v in [4u32, 533, 1, 7200] {
            p.write_u32(v);
        }
        p.write_u8(1);
        p.write_u8(1);
        assert_eq!(
            parse(opcodes::SMSG_RAID_INSTANCE_MESSAGE, p),
            Some(EvenementInstance::Message { genre: 4, carte: 533, difficulte: 1, reste: 7200, verrouille: true, etendu: true })
        );
        let mut q = Packet::new(opcodes::SMSG_RAID_INSTANCE_MESSAGE);
        for v in [2u32, 533, 1, 600] {
            q.write_u32(v);
        }
        let Some(EvenementInstance::Message { verrouille, .. }) = parse(opcodes::SMSG_RAID_INSTANCE_MESSAGE, q) else { panic!() };
        assert!(!verrouille);
    }

    #[test]
    fn reinitialisation_et_echec() {
        let mut p = Packet::new(opcodes::SMSG_INSTANCE_RESET);
        p.write_u32(36);
        assert_eq!(parse(opcodes::SMSG_INSTANCE_RESET, p), Some(EvenementInstance::Reinitialisee { carte: 36 }));
        let mut q = Packet::new(opcodes::SMSG_INSTANCE_RESET_FAILED);
        q.write_u32(1);
        q.write_u32(36);
        assert_eq!(parse(opcodes::SMSG_INSTANCE_RESET_FAILED, q), Some(EvenementInstance::ReinitEchec { raison: 1, carte: 36 }));
        assert_eq!(parse(opcodes::SMSG_INSTANCE_RESET_FAILED, Packet::new(opcodes::SMSG_INSTANCE_RESET_FAILED)), None);
    }

    #[test]
    fn la_difficulte_distingue_donjon_et_raid() {
        let mut p = Packet::new(opcodes::MSG_SET_RAID_DIFFICULTY);
        p.write_u32(3);
        p.write_u32(1);
        p.write_u32(1);
        assert_eq!(
            parse(opcodes::MSG_SET_RAID_DIFFICULTY, p),
            Some(EvenementInstance::Difficulte { raid: true, valeur: 3, en_groupe: true })
        );
        let mut q = Packet::new(opcodes::MSG_SET_DUNGEON_DIFFICULTY);
        q.write_u32(1);
        q.write_u32(1);
        q.write_u32(0);
        let Some(EvenementInstance::Difficulte { raid, .. }) = parse(opcodes::MSG_SET_DUNGEON_DIFFICULTY, q) else { panic!() };
        assert!(!raid);
    }

    #[test]
    fn les_ordres_partent_comme_le_client_d_origine() {
        assert!(construire(&OrdreInstance::DemanderSauvegardes).data.is_empty());
        assert_eq!(construire(&OrdreInstance::Reinitialiser).opcode, opcodes::CMSG_RESET_INSTANCES);
        let p = construire(&OrdreInstance::DifficulteRaid(2));
        assert_eq!((p.opcode, p.data.as_slice()), (opcodes::MSG_SET_RAID_DIFFICULTY, &2u32.to_le_bytes()[..]));
    }
}
