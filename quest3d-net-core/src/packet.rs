// QN-3 -- tampon d'un paquet : écriture et lecture des types du protocole, en petit-boutiste, et GUID packé.
// TSK-1451 : écrit d'après AzerothCore `ByteBuffer` (`src/server/shared/Packets/ByteBuffer.h` : `appendPackGUID`,
// `readPackGUID`) et le wowdev wiki (« Packed GUID »). Une lecture au-delà de la fin ne panique jamais : les
// octets manquants valent 0 et le paquet est marqué tronqué.

#[derive(Clone, Debug)]
pub struct Packet {
    pub opcode: u16,
    pub data: Vec<u8>,
    pub read_pos: usize,
    /// TSK-920 : une lecture a dépassé la fin des données. Les lectures rendent 0 au-delà de la fin ; sans ce
    /// drapeau, un paquet tronqué se lisait comme une suite de zéros sans que personne le sache. Posé à la première
    /// lecture hors limites, journalisée une fois par opcode.
    pub tronque: bool,
}

/// Opcodes pour lesquels une lecture hors limites a deja ete journalisee.
static TRONCATURES_VUES: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<u16>>> = std::sync::OnceLock::new();

impl Packet {
    pub fn new(opcode: u16) -> Self {
        Self::with_data(opcode, Vec::new())
    }

    pub fn with_data(opcode: u16, data: Vec<u8>) -> Self {
        Self { opcode, data, read_pos: 0, tronque: false }
    }

    /// TSK-920 : une lecture a-t-elle depasse la fin du paquet ?
    pub fn est_tronque(&self) -> bool {
        self.tronque
    }

    fn signaler_troncature(&mut self) {
        if std::mem::replace(&mut self.tronque, true) {
            return;
        }
        let premiere = TRONCATURES_VUES.get_or_init(Default::default).lock().map(|mut vus| vus.insert(self.opcode)).unwrap_or(false);
        if premiere {
            tracing::warn!(
                "paquet 0x{:04X} lu au-dela de sa fin ({} octets) : donnees tronquees ou format inattendu (signale une fois par opcode)",
                self.opcode,
                self.data.len()
            );
        }
    }

    pub fn write_u8(&mut self, value: u8) {
        self.data.push(value);
    }

    pub fn write_u16(&mut self, value: u16) {
        self.write_bytes(&value.to_le_bytes());
    }

    pub fn write_u32(&mut self, value: u32) {
        self.write_bytes(&value.to_le_bytes());
    }

    pub fn write_u64(&mut self, value: u64) {
        self.write_bytes(&value.to_le_bytes());
    }

    pub fn write_f32(&mut self, value: f32) {
        self.write_bytes(&value.to_le_bytes());
    }

    /// Chaîne terminée par un octet nul, sans longueur.
    pub fn write_string(&mut self, value: &str) {
        self.write_bytes(value.as_bytes());
        self.write_u8(0);
    }

    pub fn write_bytes(&mut self, bytes: &[u8]) {
        self.data.extend_from_slice(bytes);
    }

    /// GUID packé : un octet de masque (bit i posé si l'octet i du GUID n'est pas nul), puis les seuls octets non
    /// nuls, du poids faible au poids fort.
    pub fn write_packed_guid(&mut self, guid: u64) {
        let octets = guid.to_le_bytes();
        let masque = octets.iter().enumerate().fold(0u8, |m, (i, &o)| if o != 0 { m | 1 << i } else { m });
        self.write_u8(masque);
        for o in octets.into_iter().filter(|&o| o != 0) {
            self.write_u8(o);
        }
    }

    /// Les `N` octets suivants ; ceux qui manquent valent 0 (et le paquet est marqué tronqué).
    fn lire<const N: usize>(&mut self) -> [u8; N] {
        let mut sortie = [0u8; N];
        let presents = self.remaining().min(N);
        if presents > 0 {
            sortie[..presents].copy_from_slice(&self.data[self.read_pos..self.read_pos + presents]);
            self.read_pos += presents;
        }
        if presents < N {
            self.signaler_troncature();
        }
        sortie
    }

    pub fn read_u8(&mut self) -> u8 {
        self.lire::<1>()[0]
    }

    pub fn read_u16(&mut self) -> u16 {
        u16::from_le_bytes(self.lire())
    }

    pub fn read_u32(&mut self) -> u32 {
        u32::from_le_bytes(self.lire())
    }

    pub fn read_u64(&mut self) -> u64 {
        u64::from_le_bytes(self.lire())
    }

    pub fn read_f32(&mut self) -> f32 {
        f32::from_le_bytes(self.lire())
    }

    /// Relit un GUID packé (`write_packed_guid`).
    pub fn read_packed_guid(&mut self) -> u64 {
        let masque = self.read_u8();
        let mut octets = [0u8; 8];
        for (i, o) in octets.iter_mut().enumerate() {
            if masque & (1 << i) != 0 {
                *o = self.read_u8();
            }
        }
        u64::from_le_bytes(octets)
    }

    /// Exactement `n` octets, complétés de zéros s'il en manque (comme `read_u8`).
    pub fn read_bytes(&mut self, n: usize) -> Vec<u8> {
        let presents = self.remaining().min(n);
        let mut sortie = self.data[self.read_pos.min(self.data.len())..][..presents].to_vec();
        self.read_pos += presents;
        if presents < n {
            self.signaler_troncature();
            sortie.resize(n, 0);
        }
        sortie
    }

    /// Chaîne jusqu'à l'octet nul (consommé, non rendu) ou jusqu'à la fin des données.
    pub fn read_string(&mut self) -> String {
        let reste = &self.data[self.read_pos.min(self.data.len())..];
        let longueur = reste.iter().position(|&o| o == 0).unwrap_or(reste.len());
        let texte = String::from_utf8_lossy(&reste[..longueur]).into_owned();
        self.read_pos += (longueur + 1).min(reste.len());
        texte
    }

    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.read_pos)
    }

    pub fn has_remaining(&self, need: usize) -> bool {
        self.read_pos <= self.data.len() && need <= self.remaining()
    }

    /// Le GUID packé qui commence ici tient-il entièrement dans le paquet ?
    pub fn has_full_packed_guid(&self) -> bool {
        self.data.get(self.read_pos).is_some_and(|masque| 1 + masque.count_ones() as usize <= self.remaining())
    }

    pub fn set_read_pos(&mut self, pos: usize) {
        self.read_pos = pos;
    }

    pub fn has_data(&self) -> bool {
        self.read_pos < self.data.len()
    }

    pub fn skip_all(&mut self) {
        self.read_pos = self.data.len();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_scalars() {
        let mut p = Packet::new(0x42);
        p.write_u8(0xAB);
        p.write_u16(0x1234);
        p.write_u32(0xDEADBEEF);
        p.write_u64(0x0102030405060708);
        p.write_f32(3.5);
        p.write_string("hello");

        let mut r = Packet::with_data(p.opcode, p.data);
        assert_eq!(r.read_u8(), 0xAB);
        assert_eq!(r.read_u16(), 0x1234);
        assert_eq!(r.read_u32(), 0xDEADBEEF);
        assert_eq!(r.read_u64(), 0x0102030405060708);
        assert_eq!(r.read_f32(), 3.5);
        assert_eq!(r.read_string(), "hello");
        assert!(!r.has_data());
    }

    #[test]
    fn packed_guid_sparse() {
        // Only bytes 0 and 5 non-zero -> mask 0b0010_0001, 2 payload bytes.
        let guid: u64 = 0x00_00_AA_00_00_00_00_7F;
        let mut p = Packet::new(0);
        p.write_packed_guid(guid);
        assert_eq!(p.data.len(), 3); // mask + 2 non-zero bytes

        let mut r = Packet::with_data(0, p.data);
        assert_eq!(r.read_packed_guid(), guid);
    }

    #[test]
    fn packed_guid_zero() {
        let mut p = Packet::new(0);
        p.write_packed_guid(0);
        assert_eq!(p.data, vec![0u8]); // just the empty mask

        let mut r = Packet::with_data(0, p.data);
        assert_eq!(r.read_packed_guid(), 0);
    }

    #[test]
    fn packed_guid_full() {
        let guid = u64::MAX;
        let mut p = Packet::new(0);
        p.write_packed_guid(guid);
        assert_eq!(p.data.len(), 9); // mask 0xFF + 8 bytes

        let mut r = Packet::with_data(0, p.data);
        assert_eq!(r.read_packed_guid(), guid);
    }

    #[test]
    fn read_past_end_saturates_instead_of_panicking() {
        let mut p = Packet::with_data(0, vec![0x01]);
        assert_eq!(p.read_u8(), 0x01);
        // Nothing left: every read type must return a zero value, not panic.
        assert_eq!(p.read_u8(), 0);
        assert_eq!(p.read_u16(), 0);
        assert_eq!(p.read_u32(), 0);
        assert_eq!(p.read_u64(), 0);
        assert_eq!(p.read_f32(), 0.0);
        assert_eq!(p.read_packed_guid(), 0);
        assert_eq!(p.read_string(), "");
        assert!(!p.has_data());
    }

    #[test]
    fn une_lecture_hors_limites_pose_le_drapeau_tronque() {
        let mut p = Packet::with_data(0x1234, vec![1, 2]);
        assert_eq!(p.read_u16(), 0x0201);
        assert!(!p.est_tronque());
        assert_eq!(p.read_u32(), 0);
        assert!(p.est_tronque());
    }

    #[test]
    fn has_remaining_and_full_packed_guid_guards() {
        let mut p = Packet::with_data(0, vec![0b0000_0011, 0xAA, 0xBB]); // mask + 2 bytes
        assert!(p.has_remaining(3));
        assert!(!p.has_remaining(4));
        assert!(p.has_full_packed_guid());

        p.set_read_pos(1);
        // Mask byte consumed conceptually; remaining data no longer starts
        // with a valid mask+payload pair for a *new* packed GUID at this
        // position, but has_remaining still reports correctly.
        assert!(p.has_remaining(2));
        assert!(!p.has_remaining(3));

        // Read position past the end: both guards must report false/0, not
        // panic on the underflowing subtraction.
        p.set_read_pos(100);
        assert!(!p.has_remaining(1));
        assert!(!p.has_full_packed_guid());
        assert_eq!(p.remaining(), 0);
    }
}
