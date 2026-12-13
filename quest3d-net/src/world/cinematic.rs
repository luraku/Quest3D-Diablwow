//! TSK-741 -- paquets de cinematique.
//!
//! `SMSG_TRIGGER_CINEMATIC` et `SMSG_TRIGGER_MOVIE` portent un seul `u32`
//! (sequence de `CinematicSequences.dbc`, film de `Movie.dbc`). Les trois
//! reponses du client n'ont pas de corps.

/// Identifiant du premier `u32` ; `None` si le paquet est trop court.
pub fn parse_trigger(data: &[u8]) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(0..4)?.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::parse_trigger;

    #[test]
    fn la_sequence_est_le_premier_u32() {
        assert_eq!(parse_trigger(&[21, 0, 0, 0]), Some(21));
        assert_eq!(parse_trigger(&[0x39, 0x01, 0, 0, 9, 9]), Some(0x139), "octets en trop ignores");
    }

    #[test]
    fn un_paquet_trop_court_ne_donne_rien() {
        assert_eq!(parse_trigger(&[]), None);
        assert_eq!(parse_trigger(&[1, 2, 3]), None);
    }
}
