//! TSK-1003 -- flux de bits du protocole moderne, a la semantique exacte de `ByteBuffer` de
//! TrinityCore : les bits se lisent et s'ecrivent du bit de poids fort vers le bit de poids faible
//! d'un octet tampon ; une lecture ou une ecriture d'octets entiers ne repositionne pas le tampon
//! (c'est `FlushBits` / `ResetBitPos` qui le font) ; `WriteBits(valeur, n)` ecrit les `n` bits de
//! poids faible de `valeur`, le plus fort d'abord.

/// Lecture d'un tampon recu.
#[derive(Debug, Clone)]
pub struct LecteurDeBits<'a> {
    donnees: &'a [u8],
    position: usize,
    /// Nombre de bits deja consommes dans `courant` (8 : aucun octet de bits en cours).
    bit: u8,
    courant: u8,
    /// Une lecture a depasse la fin : les valeurs lues depuis sont nulles.
    pub tronque: bool,
}

impl<'a> LecteurDeBits<'a> {
    pub fn new(donnees: &'a [u8]) -> Self {
        Self { donnees, position: 0, bit: 8, courant: 0, tronque: false }
    }

    pub fn position(&self) -> usize {
        self.position
    }

    pub fn reste(&self) -> usize {
        self.donnees.len().saturating_sub(self.position)
    }

    /// `ResetBitPos` : abandonne les bits restants de l'octet en cours.
    pub fn aligner(&mut self) {
        self.bit = 8;
        self.courant = 0;
    }

    /// `ReadBit`.
    pub fn lire_bit(&mut self) -> bool {
        if self.bit >= 8 {
            self.courant = self.lire_u8();
            self.bit = 0;
        }
        self.bit += 1;
        (self.courant >> (8 - self.bit)) & 1 != 0
    }

    /// `ReadBits(n)` : `n` bits (au plus 64), le plus fort d'abord.
    pub fn lire_bits(&mut self, n: u32) -> u64 {
        let mut valeur = 0u64;
        for _ in 0..n.min(64) {
            valeur = (valeur << 1) | u64::from(self.lire_bit());
        }
        valeur
    }

    pub fn lire_octets(&mut self, n: usize) -> &'a [u8] {
        // TSK-1217 : comme `ByteBuffer::read` (`ResetBitPos`), une lecture d'octets abandonne les bits en cours.
        self.aligner();
        if self.position + n > self.donnees.len() {
            self.tronque = true;
            self.position = self.donnees.len();
            return &[];
        }
        let tranche = &self.donnees[self.position..self.position + n];
        self.position += n;
        tranche
    }

    pub fn lire_u8(&mut self) -> u8 {
        self.lire_octets(1).first().copied().unwrap_or(0)
    }

    pub fn lire_u16(&mut self) -> u16 {
        let o = self.lire_octets(2);
        o.try_into().map(u16::from_le_bytes).unwrap_or(0)
    }

    pub fn lire_u32(&mut self) -> u32 {
        let o = self.lire_octets(4);
        o.try_into().map(u32::from_le_bytes).unwrap_or(0)
    }

    pub fn lire_u64(&mut self) -> u64 {
        let o = self.lire_octets(8);
        o.try_into().map(u64::from_le_bytes).unwrap_or(0)
    }

    pub fn lire_i32(&mut self) -> i32 {
        self.lire_u32() as i32
    }

    pub fn lire_f32(&mut self) -> f32 {
        f32::from_bits(self.lire_u32())
    }

    /// Une chaine dont la longueur a ete lue a part (`ReadString(len)`), sans terminateur.
    pub fn lire_chaine(&mut self, longueur: usize) -> String {
        String::from_utf8_lossy(self.lire_octets(longueur)).into_owned()
    }

    /// Une chaine terminee par zero (`ReadCString`).
    pub fn lire_chaine_zero(&mut self) -> String {
        let debut = self.position;
        while self.position < self.donnees.len() && self.donnees[self.position] != 0 {
            self.position += 1;
        }
        let texte = String::from_utf8_lossy(&self.donnees[debut..self.position]).into_owned();
        if self.position < self.donnees.len() {
            self.position += 1;
        } else {
            self.tronque = true;
        }
        texte
    }

    pub fn lire_tranche(&mut self, n: usize) -> Vec<u8> {
        self.lire_octets(n).to_vec()
    }
}

/// Ecriture d'un tampon a envoyer.
#[derive(Debug, Clone, Default)]
pub struct EcrivainDeBits {
    donnees: Vec<u8>,
    /// Bits encore libres dans `courant` (8 : aucun bit en cours).
    bit: u8,
    courant: u8,
}

impl EcrivainDeBits {
    pub fn new() -> Self {
        Self { donnees: Vec::new(), bit: 8, courant: 0 }
    }

    /// `WriteBit`.
    pub fn ecrire_bit(&mut self, b: bool) {
        self.bit -= 1;
        if b {
            self.courant |= 1 << self.bit;
        }
        if self.bit == 0 {
            self.bit = 8;
            self.donnees.push(self.courant);
            self.courant = 0;
        }
    }

    /// `WriteBits(valeur, n)` : les `n` bits de poids faible de `valeur`, le plus fort d'abord.
    pub fn ecrire_bits(&mut self, valeur: u64, n: u32) {
        for i in (0..n.min(64)).rev() {
            self.ecrire_bit((valeur >> i) & 1 != 0);
        }
    }

    /// `FlushBits` : pousse l'octet de bits en cours, s'il y en a un.
    pub fn vider_les_bits(&mut self) {
        if self.bit == 8 {
            return;
        }
        self.bit = 8;
        self.donnees.push(self.courant);
        self.courant = 0;
    }

    /// TSK-1217 : comme `ByteBuffer::append` de TrinityCore, toute ecriture d'octets vide d'abord les bits en cours.
    pub fn ecrire_u8(&mut self, v: u8) {
        self.vider_les_bits();
        self.donnees.push(v);
    }

    pub fn ecrire_u16(&mut self, v: u16) {
        self.vider_les_bits();
        self.donnees.extend_from_slice(&v.to_le_bytes());
    }

    pub fn ecrire_u32(&mut self, v: u32) {
        self.vider_les_bits();
        self.donnees.extend_from_slice(&v.to_le_bytes());
    }

    pub fn ecrire_u64(&mut self, v: u64) {
        self.vider_les_bits();
        self.donnees.extend_from_slice(&v.to_le_bytes());
    }

    pub fn ecrire_i32(&mut self, v: i32) {
        self.ecrire_u32(v as u32);
    }

    pub fn ecrire_f32(&mut self, v: f32) {
        self.ecrire_u32(v.to_bits());
    }

    /// Une chaine sans terminateur (sa longueur part en bits, a part).
    pub fn ecrire_chaine(&mut self, s: &str) {
        self.vider_les_bits();
        self.donnees.extend_from_slice(s.as_bytes());
    }

    pub fn ecrire_chaine_zero(&mut self, s: &str) {
        self.vider_les_bits();
        self.donnees.extend_from_slice(s.as_bytes());
        self.donnees.push(0);
    }

    pub fn ecrire_tranche(&mut self, o: &[u8]) {
        self.vider_les_bits();
        self.donnees.extend_from_slice(o);
    }

    /// Les octets ecrits, bits en cours vides.
    pub fn terminer(mut self) -> Vec<u8> {
        self.vider_les_bits();
        self.donnees
    }

    pub fn len(&self) -> usize {
        self.donnees.len()
    }

    pub fn is_empty(&self) -> bool {
        self.donnees.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_bits_vont_du_poids_fort_au_poids_faible() {
        let mut e = EcrivainDeBits::new();
        e.ecrire_bit(true);
        e.ecrire_bits(0b101, 3);
        e.ecrire_bit(false);
        e.vider_les_bits();
        e.ecrire_u16(0x1234);
        // 1 101 0 puis trois zeros de remplissage : 1101_0000.
        assert_eq!(e.clone().terminer(), vec![0b1101_0000, 0x34, 0x12]);
        let octets = e.terminer();
        let mut l = LecteurDeBits::new(&octets);
        assert!(l.lire_bit());
        assert_eq!(l.lire_bits(3), 0b101);
        assert!(!l.lire_bit());
        l.aligner();
        assert_eq!(l.lire_u16(), 0x1234);
        assert!(!l.tronque);
        assert_eq!(l.lire_u32(), 0, "au-dela de la fin : zero et tronque");
        assert!(l.tronque);
    }

    #[test]
    fn un_bloc_de_bits_a_cheval_sur_deux_octets() {
        let mut e = EcrivainDeBits::new();
        e.ecrire_bits(0x1F3, 12);
        let octets = e.terminer();
        assert_eq!(octets, vec![0x1F, 0x30]);
        let mut l = LecteurDeBits::new(&octets);
        assert_eq!(l.lire_bits(12), 0x1F3);
    }
}
