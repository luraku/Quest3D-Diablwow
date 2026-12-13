//! Port de `hashlittle2` (algorithme lookup3 de Bob Jenkins, domaine public),
//! utilisé par CASC pour hasher les chemins de fichiers WoW (name_hash du
//! root) et pour l'assignation de bucket des `.idx` locaux.

fn mix(a: &mut u32, b: &mut u32, c: &mut u32) {
    *a = a.wrapping_sub(*c);
    *a ^= c.rotate_left(4);
    *c = c.wrapping_add(*b);
    *b = b.wrapping_sub(*a);
    *b ^= a.rotate_left(6);
    *a = a.wrapping_add(*c);
    *c = c.wrapping_sub(*b);
    *c ^= b.rotate_left(8);
    *b = b.wrapping_add(*a);
    *a = a.wrapping_sub(*c);
    *a ^= c.rotate_left(16);
    *c = c.wrapping_add(*b);
    *b = b.wrapping_sub(*a);
    *b ^= a.rotate_left(19);
    *a = a.wrapping_add(*c);
    *c = c.wrapping_sub(*b);
    *c ^= b.rotate_left(4);
    *b = b.wrapping_add(*a);
}

fn final_mix(a: &mut u32, b: &mut u32, c: &mut u32) {
    *c ^= *b;
    *c = c.wrapping_sub(b.rotate_left(14));
    *a ^= *c;
    *a = a.wrapping_sub(c.rotate_left(11));
    *b ^= *a;
    *b = b.wrapping_sub(a.rotate_left(25));
    *c ^= *b;
    *c = c.wrapping_sub(b.rotate_left(16));
    *a ^= *c;
    *a = a.wrapping_sub(c.rotate_left(4));
    *b ^= *a;
    *b = b.wrapping_sub(a.rotate_left(14));
    *c ^= *b;
    *c = c.wrapping_sub(b.rotate_left(24));
}

/// Retourne (hash64, hash32) pour `data`, avec des graines initiales à 0
/// (convention CASC pour le hash des chemins/clés).
pub fn hashlittle2(data: &[u8], seed_pc: u32, seed_pb: u32) -> (u32, u32) {
    let mut a = 0xdead_beef_u32
        .wrapping_add(u32::try_from(data.len()).unwrap_or(u32::MAX))
        .wrapping_add(seed_pc);
    let mut b = a;
    let mut c = a.wrapping_add(seed_pb);

    let mut k = data;
    if k.is_empty() {
        return (c, b);
    }

    while k.len() > 12 {
        a = a.wrapping_add(u32::from_le_bytes([k[0], k[1], k[2], k[3]]));
        b = b.wrapping_add(u32::from_le_bytes([k[4], k[5], k[6], k[7]]));
        c = c.wrapping_add(u32::from_le_bytes([k[8], k[9], k[10], k[11]]));
        mix(&mut a, &mut b, &mut c);
        k = &k[12..];
    }

    let n = k.len();
    if n == 0 {
        return (c, b);
    }
    let mut buf = [0u8; 12];
    buf[..n].copy_from_slice(k);
    if n > 8 {
        c = c.wrapping_add(u32::from_le_bytes([buf[8], buf[9], buf[10], 0]) & mask_for(n - 8));
    }
    if n > 4 {
        b = b.wrapping_add(u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]) & mask_for((n - 4).min(4)));
    }
    a = a.wrapping_add(u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) & mask_for(n.min(4)));

    final_mix(&mut a, &mut b, &mut c);
    (c, b)
}

fn mask_for(nbytes: usize) -> u32 {
    match nbytes {
        0 => 0,
        1 => 0x0000_00ff,
        2 => 0x0000_ffff,
        3 => 0x00ff_ffff,
        _ => 0xffff_ffff,
    }
}

/// Hash96 (name_hash) d'un chemin WoW : normalisé en majuscules, séparateurs
/// `\`, tel qu'attendu par CASC pour retrouver un fichier par son chemin
/// logique dans le root.
pub fn path_hash(path: &str) -> u64 {
    let normalized = path.to_uppercase().replace('/', "\\");
    let (pc, pb) = hashlittle2(normalized.as_bytes(), 0, 0);
    (u64::from(pc) << 32) | u64::from(pb)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashlittle2_known_vectors() {
        let (pc, pb) = hashlittle2(b"", 0, 0);
        assert_eq!(pc, 0xdead_beef);
        assert_eq!(pb, 0xdead_beef);

        let (pc, pb) = hashlittle2(b"Four score and seven years ago", 0, 0);
        assert_eq!(pc, 0x1777_0551);
        assert_eq!(pb, 0xce72_26e6);

        let (pc, pb) = hashlittle2(b"Four score and seven years ago", 1, 0);
        assert_eq!(pc, 0xcd62_8161);
        assert_eq!(pb, 0x6cbe_a4b3);
    }
}
