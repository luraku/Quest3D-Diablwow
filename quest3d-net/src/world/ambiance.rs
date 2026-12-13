//! TSK-942 -- ambiance d'instance et divers (3.3.5a) : sons et musiques demandes par le serveur,
//! lumiere forcee, masque de phase, emotes textuelles, et quelques paquets courts sans famille.
//!
//! Formats d'apres AzerothCore (`Map.cpp`, `Player.cpp`, `MiscHandler.cpp`, `Unit.cpp`,
//! `BattlegroundMgr.cpp`).

use crate::packet::Packet;
use crate::world::opcodes;

#[derive(Debug, Clone, PartialEq)]
pub enum EvenementAmbiance {
    /// `SMSG_PLAY_SOUND` : une entree `SoundEntries.dbc` a jouer une fois.
    Son(u32),
    /// `SMSG_PLAY_MUSIC` : une entree `SoundEntries.dbc` en musique.
    Musique(u32),
    /// `SMSG_PLAY_OBJECT_SOUND` : son emis par un objet (joue sans position).
    SonDObjet { son: u32, guid: u64 },
    /// `SMSG_OVERRIDE_LIGHT` : `lumiere` (`Light.dbc`) remplace `defaut` ; `lumiere == defaut` annule.
    LumiereForcee { defaut: u32, lumiere: u32, fondu_ms: u32 },
    /// `SMSG_SET_PHASE_SHIFT` : masque de phase du joueur.
    Phase(u32),
    /// `SMSG_TEXT_EMOTE` : `emote_texte` (`EmotesText.dbc`), `emote` (`Emotes.dbc`), nom de la cible.
    EmoteTexte { guid: u64, emote_texte: u32, emote: u32, cible: String },
    /// `SMSG_PRE_RESURRECT` : le serveur va ressusciter cette unite.
    PreResurrection(u64),
    /// `SMSG_SUMMON_CANCEL`.
    InvocationAnnulee,
    /// `SMSG_PLAYER_SKINNED` : le cadavre a ete depouille (`true` : l'esprit est deja libere).
    Depouille(bool),
    /// `SMSG_DISMOUNTRESULT` : 0 quand la descente de monture a reussi.
    ResultatDeDescente(u32),
    /// `SMSG_SPELL_UPDATE_CHAIN_TARGETS` : cibles d'un sort en chaine.
    CiblesEnChaine { lanceur: u64, sort: u32, cibles: Vec<u64> },
    /// `SMSG_CORPSE_MAP_POSITION_QUERY_RESPONSE` (AzerothCore envoie quatre zeros).
    PositionDuCadavre { x: f32, y: f32, z: f32, orientation: f32 },
    /// `SMSG_ARENA_UNIT_DESTROYED`.
    UniteDAreneDetruite(u64),
    /// `SMSG_ARENA_ERROR` : `erreur` (`ERR_ARENA_*`), `taille` d'equipe quand l'erreur la nomme.
    ErreurDArene { erreur: u32, taille: Option<u8> },
    /// TSK-950 `SMSG_EMOTE` : une unite joue une animation d'emote (`Emotes.dbc`).
    EmoteAnimee { guid: u64, anim: u32 },
}

pub const OPCODES_AMBIANCE: &[u16] = &[
    opcodes::SMSG_PLAY_SOUND,
    opcodes::SMSG_PLAY_MUSIC,
    opcodes::SMSG_PLAY_OBJECT_SOUND,
    opcodes::SMSG_OVERRIDE_LIGHT,
    opcodes::SMSG_SET_PHASE_SHIFT,
    opcodes::SMSG_TEXT_EMOTE,
    opcodes::SMSG_PRE_RESURRECT,
    opcodes::SMSG_SUMMON_CANCEL,
    opcodes::SMSG_PLAYER_SKINNED,
    opcodes::SMSG_DISMOUNTRESULT,
    opcodes::SMSG_SPELL_UPDATE_CHAIN_TARGETS,
    opcodes::SMSG_CORPSE_MAP_POSITION_QUERY_RESPONSE,
    opcodes::SMSG_ARENA_UNIT_DESTROYED,
    opcodes::SMSG_ARENA_ERROR,
    opcodes::SMSG_EMOTE,
];

pub fn parse_ambiance(opcode: u16, mut p: Packet) -> Option<EvenementAmbiance> {
    use EvenementAmbiance as E;
    let u32_a = |p: &mut Packet| if p.has_remaining(4) { Some(p.read_u32()) } else { None };
    match opcode {
        opcodes::SMSG_PLAY_SOUND => Some(E::Son(u32_a(&mut p)?)),
        opcodes::SMSG_PLAY_MUSIC => Some(E::Musique(u32_a(&mut p)?)),
        opcodes::SMSG_PLAY_OBJECT_SOUND => {
            if !p.has_remaining(12) {
                return None;
            }
            let son = p.read_u32();
            Some(E::SonDObjet { son, guid: p.read_u64() })
        }
        opcodes::SMSG_OVERRIDE_LIGHT => {
            if !p.has_remaining(12) {
                return None;
            }
            Some(E::LumiereForcee { defaut: p.read_u32(), lumiere: p.read_u32(), fondu_ms: p.read_u32() })
        }
        opcodes::SMSG_SET_PHASE_SHIFT => Some(E::Phase(u32_a(&mut p)?)),
        opcodes::SMSG_TEXT_EMOTE => {
            if !p.has_remaining(20) {
                return None;
            }
            let guid = p.read_u64();
            let emote_texte = p.read_u32();
            let emote = p.read_u32();
            let longueur = p.read_u32() as usize;
            if !p.has_remaining(longueur) {
                return None;
            }
            let octets = p.read_bytes(longueur);
            let fin = octets.iter().position(|&b| b == 0).unwrap_or(octets.len());
            let cible = String::from_utf8_lossy(&octets[..fin]).into_owned();
            Some(E::EmoteTexte { guid, emote_texte, emote, cible })
        }
        opcodes::SMSG_PRE_RESURRECT => {
            if !p.has_full_packed_guid() {
                return None;
            }
            Some(E::PreResurrection(p.read_packed_guid()))
        }
        opcodes::SMSG_SUMMON_CANCEL => Some(E::InvocationAnnulee),
        opcodes::SMSG_PLAYER_SKINNED => Some(E::Depouille(p.has_remaining(1) && p.read_u8() != 0)),
        opcodes::SMSG_DISMOUNTRESULT => Some(E::ResultatDeDescente(u32_a(&mut p)?)),
        opcodes::SMSG_SPELL_UPDATE_CHAIN_TARGETS => {
            if !p.has_remaining(16) {
                return None;
            }
            let lanceur = p.read_u64();
            let sort = p.read_u32();
            let n = p.read_u32() as usize;
            if !p.has_remaining(n.checked_mul(8)?) {
                return None;
            }
            let cibles = (0..n).map(|_| p.read_u64()).collect();
            Some(E::CiblesEnChaine { lanceur, sort, cibles })
        }
        opcodes::SMSG_CORPSE_MAP_POSITION_QUERY_RESPONSE => {
            if !p.has_remaining(16) {
                return None;
            }
            Some(E::PositionDuCadavre { x: p.read_f32(), y: p.read_f32(), z: p.read_f32(), orientation: p.read_f32() })
        }
        opcodes::SMSG_ARENA_UNIT_DESTROYED => {
            if !p.has_remaining(8) {
                return None;
            }
            Some(E::UniteDAreneDetruite(p.read_u64()))
        }
        opcodes::SMSG_EMOTE => {
            if !p.has_remaining(12) {
                return None;
            }
            let anim = p.read_u32();
            Some(E::EmoteAnimee { guid: p.read_u64(), anim })
        }
        opcodes::SMSG_ARENA_ERROR => {
            let erreur = u32_a(&mut p)?;
            let taille = if p.has_remaining(1) { Some(p.read_u8()) } else { None };
            Some(E::ErreurDArene { erreur, taille })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paquet(opcode: u16, octets: &[u8]) -> Packet {
        let mut p = Packet::new(opcode);
        p.write_bytes(octets);
        p
    }

    #[test]
    fn sons_lumiere_et_phase() {
        assert_eq!(parse_ambiance(opcodes::SMSG_PLAY_SOUND, paquet(opcodes::SMSG_PLAY_SOUND, &8440u32.to_le_bytes())), Some(EvenementAmbiance::Son(8440)));
        let mut o = Vec::new();
        o.extend_from_slice(&15u32.to_le_bytes());
        o.extend_from_slice(&0xF130_0001_0000_0002u64.to_le_bytes());
        assert_eq!(parse_ambiance(opcodes::SMSG_PLAY_OBJECT_SOUND, paquet(opcodes::SMSG_PLAY_OBJECT_SOUND, &o)), Some(EvenementAmbiance::SonDObjet { son: 15, guid: 0xF130_0001_0000_0002 }));
        let mut o = Vec::new();
        for v in [1u32, 1744, 5000] {
            o.extend_from_slice(&v.to_le_bytes());
        }
        assert_eq!(parse_ambiance(opcodes::SMSG_OVERRIDE_LIGHT, paquet(opcodes::SMSG_OVERRIDE_LIGHT, &o)), Some(EvenementAmbiance::LumiereForcee { defaut: 1, lumiere: 1744, fondu_ms: 5000 }));
        assert_eq!(parse_ambiance(opcodes::SMSG_SET_PHASE_SHIFT, paquet(opcodes::SMSG_SET_PHASE_SHIFT, &2u32.to_le_bytes())), Some(EvenementAmbiance::Phase(2)));
        assert_eq!(parse_ambiance(opcodes::SMSG_PLAY_SOUND, paquet(opcodes::SMSG_PLAY_SOUND, &[1, 2])), None);
    }

    #[test]
    fn emote_textuelle_et_divers() {
        let mut o = Vec::new();
        o.extend_from_slice(&7u64.to_le_bytes());
        o.extend_from_slice(&101u32.to_le_bytes());
        o.extend_from_slice(&3u32.to_le_bytes());
        o.extend_from_slice(&6u32.to_le_bytes());
        o.extend_from_slice(b"Alice\0");
        assert_eq!(
            parse_ambiance(opcodes::SMSG_TEXT_EMOTE, paquet(opcodes::SMSG_TEXT_EMOTE, &o)),
            Some(EvenementAmbiance::EmoteTexte { guid: 7, emote_texte: 101, emote: 3, cible: "Alice".into() })
        );
        assert_eq!(parse_ambiance(opcodes::SMSG_SUMMON_CANCEL, paquet(opcodes::SMSG_SUMMON_CANCEL, &[])), Some(EvenementAmbiance::InvocationAnnulee));
        assert_eq!(parse_ambiance(opcodes::SMSG_PLAYER_SKINNED, paquet(opcodes::SMSG_PLAYER_SKINNED, &[0])), Some(EvenementAmbiance::Depouille(false)));
        let mut o = Vec::new();
        o.extend_from_slice(&9u64.to_le_bytes());
        o.extend_from_slice(&421u32.to_le_bytes());
        o.extend_from_slice(&2u32.to_le_bytes());
        o.extend_from_slice(&10u64.to_le_bytes());
        o.extend_from_slice(&11u64.to_le_bytes());
        assert_eq!(
            parse_ambiance(opcodes::SMSG_SPELL_UPDATE_CHAIN_TARGETS, paquet(opcodes::SMSG_SPELL_UPDATE_CHAIN_TARGETS, &o)),
            Some(EvenementAmbiance::CiblesEnChaine { lanceur: 9, sort: 421, cibles: vec![10, 11] })
        );
        let mut o = Vec::new();
        o.extend_from_slice(&3u32.to_le_bytes());
        o.push(2);
        assert_eq!(parse_ambiance(opcodes::SMSG_ARENA_ERROR, paquet(opcodes::SMSG_ARENA_ERROR, &o)), Some(EvenementAmbiance::ErreurDArene { erreur: 3, taille: Some(2) }));
        let mut o = Vec::new();
        o.extend_from_slice(&1u32.to_le_bytes());
        assert_eq!(parse_ambiance(opcodes::SMSG_ARENA_ERROR, paquet(opcodes::SMSG_ARENA_ERROR, &o)), Some(EvenementAmbiance::ErreurDArene { erreur: 1, taille: None }));
    }
}
