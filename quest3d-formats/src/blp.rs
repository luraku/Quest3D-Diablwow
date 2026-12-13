#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::io;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlpFormat {
    Dxt1,
    Dxt3,
    Dxt5,
    Rgba8,
}

#[derive(Debug, Clone)]
pub struct BlpImage {
    pub width: u32,
    pub height: u32,
    pub format: BlpFormat,
    /// Niveau 0 (blocs DXT bruts, ou RGBA8 pour les formats non compresses).
    pub mip_data: Vec<u8>,
    /// Nombre de niveaux lus dans le fichier (TSK-924 : toute la chaine, plus seulement le 0).
    pub num_mipmaps: usize,
    /// TSK-924 : les niveaux suivants (1..), dans le meme encodage que `mip_data`.
    pub niveaux_suivants: Vec<Vec<u8>>,
}

/// Dimensions d'un niveau de mipmap.
fn dimensions_du_niveau(width: u32, height: u32, niveau: usize) -> (u32, u32) {
    ((width >> niveau).max(1), (height >> niveau).max(1))
}

/// Taille en octets d'un niveau DXT (blocs 4x4 de 8 ou 16 octets).
pub fn taille_dxt(format: BlpFormat, w: u32, h: u32) -> usize {
    let blocs = (w as usize).div_ceil(4) * (h as usize).div_ceil(4);
    match format {
        BlpFormat::Dxt1 => blocs * 8,
        BlpFormat::Dxt3 | BlpFormat::Dxt5 => blocs * 16,
        BlpFormat::Rgba8 => (w as usize) * (h as usize) * 4,
    }
}

/// Niveaux presents dans l'en-tete : (offset, longueur) tant qu'ils sont non nuls et dans le fichier,
/// au plus jusqu'au niveau 1x1.
// TSK-1202 : `saturating_add` dans les bornes : dans le navigateur (wasm32, usize sur 32 bits) une somme
// decalage + longueur lue dans le fichier peut revenir a 0 et passer la garde, puis paniquer a la tranche.
fn niveaux_presents(offsets: &[u32; 16], lengths: &[u32; 16], data_len: usize, width: u32, height: u32) -> Vec<(usize, usize)> {
    let max = (32 - width.max(height).max(1).leading_zeros()) as usize; // log2 + 1 (16 -> 5 niveaux)
    let mut out = Vec::new();
    for i in 0..16.min(max.max(1)) {
        let (o, l) = (offsets[i] as usize, lengths[i] as usize);
        if o == 0 || l == 0 || o.saturating_add(l) > data_len {
            break;
        }
        out.push((o, l));
    }
    out
}

impl BlpImage {
    pub fn parse(data: &[u8]) -> io::Result<Self> {
        if data.len() < 148 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "Données BLP trop courtes"));
        }

        let magic = &data[0..4];
        if magic != b"BLP2" {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "Magic BLP2 invalide"));
        }

        let type_ = u32::from_le_bytes(data[4..8].try_into().unwrap());
        let encoding = data[8];
        let _alpha_depth = data[9];
        let alpha_type = data[10];
        let has_mips = data[11];
        let width = u32::from_le_bytes(data[12..16].try_into().unwrap());
        let height = u32::from_le_bytes(data[16..20].try_into().unwrap());

        let mut offsets = [0u32; 16];
        let mut lengths = [0u32; 16];

        for (i, o) in offsets.iter_mut().enumerate() {
            let start = 20 + i * 4;
            *o = u32::from_le_bytes(data[start..start + 4].try_into().unwrap());
        }
        for (i, l) in lengths.iter_mut().enumerate() {
            let start = 84 + i * 4;
            *l = u32::from_le_bytes(data[start..start + 4].try_into().unwrap());
        }

        let first_offset = offsets[0] as usize;
        let first_length = lengths[0] as usize;

        if first_offset.saturating_add(first_length) > data.len() {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "Offset de mipmap hors limites"));
        }

        // Format DXT
        if type_ == 1 && encoding == 2 {
            let format = match alpha_type {
                0 => BlpFormat::Dxt1,
                1 => BlpFormat::Dxt3,
                7 => BlpFormat::Dxt5,
                _ => BlpFormat::Dxt1,
            };

            let niveaux = if has_mips != 0 { niveaux_presents(&offsets, &lengths, data.len(), width, height) } else { vec![(first_offset, first_length)] };
            let mip_data = data[first_offset..first_offset + first_length].to_vec();
            let niveaux_suivants = niveaux.iter().skip(1).map(|&(o, l)| data[o..o + l].to_vec()).collect::<Vec<_>>();
            return Ok(Self {
                width,
                height,
                format,
                mip_data,
                num_mipmaps: 1 + niveaux_suivants.len(),
                niveaux_suivants,
            });
        }

        // Format Uncompressed BGRA
        if type_ == 1 && encoding == 3 {
            let bgra_vers_rgba = |raw_bgra: &[u8]| {
                let mut rgba = Vec::with_capacity(raw_bgra.len());
                for chunk in raw_bgra.as_chunks::<4>().0.iter() {
                    rgba.extend_from_slice(&[chunk[2], chunk[1], chunk[0], chunk[3]]);
                }
                rgba
            };
            let niveaux = if has_mips != 0 { niveaux_presents(&offsets, &lengths, data.len(), width, height) } else { vec![(first_offset, first_length)] };
            let mip_data = bgra_vers_rgba(&data[first_offset..first_offset + first_length]);
            let niveaux_suivants: Vec<Vec<u8>> = niveaux.iter().skip(1).map(|&(o, l)| bgra_vers_rgba(&data[o..o + l])).collect();
            return Ok(Self {
                width,
                height,
                format: BlpFormat::Rgba8,
                mip_data,
                num_mipmaps: 1 + niveaux_suivants.len(),
                niveaux_suivants,
            });
        }

        // Format Uncompressed Palettisé (256 couleurs)
        if type_ == 1 && encoding == 1 {
            let palette_start = 148;
            let palette_len = 256 * 4;
            if palette_start + palette_len > data.len() {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "Palette BLP tronquée"));
            }

            let mut palette = [[0u8; 3]; 256];
            for (i, chunk) in data[palette_start..palette_start + palette_len].as_chunks::<4>().0.iter().enumerate() {
                // Palette stockée en B-G-R-A -- le 4e octet n'est PAS l'alpha (il vaut
                // généralement 0/inutilisé) : l'alpha réel, quand il existe, est stocké
                // séparément juste après le bloc d'indices (voir plus bas).
                palette[i] = [chunk[2], chunk[1], chunk[0]];
            }

            // TSK-924 : chaque niveau de mipmap porte ses indices puis son alpha, comme le niveau 0.
            let decoder = |raw: &[u8], w: u32, h: u32| -> Vec<u8> {
                let pixel_count = (w as usize) * (h as usize);
                let alpha_base = pixel_count;
                let byte_at = |i: usize| -> u8 { raw.get(i).copied().unwrap_or(0) };
                let mut rgba = Vec::with_capacity(pixel_count * 4);
                for i in 0..pixel_count {
                    let idx = byte_at(i) as usize;
                    let [r, g, b] = palette[idx];
                    // TSK-367 : alpha_depth==0 signifie qu'il n'existe AUCUN canal alpha
                    // séparé dans le fichier -- l'image est alors entièrement opaque, quel
                    // que soit le contenu (généralement nul) du 4e octet de la palette.
                    // Cf. référence WoWee (blp_loader.cpp::decompressPalette).
                    let a = match _alpha_depth {
                        8 => byte_at(alpha_base + i),
                        4 => {
                            let byte = byte_at(alpha_base + i / 2);
                            let nibble = if i % 2 == 0 { byte & 0x0F } else { byte >> 4 };
                            nibble * 17
                        }
                        1 => {
                            let byte = byte_at(alpha_base + i / 8);
                            if (byte >> (i % 8)) & 1 != 0 { 255 } else { 0 }
                        }
                        _ => 255,
                    };
                    rgba.extend_from_slice(&[r, g, b, a]);
                }
                rgba
            };
            let niveaux = if has_mips != 0 { niveaux_presents(&offsets, &lengths, data.len(), width, height) } else { vec![(first_offset, first_length)] };
            let mip_data = decoder(&data[first_offset..first_offset + first_length], width, height);
            let niveaux_suivants: Vec<Vec<u8>> = niveaux
                .iter()
                .enumerate()
                .skip(1)
                .map(|(i, &(o, l))| {
                    let (w, h) = dimensions_du_niveau(width, height, i);
                    decoder(&data[o..o + l], w, h)
                })
                .collect();

            return Ok(Self {
                width,
                height,
                format: BlpFormat::Rgba8,
                mip_data,
                num_mipmaps: 1 + niveaux_suivants.len(),
                niveaux_suivants,
            });
        }

        Err(io::Error::new(io::ErrorKind::InvalidData, format!("Format BLP non supporté : type={type_} enc={encoding} alpha_type={alpha_type}")))
    }

    /// Décode l'image BLP en un buffer d'octets RGBA8 brut (largeur * hauteur * 4 octets).
    pub fn decode_rgba8(&self) -> Vec<u8> {
        decoder_rgba8(self.format, self.width, self.height, &self.mip_data)
    }

    /// TSK-924 : donnees d'un niveau (0 = `mip_data`).
    pub fn niveau(&self, i: usize) -> Option<&[u8]> {
        if i == 0 { Some(&self.mip_data) } else { self.niveaux_suivants.get(i - 1).map(|v| v.as_slice()) }
    }

    /// TSK-924 : la chaine DXT complete telle que le GPU l'attend (niveaux concatenes, chacun a
    /// sa taille exacte de blocs ; un niveau trop court est complete de zeros) et son nombre de
    /// niveaux. `None` pour un BLP non compresse ou dont le niveau 0 n'est pas multiple de 4.
    pub fn chaine_compressee(&self) -> Option<(Vec<u8>, u32)> {
        if self.format == BlpFormat::Rgba8 || !self.width.is_multiple_of(4) || !self.height.is_multiple_of(4) {
            return None;
        }
        let mut sortie = Vec::new();
        let mut n = 0u32;
        for i in 0..self.num_mipmaps {
            let Some(brut) = self.niveau(i) else { break };
            let (w, h) = dimensions_du_niveau(self.width, self.height, i);
            let attendu = taille_dxt(self.format, w, h);
            sortie.extend_from_slice(&brut[..brut.len().min(attendu)]);
            sortie.resize(sortie.len() + attendu.saturating_sub(brut.len()), 0);
            n += 1;
        }
        Some((sortie, n.max(1)))
    }

    /// TSK-924 : la chaine RGBA8 complete (niveaux du fichier decodes, puis generes par moyenne
    /// 2x2 jusqu'a 1x1) et son nombre de niveaux.
    pub fn chaine_rgba8(&self) -> (Vec<u8>, u32) {
        let mut sortie = Vec::new();
        let mut precedent: Vec<u8> = Vec::new();
        let (mut w, mut h) = (self.width.max(1), self.height.max(1));
        let mut n = 0u32;
        loop {
            let niveau = match self.niveau(n as usize) {
                Some(brut) if brut.len() >= taille_dxt(self.format, w, h) || self.format != BlpFormat::Rgba8 => {
                    decoder_rgba8(self.format, w, h, brut)
                }
                _ => reduire_de_moitie(&precedent, w * 2, h * 2, w, h),
            };
            sortie.extend_from_slice(&niveau);
            n += 1;
            if w == 1 && h == 1 {
                break;
            }
            precedent = niveau;
            w = (w / 2).max(1);
            h = (h / 2).max(1);
        }
        (sortie, n)
    }
}

/// Moyenne 2x2 d'un niveau RGBA8 `(sw, sh)` vers `(dw, dh)` (une dimension deja a 1 est repetee).
fn reduire_de_moitie(src: &[u8], sw: u32, sh: u32, dw: u32, dh: u32) -> Vec<u8> {
    let (sw, sh) = (sw.max(1) as usize, sh.max(1) as usize);
    let mut dst = Vec::with_capacity((dw * dh * 4) as usize);
    for y in 0..dh as usize {
        for x in 0..dw as usize {
            let mut somme = [0u32; 4];
            let mut compte = 0u32;
            for (dy, dx) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                let (sx, sy) = (2 * x + dx, 2 * y + dy);
                if sx < sw && sy < sh {
                    let o = (sy * sw + sx) * 4;
                    if o + 4 <= src.len() {
                        for c in 0..4 {
                            somme[c] += src[o + c] as u32;
                        }
                        compte += 1;
                    }
                }
            }
            let compte = compte.max(1);
            dst.extend_from_slice(&[(somme[0] / compte) as u8, (somme[1] / compte) as u8, (somme[2] / compte) as u8, (somme[3] / compte) as u8]);
        }
    }
    dst
}

/// Décode un niveau en RGBA8 (largeur * hauteur * 4 octets).
pub fn decoder_rgba8(format: BlpFormat, width: u32, height: u32, mip_data: &[u8]) -> Vec<u8> {
    {
        let w = width as usize;
        let h = height as usize;
        let mut rgba = vec![0u8; w * h * 4];

        match format {
            BlpFormat::Rgba8 => {
                let copy_len = rgba.len().min(mip_data.len());
                rgba[..copy_len].copy_from_slice(&mip_data[..copy_len]);
            }
            BlpFormat::Dxt1 => {
                let blocks_x = w.div_ceil(4);
                let blocks_y = h.div_ceil(4);
                let mut block_offset = 0;

                for by in 0..blocks_y {
                    for bx in 0..blocks_x {
                        if block_offset + 8 > mip_data.len() {
                            break;
                        }
                        let block = &mip_data[block_offset..block_offset + 8];
                        block_offset += 8;

                        let c0 = u16::from_le_bytes([block[0], block[1]]);
                        let c1 = u16::from_le_bytes([block[2], block[3]]);
                        let bits = u32::from_le_bytes([block[4], block[5], block[6], block[7]]);

                        let [r0, g0, b0] = unpack_565(c0);
                        let [r1, g1, b1] = unpack_565(c1);

                        let mut colors = [[0u8; 4]; 4];
                        colors[0] = [r0, g0, b0, 255];
                        colors[1] = [r1, g1, b1, 255];
                        if c0 > c1 {
                            colors[2] = [
                                ((2 * r0 as u32 + r1 as u32) / 3) as u8,
                                ((2 * g0 as u32 + g1 as u32) / 3) as u8,
                                ((2 * b0 as u32 + b1 as u32) / 3) as u8,
                                255,
                            ];
                            colors[3] = [
                                ((r0 as u32 + 2 * r1 as u32) / 3) as u8,
                                ((g0 as u32 + 2 * g1 as u32) / 3) as u8,
                                ((b0 as u32 + 2 * b1 as u32) / 3) as u8,
                                255,
                            ];
                        } else {
                            colors[2] = [
                                ((r0 as u32 + r1 as u32) / 2) as u8,
                                ((g0 as u32 + g1 as u32) / 2) as u8,
                                ((b0 as u32 + b1 as u32) / 2) as u8,
                                255,
                            ];
                            colors[3] = [0, 0, 0, 0];
                        }

                        for py in 0..4 {
                            let y = by * 4 + py;
                            if y >= h {
                                continue;
                            }
                            for px in 0..4 {
                                let x = bx * 4 + px;
                                if x >= w {
                                    continue;
                                }
                                let pixel_idx = py * 4 + px;
                                let code = ((bits >> (pixel_idx * 2)) & 0x03) as usize;
                                let color = colors[code];
                                let out_idx = (y * w + x) * 4;
                                rgba[out_idx..out_idx + 4].copy_from_slice(&color);
                            }
                        }
                    }
                }
            }
            BlpFormat::Dxt3 => {
                let blocks_x = w.div_ceil(4);
                let blocks_y = h.div_ceil(4);
                let mut block_offset = 0;

                for by in 0..blocks_y {
                    for bx in 0..blocks_x {
                        if block_offset + 16 > mip_data.len() {
                            break;
                        }
                        let alpha_bytes = &mip_data[block_offset..block_offset + 8];
                        let color_bytes = &mip_data[block_offset + 8..block_offset + 16];
                        block_offset += 16;

                        let c0 = u16::from_le_bytes([color_bytes[0], color_bytes[1]]);
                        let c1 = u16::from_le_bytes([color_bytes[2], color_bytes[3]]);
                        let bits = u32::from_le_bytes([color_bytes[4], color_bytes[5], color_bytes[6], color_bytes[7]]);

                        let [r0, g0, b0] = unpack_565(c0);
                        let [r1, g1, b1] = unpack_565(c1);

                        let mut colors = [[0u8; 3]; 4];
                        colors[0] = [r0, g0, b0];
                        colors[1] = [r1, g1, b1];
                        colors[2] = [
                            ((2 * r0 as u32 + r1 as u32) / 3) as u8,
                            ((2 * g0 as u32 + g1 as u32) / 3) as u8,
                            ((2 * b0 as u32 + b1 as u32) / 3) as u8,
                        ];
                        colors[3] = [
                            ((r0 as u32 + 2 * r1 as u32) / 3) as u8,
                            ((g0 as u32 + 2 * g1 as u32) / 3) as u8,
                            ((b0 as u32 + 2 * b1 as u32) / 3) as u8,
                        ];

                        for py in 0..4 {
                            let y = by * 4 + py;
                            if y >= h {
                                continue;
                            }
                            for px in 0..4 {
                                let x = bx * 4 + px;
                                if x >= w {
                                    continue;
                                }
                                let pixel_idx = py * 4 + px;
                                let byte_idx = pixel_idx / 2;
                                let nibble = if pixel_idx % 2 == 0 {
                                    alpha_bytes[byte_idx] & 0x0F
                                } else {
                                    (alpha_bytes[byte_idx] >> 4) & 0x0F
                                };
                                let alpha = (nibble << 4) | nibble;

                                let code = ((bits >> (pixel_idx * 2)) & 0x03) as usize;
                                let color = colors[code];
                                let out_idx = (y * w + x) * 4;
                                rgba[out_idx] = color[0];
                                rgba[out_idx + 1] = color[1];
                                rgba[out_idx + 2] = color[2];
                                rgba[out_idx + 3] = alpha;
                            }
                        }
                    }
                }
            }
            BlpFormat::Dxt5 => {
                let blocks_x = w.div_ceil(4);
                let blocks_y = h.div_ceil(4);
                let mut block_offset = 0;

                for by in 0..blocks_y {
                    for bx in 0..blocks_x {
                        if block_offset + 16 > mip_data.len() {
                            break;
                        }
                        let a0 = mip_data[block_offset];
                        let a1 = mip_data[block_offset + 1];
                        let alpha_bits_raw = [
                            mip_data[block_offset + 2],
                            mip_data[block_offset + 3],
                            mip_data[block_offset + 4],
                            mip_data[block_offset + 5],
                            mip_data[block_offset + 6],
                            mip_data[block_offset + 7],
                            0,
                            0,
                        ];
                        let alpha_bits = u64::from_le_bytes(alpha_bits_raw);

                        let mut alpha_table = [0u8; 8];
                        alpha_table[0] = a0;
                        alpha_table[1] = a1;
                        if a0 > a1 {
                            for i in 1..=6 {
                                alpha_table[i + 1] = (((7 - i) as u32 * a0 as u32 + i as u32 * a1 as u32) / 7) as u8;
                            }
                        } else {
                            for i in 1..=4 {
                                alpha_table[i + 1] = (((5 - i) as u32 * a0 as u32 + i as u32 * a1 as u32) / 5) as u8;
                            }
                            alpha_table[6] = 0;
                            alpha_table[7] = 255;
                        }

                        let color_bytes = &mip_data[block_offset + 8..block_offset + 16];
                        block_offset += 16;

                        let c0 = u16::from_le_bytes([color_bytes[0], color_bytes[1]]);
                        let c1 = u16::from_le_bytes([color_bytes[2], color_bytes[3]]);
                        let bits = u32::from_le_bytes([color_bytes[4], color_bytes[5], color_bytes[6], color_bytes[7]]);

                        let [r0, g0, b0] = unpack_565(c0);
                        let [r1, g1, b1] = unpack_565(c1);

                        let mut colors = [[0u8; 3]; 4];
                        colors[0] = [r0, g0, b0];
                        colors[1] = [r1, g1, b1];
                        colors[2] = [
                            ((2 * r0 as u32 + r1 as u32) / 3) as u8,
                            ((2 * g0 as u32 + g1 as u32) / 3) as u8,
                            ((2 * b0 as u32 + b1 as u32) / 3) as u8,
                        ];
                        colors[3] = [
                            ((r0 as u32 + 2 * r1 as u32) / 3) as u8,
                            ((g0 as u32 + 2 * g1 as u32) / 3) as u8,
                            ((b0 as u32 + 2 * b1 as u32) / 3) as u8,
                        ];

                        for py in 0..4 {
                            let y = by * 4 + py;
                            if y >= h {
                                continue;
                            }
                            for px in 0..4 {
                                let x = bx * 4 + px;
                                if x >= w {
                                    continue;
                                }
                                let pixel_idx = py * 4 + px;
                                let a_idx = ((alpha_bits >> (pixel_idx * 3)) & 0x07) as usize;
                                let alpha = alpha_table[a_idx];

                                let code = ((bits >> (pixel_idx * 2)) & 0x03) as usize;
                                let color = colors[code];
                                let out_idx = (y * w + x) * 4;
                                rgba[out_idx] = color[0];
                                rgba[out_idx + 1] = color[1];
                                rgba[out_idx + 2] = color[2];
                                rgba[out_idx + 3] = alpha;
                            }
                        }
                    }
                }
            }
        }

        rgba
    }
}

fn unpack_565(c: u16) -> [u8; 3] {
    let r = ((c >> 11) & 0x1F) as u8;
    let g = ((c >> 5) & 0x3F) as u8;
    let b = (c & 0x1F) as u8;
    [
        (r << 3) | (r >> 2),
        (g << 2) | (g >> 4),
        (b << 3) | (b >> 2),
    ]
}

/// TSK-969 : encode une image RGBA8 en BLP2 non compresse (type 1, encodage 3, BGRA, alpha 8 bits)
/// avec sa chaine de mipmaps (moyenne de bloc 2x2) jusqu'a 1x1 ou 16 niveaux.
pub fn encoder_blp_rgba(rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
    let mut niveaux: Vec<(u32, u32, Vec<u8>)> = Vec::new();
    let (mut w, mut h, mut courant) = (width.max(1), height.max(1), rgba.to_vec());
    loop {
        niveaux.push((w, h, courant.clone()));
        if (w == 1 && h == 1) || niveaux.len() == 16 {
            break;
        }
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let mut suivant = vec![0u8; (nw * nh * 4) as usize];
        for y in 0..nh {
            for x in 0..nw {
                let mut somme = [0u32; 4];
                let mut n = 0u32;
                for dy in 0..2u32 {
                    for dx in 0..2u32 {
                        let (sx, sy) = ((x * 2 + dx).min(w - 1), (y * 2 + dy).min(h - 1));
                        let i = ((sy * w + sx) * 4) as usize;
                        if i + 3 < courant.len() {
                            for c in 0..4 {
                                somme[c] += u32::from(courant[i + c]);
                            }
                            n += 1;
                        }
                    }
                }
                let o = ((y * nw + x) * 4) as usize;
                for c in 0..4 {
                    suivant[o + c] = (somme[c] / n.max(1)) as u8;
                }
            }
        }
        w = nw;
        h = nh;
        courant = suivant;
    }
    let mut sortie = vec![0u8; 148];
    sortie[0..4].copy_from_slice(b"BLP2");
    sortie[4..8].copy_from_slice(&1u32.to_le_bytes());
    sortie[8] = 3; // non compresse
    sortie[9] = 8; // alpha sur 8 bits
    sortie[10] = 8;
    sortie[11] = 1; // mipmaps
    sortie[12..16].copy_from_slice(&width.max(1).to_le_bytes());
    sortie[16..20].copy_from_slice(&height.max(1).to_le_bytes());
    for (i, (_, _, px)) in niveaux.iter().enumerate() {
        let offset = sortie.len() as u32;
        let longueur = px.len() as u32;
        sortie[20 + i * 4..24 + i * 4].copy_from_slice(&offset.to_le_bytes());
        sortie[84 + i * 4..88 + i * 4].copy_from_slice(&longueur.to_le_bytes());
        for p in px.as_chunks::<4>().0.iter() {
            sortie.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
        }
    }
    sortie
}

/// Décode un buffer BLP brut en RGBA8 décompressé avec ses dimensions (rgba_bytes, width, height).
pub fn decode_blp(data: &[u8]) -> io::Result<(Vec<u8>, u32, u32)> {
    let img = BlpImage::parse(data)?;
    let rgba = img.decode_rgba8();
    Ok((rgba, img.width, img.height))
}

#[cfg(test)]
mod tests_mipmaps {
    use super::*;

    /// En-tete BLP2 DXT1 synthetique avec `niveaux` niveaux de blocs (8 octets par bloc 4x4).
    fn blp_dxt1(width: u32, height: u32, niveaux: usize) -> Vec<u8> {
        let mut d = vec![0u8; 148];
        d[0..4].copy_from_slice(b"BLP2");
        d[4..8].copy_from_slice(&1u32.to_le_bytes()); // type
        d[8] = 2; // encoding DXT
        d[9] = 0; // alpha_depth
        d[10] = 0; // alpha_type -> DXT1
        d[11] = if niveaux > 1 { 1 } else { 0 };
        d[12..16].copy_from_slice(&width.to_le_bytes());
        d[16..20].copy_from_slice(&height.to_le_bytes());
        let mut corps: Vec<u8> = Vec::new();
        for i in 0..niveaux {
            let (w, h) = dimensions_du_niveau(width, height, i);
            let taille = taille_dxt(BlpFormat::Dxt1, w, h);
            let offset = 148 + corps.len();
            d[20 + i * 4..24 + i * 4].copy_from_slice(&(offset as u32).to_le_bytes());
            d[84 + i * 4..88 + i * 4].copy_from_slice(&(taille as u32).to_le_bytes());
            corps.extend(std::iter::repeat_n(i as u8 + 1, taille));
        }
        d.extend(corps);
        d
    }

    #[test]
    fn la_chaine_dxt_garde_chaque_niveau_a_sa_taille() {
        let blp = BlpImage::parse(&blp_dxt1(16, 8, 5)).unwrap();
        assert_eq!(blp.num_mipmaps, 5);
        let (donnees, n) = blp.chaine_compressee().unwrap();
        // 16x8 : 8 blocs ; 8x4 : 2 ; 4x2 : 1 ; 2x1 : 1 ; 1x1 : 1 -> 13 blocs de 8 octets.
        assert_eq!((donnees.len(), n), (13 * 8, 5));
        assert_eq!(donnees[0], 1);
        assert_eq!(donnees[8 * 8], 2);
    }

    #[test]
    fn un_niveau_absent_est_complete_et_la_chaine_rgba_descend_jusqu_a_un_pixel() {
        let blp = BlpImage::parse(&blp_dxt1(8, 8, 1)).unwrap();
        assert_eq!(blp.num_mipmaps, 1);
        let (_, n) = blp.chaine_compressee().unwrap();
        assert_eq!(n, 1);
        let (rgba, niveaux) = blp.chaine_rgba8();
        // 8x8 + 4x4 + 2x2 + 1x1 pixels.
        assert_eq!((rgba.len(), niveaux), ((64 + 16 + 4 + 1) * 4, 4));
    }

    #[test]
    fn un_blp_de_deux_pixels_n_a_pas_de_chaine_compressee() {
        let blp = BlpImage::parse(&blp_dxt1(2, 2, 1)).unwrap();
        assert!(blp.chaine_compressee().is_none());
        assert_eq!(blp.chaine_rgba8().1, 2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_mpq::MpqSet;
    use std::path::Path;

    /// TSK-367 : les BLP paletisés de peau/visage de personnage (`type=1 encoding=1`)
    /// ont `alpha_depth=0` -- pas de canal alpha séparé -- mais le 4e octet de chaque
    /// entrée de palette (habituellement nul/inutilisé) était lu à tort comme l'alpha
    /// réel, rendant chaque pixel transparent et faisant sauter tout le blit de la
    /// peau/du visage dans `blend_texture_rect` (canevas composite resté noir).
    /// Cf. référence WoWee (`blp_loader.cpp::decompressPalette`) : alpha_depth==0 =>
    /// entièrement opaque, quel que soit le contenu de la palette.
    #[test]
    fn paletted_blp_with_zero_alpha_depth_decodes_fully_opaque() {
        let possible_dirs = [
            quest3d_mpq::chemin_du_client_de_test(),
            &quest3d_mpq::wow("Client/Data"),
        ];
        let mut base_dir = None;
        for dir in possible_dirs {
            if Path::new(dir).existe() {
                base_dir = Some(dir);
                break;
            }
        }
        let Some(data_dir) = base_dir else {
            eprintln!("Dossier WotLK non trouvé, test ignoré");
            return;
        };
        let enus_dir = format!("{}/enUS", data_dir);
        let mpq_set = MpqSet::open(data_dir, &[enus_dir]).expect("Ouverture MpqSet WotLK");

        let bytes = mpq_set
            .read(r"Character\Troll\Female\TrollFemaleSkin00_05.blp")
            .expect("TrollFemaleSkin00_05.blp introuvable");
        assert_eq!(bytes[8], 1, "encoding attendu = 1 (paletisé)");
        assert_eq!(bytes[9], 0, "alpha_depth attendu = 0 (pas de canal alpha séparé)");

        let img = BlpImage::parse(&bytes).expect("parse BLP paletisé");
        let rgba = img.decode_rgba8();
        assert!(
            rgba.as_chunks::<4>().0.iter().all(|px| px[3] == 255),
            "un BLP paletisé sans canal alpha doit décoder en pixels entièrement opaques"
        );
    }
}

