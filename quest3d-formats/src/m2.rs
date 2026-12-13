//! Décodeur binaire M2 (MD20/MD21) et Skin WotLK 3.3.5a pour Quest3D.
//! TSK-229 : Parsing complet des en-têtes, sommets skinnés, textures, matériaux,
//! séquences d'animations, os, maillages de collision et géométries de rendu.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::collections::HashMap;
use std::io;

/// Référence à un tableau dynamique dans les fichiers binaires M2 / Skin (count + offset).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct M2Array {
    pub count: u32,
    pub offset: u32,
}

impl M2Array {
    pub fn read(data: &[u8], offset: usize) -> Option<Self> {
        if offset + 8 > data.len() {
            return None;
        }
        let count = u32::from_le_bytes(data[offset..offset + 4].try_into().ok()?);
        let offset = u32::from_le_bytes(data[offset + 4..offset + 8].try_into().ok()?);
        Some(Self { count, offset })
    }

    pub fn get_slice<'a>(&self, data: &'a [u8], item_size: usize) -> Option<&'a [u8]> {
        let start = self.offset as usize;
        let len = (self.count as usize).checked_mul(item_size)?;
        if start.checked_add(len)? > data.len() {
            return None;
        }
        Some(&data[start..start + len])
    }
}

/// Boîte englobante alignée sur les axes (AABB).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct M2BoundingBox {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl M2BoundingBox {
    pub fn parse(bytes: &[u8]) -> Self {
        if bytes.len() < 24 {
            return Self::default();
        }
        Self {
            min: [
                f32::from_le_bytes(bytes[0..4].try_into().unwrap()),
                f32::from_le_bytes(bytes[4..8].try_into().unwrap()),
                f32::from_le_bytes(bytes[8..12].try_into().unwrap()),
            ],
            max: [
                f32::from_le_bytes(bytes[12..16].try_into().unwrap()),
                f32::from_le_bytes(bytes[16..20].try_into().unwrap()),
                f32::from_le_bytes(bytes[20..24].try_into().unwrap()),
            ],
        }
    }
}

/// Sommet M2 WotLK 3.3.5a (48 octets).
/// Layout : position [f32; 3], bone_weights [u8; 4], bone_indices [u8; 4], normal [f32; 3], uv [f32; 2], uv2 [f32; 2].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct M2Vertex {
    pub position: [f32; 3],
    pub bone_weights: [u8; 4],
    pub bone_indices: [u8; 4],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub uv2: [f32; 2],
}

impl M2Vertex {
    pub const SIZE: usize = 48;

    pub fn parse(bytes: &[u8]) -> Self {
        let position = [
            f32::from_le_bytes(bytes[0..4].try_into().unwrap()),
            f32::from_le_bytes(bytes[4..8].try_into().unwrap()),
            f32::from_le_bytes(bytes[8..12].try_into().unwrap()),
        ];
        let bone_weights = [bytes[12], bytes[13], bytes[14], bytes[15]];
        let bone_indices = [bytes[16], bytes[17], bytes[18], bytes[19]];
        let normal = [
            f32::from_le_bytes(bytes[20..24].try_into().unwrap()),
            f32::from_le_bytes(bytes[24..28].try_into().unwrap()),
            f32::from_le_bytes(bytes[28..32].try_into().unwrap()),
        ];
        let uv = [
            f32::from_le_bytes(bytes[32..36].try_into().unwrap()),
            f32::from_le_bytes(bytes[36..40].try_into().unwrap()),
        ];
        let uv2 = [
            f32::from_le_bytes(bytes[40..44].try_into().unwrap()),
            f32::from_le_bytes(bytes[44..48].try_into().unwrap()),
        ];

        Self {
            position,
            bone_weights,
            bone_indices,
            normal,
            uv,
            uv2,
        }
    }
}

/// Mode de fusion (blending mode) pour le rendu des matériaux M2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlendingMode {
    Opaque,
    AlphaTesting,
    AlphaBlend,
    Additive,
    Modulate,
    Modulate2x,
    BlendAdd,
    Unknown(u16),
}

impl From<u16> for BlendingMode {
    fn from(val: u16) -> Self {
        // TSK-1033 : valeurs du client (`GxBlend` : 0 Opaque, 1 AlphaKey, 2 Alpha, 3 NoAlphaAdd,
        // 4 Add, 5 Mod, 6 Mod2x ; table de WoWee `m2_blend_mode.hpp`). 4 a 6 etaient decales d'un
        // rang : les lueurs additives (4) partaient en multiplication et s'affichaient en plans noirs
        // (yeux des orcs, TSK-367 ; lueurs des scenes d'avant-jeu, TSK-1031).
        match val {
            0 => BlendingMode::Opaque,
            1 => BlendingMode::AlphaTesting,
            2 => BlendingMode::AlphaBlend,
            3 => BlendingMode::Additive,
            4 => BlendingMode::BlendAdd,
            5 => BlendingMode::Modulate,
            6 => BlendingMode::Modulate2x,
            other => BlendingMode::Unknown(other),
        }
    }
}

/// Drapeaux de rendu / Matériau M2 (4 octets).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct M2RenderFlags {
    pub flags: u16,
    pub blending_mode: u16,
}

impl M2RenderFlags {
    pub const SIZE: usize = 4;

    pub fn parse(bytes: &[u8]) -> Self {
        Self {
            flags: u16::from_le_bytes(bytes[0..2].try_into().unwrap()),
            blending_mode: u16::from_le_bytes(bytes[2..4].try_into().unwrap()),
        }
    }

    pub fn mode(&self) -> BlendingMode {
        BlendingMode::from(self.blending_mode)
    }

    pub fn is_unlit(&self) -> bool {
        self.flags & 0x01 != 0
    }

    pub fn is_unfogged(&self) -> bool {
        self.flags & 0x02 != 0
    }

    pub fn is_two_sided(&self) -> bool {
        self.flags & 0x04 != 0
    }

    pub fn is_billboard(&self) -> bool {
        self.flags & 0x08 != 0
    }

    pub fn disable_z_buffer(&self) -> bool {
        self.flags & 0x10 != 0
    }
}

/// Définition d'une texture M2 (16 octets).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct M2Texture {
    pub texture_type: u32,
    pub flags: u32,
    pub filename: String,
}

/// TSK-982 : parcourt les chunks (magic 4 octets + taille u32) qui suivent `MD21` ; rend les
/// FileDataID des `.skin` (`SFID`, les `num_skins` premiers) et des textures (`TXID`).
pub fn lire_les_chunks_md21(data: &[u8], num_skins: usize) -> (Vec<u32>, Vec<u32>) {
    let (mut skins, mut textures) = (Vec::new(), Vec::new());
    let mut pos = 0usize;
    while pos + 8 <= data.len() {
        let magic = &data[pos..pos + 4];
        let taille = u32::from_le_bytes(data[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let corps = match data.get(pos + 8..pos + 8 + taille) {
            Some(c) => c,
            None => break,
        };
        let ids = |c: &[u8]| c.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect::<Vec<u32>>();
        match magic {
            b"SFID" => {
                skins = ids(corps);
                if num_skins > 0 {
                    skins.truncate(num_skins);
                }
            }
            b"TXID" => textures = ids(corps),
            _ => {}
        }
        pos += 8 + taille;
    }
    (skins, textures)
}

impl M2Texture {
    pub const SIZE: usize = 16;

    pub fn parse(bytes: &[u8], full_m2_data: &[u8]) -> Self {
        let texture_type = u32::from_le_bytes(bytes[0..4].try_into().unwrap());
        let flags = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
        let filename_arr = M2Array::read(bytes, 8).unwrap_or_default();
        let filename = read_m2_string(full_m2_data, filename_arr);
        Self {
            texture_type,
            flags,
            filename,
        }
    }
}

/// Piste d'animation M2 générique (20 octets).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct M2Track {
    pub interpolation_type: u16,
    pub global_sequence: i16,
    pub timestamps: M2Array,
    pub values: M2Array,
}

impl M2Track {
    pub const SIZE: usize = 20;
    /// TSK-367 : taille vanilla/BC (`version <= 263`) -- deux `uint32` (`nRanges`/`ofsRanges`,
    /// tableau de plages par séquence) s'intercalent entre l'en-tête et les tableaux
    /// timestamps/values, absents en WotLK+ -- cf. WoWee `M2TrackDiskVanilla`.
    pub const SIZE_LEGACY: usize = 28;

    pub fn parse(bytes: &[u8]) -> Self {
        Self {
            interpolation_type: u16::from_le_bytes(bytes[0..2].try_into().unwrap()),
            global_sequence: i16::from_le_bytes(bytes[2..4].try_into().unwrap()),
            timestamps: M2Array::read(bytes, 4).unwrap_or_default(),
            values: M2Array::read(bytes, 12).unwrap_or_default(),
        }
    }

    pub fn parse_legacy(bytes: &[u8]) -> Self {
        Self {
            interpolation_type: u16::from_le_bytes(bytes[0..2].try_into().unwrap()),
            global_sequence: i16::from_le_bytes(bytes[2..4].try_into().unwrap()),
            timestamps: M2Array::read(bytes, 12).unwrap_or_default(),
            values: M2Array::read(bytes, 20).unwrap_or_default(),
        }
    }
}

/// Séquence d'animation M2 (64 octets).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct M2Sequence {
    pub id: u16,
    pub sub_id: u16,
    pub duration: u32,
    pub move_speed: f32,
    pub flags: u32,
    pub frequency: i16,
    pub replay_min: u32,
    pub replay_max: u32,
    pub blend_time: u32,
    pub bounds: M2BoundingBox,
    pub bound_radius: f32,
    pub next_animation: i16,
    pub alias_next: u16,
}

impl M2Sequence {
    pub const SIZE: usize = 64;

    pub fn parse(bytes: &[u8]) -> Self {
        Self {
            id: u16::from_le_bytes(bytes[0..2].try_into().unwrap()),
            sub_id: u16::from_le_bytes(bytes[2..4].try_into().unwrap()),
            duration: u32::from_le_bytes(bytes[4..8].try_into().unwrap()),
            move_speed: f32::from_le_bytes(bytes[8..12].try_into().unwrap()),
            flags: u32::from_le_bytes(bytes[12..16].try_into().unwrap()),
            frequency: i16::from_le_bytes(bytes[16..18].try_into().unwrap()),
            replay_min: u32::from_le_bytes(bytes[20..24].try_into().unwrap()),
            replay_max: u32::from_le_bytes(bytes[24..28].try_into().unwrap()),
            blend_time: u32::from_le_bytes(bytes[28..32].try_into().unwrap()),
            bounds: M2BoundingBox::parse(&bytes[32..56]),
            bound_radius: f32::from_le_bytes(bytes[56..60].try_into().unwrap()),
            next_animation: i16::from_le_bytes(bytes[60..62].try_into().unwrap()),
            alias_next: u16::from_le_bytes(bytes[62..64].try_into().unwrap()),
        }
    }
}

/// Définition d'un os / bone M2 (88 octets).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct M2Bone {
    pub key_bone_id: i32,
    pub flags: u32,
    pub parent_bone: i16,
    pub submesh_id: u16,
    pub u_dist: u16,
    pub u_dist2: u16,
    pub translation: M2Track,
    pub rotation: M2Track,
    pub scale: M2Track,
    pub pivot: [f32; 3],
}

impl M2Bone {
    pub const SIZE: usize = 88;
    /// TSK-367 : taille vanilla/BC (`version <= 263`) -- pas de `boneNameCRC`
    /// (remplacé ici par `u_dist`/`u_dist2` en WotLK+) et pistes `M2Track` de 28
    /// octets au lieu de 20 -- cf. WoWee `M2BoneDiskVanilla`. Parser un M2 vanilla
    /// avec le layout WotLK produisait des pivots/pistes désynchronisés dès le
    /// deuxième os, d'où l'explosion géométrique du squelette skinné ("origami").
    pub const SIZE_LEGACY: usize = 108;

    pub fn parse(bytes: &[u8]) -> Self {
        Self {
            key_bone_id: i32::from_le_bytes(bytes[0..4].try_into().unwrap()),
            flags: u32::from_le_bytes(bytes[4..8].try_into().unwrap()),
            parent_bone: i16::from_le_bytes(bytes[8..10].try_into().unwrap()),
            submesh_id: u16::from_le_bytes(bytes[10..12].try_into().unwrap()),
            u_dist: u16::from_le_bytes(bytes[12..14].try_into().unwrap()),
            u_dist2: u16::from_le_bytes(bytes[14..16].try_into().unwrap()),
            translation: M2Track::parse(&bytes[16..36]),
            rotation: M2Track::parse(&bytes[36..56]),
            scale: M2Track::parse(&bytes[56..76]),
            pivot: [
                f32::from_le_bytes(bytes[76..80].try_into().unwrap()),
                f32::from_le_bytes(bytes[80..84].try_into().unwrap()),
                f32::from_le_bytes(bytes[84..88].try_into().unwrap()),
            ],
        }
    }

    pub fn parse_legacy(bytes: &[u8]) -> Self {
        Self {
            key_bone_id: i32::from_le_bytes(bytes[0..4].try_into().unwrap()),
            flags: u32::from_le_bytes(bytes[4..8].try_into().unwrap()),
            parent_bone: i16::from_le_bytes(bytes[8..10].try_into().unwrap()),
            submesh_id: u16::from_le_bytes(bytes[10..12].try_into().unwrap()),
            u_dist: 0,
            u_dist2: 0,
            translation: M2Track::parse_legacy(&bytes[12..40]),
            rotation: M2Track::parse_legacy(&bytes[40..68]),
            scale: M2Track::parse_legacy(&bytes[68..96]),
            pivot: [
                f32::from_le_bytes(bytes[96..100].try_into().unwrap()),
                f32::from_le_bytes(bytes[100..104].try_into().unwrap()),
                f32::from_le_bytes(bytes[104..108].try_into().unwrap()),
            ],
        }
    }
}

/// Point d'attachement M2 (armes, boucliers, effets de sorts) (40 octets).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct M2Attachment {
    pub id: u32,
    pub bone: u16,
    pub unknown: u16,
    pub position: [f32; 3],
    pub animate_attached: M2Track,
}

impl M2Attachment {
    pub const SIZE: usize = 40;

    pub fn parse(bytes: &[u8]) -> Self {
        Self {
            id: u32::from_le_bytes(bytes[0..4].try_into().unwrap()),
            bone: u16::from_le_bytes(bytes[4..6].try_into().unwrap()),
            unknown: u16::from_le_bytes(bytes[6..8].try_into().unwrap()),
            position: [
                f32::from_le_bytes(bytes[8..12].try_into().unwrap()),
                f32::from_le_bytes(bytes[12..16].try_into().unwrap()),
                f32::from_le_bytes(bytes[16..20].try_into().unwrap()),
            ],
            animate_attached: M2Track::parse(&bytes[20..40]),
        }
    }
}

/// TSK-1033 : valeur d'une piste M2 3.3.5a (`interp u16 | seq globale i16 | horodatages (n,ofs) |
/// valeurs (n,ofs)`, un sous-tableau par sequence) quand elle n'a qu'une cle en tout ; `None` si
/// elle est animee, vide ou hors du fichier.
fn valeur_statique(d: &[u8], o: usize, taille: usize) -> Option<&[u8]> {
    let lire = |p: usize| d.get(p..p + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize);
    let (n_seq, o_seq) = (lire(o + 12)?, lire(o + 16)?);
    let mut valeur = None;
    let mut cles = 0usize;
    for s in 0..n_seq.min(4096) {
        let (n, ov) = (lire(o_seq + s * 8)?, lire(o_seq + s * 8 + 4)?);
        cles += n;
        if n > 0 && valeur.is_none() {
            valeur = d.get(ov..ov + taille);
        }
    }
    if cles == 1 { valeur } else { None }
}

/// TSK-1191 : octets de la premiere cle d'une piste animee (premiere sequence qui a des cles).
fn premiere_cle(d: &[u8], o: usize, taille: usize) -> Option<&[u8]> {
    let lire = |p: usize| d.get(p..p + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize);
    let (n_seq, o_seq) = (lire(o + 12)?, lire(o + 16)?);
    (0..n_seq.min(4096)).find_map(|s| {
        let (n, ov) = (lire(o_seq + s * 8)?, lire(o_seq + s * 8 + 4)?);
        (n > 0).then(|| d.get(ov..ov + taille)).flatten()
    })
}

/// TSK-1188 : piste d'opacite animee (alpha d'une couleur ou poids de transparence) : cles de la
/// premiere sequence (ou de la sequence globale), temps en ms et valeurs 0..1.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PisteDOpacite {
    pub temps: Vec<u32>,
    pub valeurs: Vec<f32>,
    /// Duree de la sequence globale qui la cadence (boucle independante), sinon `None`.
    pub globale: Option<u32>,
}

impl PisteDOpacite {
    /// Valeur a `t_ms` (interpolation lineaire, bornee aux cles extremes ; une piste globale boucle).
    pub fn valeur(&self, t_ms: f32) -> f32 {
        let (Some(&premier), Some(&dernier)) = (self.temps.first(), self.temps.last()) else { return 1.0 };
        let t = match self.globale {
            Some(d) if d > 0 => t_ms.rem_euclid(d as f32),
            _ => t_ms,
        };
        if t <= premier as f32 || self.temps.len() == 1 {
            return self.valeurs[0];
        }
        if t >= dernier as f32 {
            return *self.valeurs.last().unwrap();
        }
        let i = self.temps.iter().position(|&k| k as f32 > t).unwrap_or(1);
        let (t0, t1) = (self.temps[i - 1] as f32, self.temps[i] as f32);
        let f = if t1 > t0 { (t - t0) / (t1 - t0) } else { 0.0 };
        self.valeurs[i - 1] + (self.valeurs[i] - self.valeurs[i - 1]) * f
    }
}

/// TSK-1191 : piste RGB animee d'une couleur (`M2Color.color`, f32 x3) : une piste par canal, memes
/// regles que `piste_d_opacite` (valeurs non bornees : le client les depasse parfois de 1).
fn piste_rgb(d: &[u8], o: usize, globales: &[u32]) -> Option<[PisteDOpacite; 3]> {
    let lire = |p: usize| d.get(p..p + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize);
    let globale = d.get(o + 2..o + 4).map(|b| i16::from_le_bytes([b[0], b[1]]))?;
    let (n_t, o_t, n_v, o_v) = (lire(o + 4)?, lire(o + 8)?, lire(o + 12)?, lire(o + 16)?);
    for s in 0..n_t.min(n_v).min(4096) {
        let (n, ot) = (lire(o_t + s * 8)?, lire(o_t + s * 8 + 4)?);
        let (nv, ov) = (lire(o_v + s * 8)?, lire(o_v + s * 8 + 4)?);
        if n < 2 || nv != n {
            continue;
        }
        let temps: Vec<u32> = (0..n.min(4096)).map(|k| lire(ot + k * 4).map(|v| v as u32)).collect::<Option<_>>()?;
        let canal = |c: usize| -> Option<Vec<f32>> { (0..n.min(4096)).map(|k| d.get(ov + k * 12 + c * 4..ov + k * 12 + c * 4 + 4).map(|b| f32::from_le_bytes(b.try_into().unwrap()))).collect() };
        let g = (globale >= 0).then(|| globales.get(globale as usize).copied()).flatten();
        return Some([0, 1, 2].map(|c| PisteDOpacite { temps: temps.clone(), valeurs: canal(c).unwrap_or_default(), globale: g })).filter(|p| p.iter().all(|c| c.valeurs.len() == c.temps.len()));
    }
    None
}

/// Piste de fixed16 (alpha, poids) a l'offset `o` : la premiere sequence qui a des cles, ou la
/// sequence globale ; `None` sans au moins deux cles (valeur fixe, deja dans les statiques).
fn piste_d_opacite(d: &[u8], o: usize, globales: &[u32]) -> Option<PisteDOpacite> {
    let lire = |p: usize| d.get(p..p + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize);
    let globale = d.get(o + 2..o + 4).map(|b| i16::from_le_bytes([b[0], b[1]]))?;
    let (n_t, o_t, n_v, o_v) = (lire(o + 4)?, lire(o + 8)?, lire(o + 12)?, lire(o + 16)?);
    for s in 0..n_t.min(n_v).min(4096) {
        let (n, ot) = (lire(o_t + s * 8)?, lire(o_t + s * 8 + 4)?);
        let (nv, ov) = (lire(o_v + s * 8)?, lire(o_v + s * 8 + 4)?);
        if n < 2 || nv != n {
            continue;
        }
        let temps: Option<Vec<u32>> = (0..n.min(4096)).map(|k| lire(ot + k * 4).map(|v| v as u32)).collect();
        let valeurs: Option<Vec<f32>> = (0..n.min(4096)).map(|k| d.get(ov + k * 2..ov + k * 2 + 2).map(|b| (i16::from_le_bytes([b[0], b[1]]) as f32 / 32767.0).clamp(0.0, 1.0))).collect();
        return Some(PisteDOpacite { temps: temps?, valeurs: valeurs?, globale: (globale >= 0).then(|| globales.get(globale as usize).copied()).flatten() });
    }
    None
}

/// Modèle M2 WoW 3.3.5a décodé.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct M2Model {
    pub magic: [u8; 4],
    pub version: u32,
    pub name: String,
    pub flags: u32,
    pub global_sequences: Vec<u32>,
    pub animations: Vec<M2Sequence>,
    pub animation_lookup: Vec<u16>,
    pub bones: Vec<M2Bone>,
    pub key_bone_lookup: Vec<u16>,
    pub vertices: Vec<M2Vertex>,
    pub num_skin_profiles: u32,
    pub textures: Vec<M2Texture>,
    pub render_flags: Vec<M2RenderFlags>,
    pub bone_lookup_table: Vec<u16>,
    pub texture_lookup_table: Vec<u16>,
    pub texture_units: Vec<u16>,
    pub transparency_lookup: Vec<u16>,
    /// TSK-1033 : couleurs des batchs (`colors`, indexees par `M2SkinBatch::color_index`) : RGB et
    /// alpha quand la piste n'a qu'une cle (valeur fixe) ; RGB anime : sa premiere cle (TSK-1191) ; `None` si absente.
    pub couleurs_statiques: Vec<(Option<[f32; 3]>, Option<f32>)>,
    /// TSK-1033 : poids de transparence (`texture_weights`, par `transparency_lookup`), meme regle.
    pub poids_statiques: Vec<Option<f32>>,
    /// TSK-1188 : pistes animees des memes alphas de couleur et poids (`None` : fixe ou absente).
    pub alphas_animes: Vec<Option<PisteDOpacite>>,
    pub poids_animes: Vec<Option<PisteDOpacite>>,
    /// TSK-1191 : teintes RGB animees des couleurs (`None` : fixe ou absente).
    pub couleurs_animees: Vec<Option<[PisteDOpacite; 3]>>,
    pub texture_transforms_lookup: Vec<u16>,
    /// TSK-840 : animations d'UV (eaux qui coulent, portails qui tournent), decodees a l'ouverture ; vide pour les M2 vanilla/BC.
    pub uv_animations: Vec<M2UvAnimation>,
    pub bounding_box: M2BoundingBox,
    pub bounding_sphere_radius: f32,
    pub collision_box: M2BoundingBox,
    pub collision_sphere_radius: f32,
    pub collision_vertices: Vec<[f32; 3]>,
    pub collision_triangles: Vec<u16>,
    pub collision_normals: Vec<[f32; 3]>,
    pub attachments: Vec<M2Attachment>,
    pub attachment_lookup_table: Vec<u16>,
    pub camera_lookup_table: Vec<u16>,
    /// TSK-945 : lumieres du modele (premiere cle de chaque piste ; coordonnees locales, Z en haut).
    pub lights: Vec<M2Light>,
    /// TSK-009 (DEC-013) : données « skin » (indices/triangles/submeshes/
    /// batches) embarquées directement dans le buffer M2, exclusivement pour
    /// les fichiers vanilla/BC (`version <= 263`, champ d'en-tête `views`).
    /// WotLK+ n'a PAS ce champ (remplacé par `num_skin_profiles`, un simple
    /// compteur) -- les fichiers `.skin` externes (`NomModele00.skin`)
    /// n'existent tout simplement PAS sur un client vanilla/Turtle : sans ce
    /// champ, `M2ModelCache::load_m2_model` échouait systématiquement
    /// (fichier `.skin` introuvable) pour TOUT modèle vanilla, même après le
    /// fix de l'en-tête MD20. `None` pour un modèle WotLK+ ou si `views` est
    /// vide.
    pub embedded_skin: Option<M2Skin>,
    /// TSK-982 : fichiers `.skin` par FileDataID (chunk `SFID` des M2 MD21, Legion et suivants).
    pub skin_file_ids: Vec<u32>,
    /// TSK-982 : textures par FileDataID (chunk `TXID`), 0 quand la texture a un nom.
    pub texture_file_ids: Vec<u32>,
}

impl M2Model {
    /// TSK-1029 : integre aux octets du `.m2` les images-cles des sequences externes (sans le drapeau 0x20,
    /// stockees dans `<modele><id:04>-<variante:02>.anim`, cf. WoWee `loadExternalAnimations`). Chaque `.anim`
    /// est ajoute en fin de `data` et les adresses interieures des pistes d'os de la sequence sont decalees
    /// d'autant ; `extract_bone_anim_data` les lit ensuite comme les autres. Sans `.anim` (alias, fichier absent),
    /// les pistes de la sequence sont videes : pose de repos plutot que des octets du `.m2` pris pour des
    /// images-cles (maillage deforme). `lire(id, variante)` rend le contenu du `.anim`.
    pub fn integrer_les_anims_externes(&self, data: &mut Vec<u8>, mut lire: impl FnMut(u16, u16) -> Option<Vec<u8>>) -> usize {
        if self.version < 264 {
            return 0;
        }
        let mut integrees = 0;
        for (si, seq) in self.animations.iter().enumerate() {
            if seq.flags & 0x20 != 0 {
                continue;
            }
            let anim = lire(seq.id, seq.sub_id);
            let base = data.len().next_multiple_of(16);
            if let Some(ref octets) = anim {
                data.resize(base, 0);
                data.extend_from_slice(octets);
                integrees += 1;
            }
            for bone in &self.bones {
                for piste in [&bone.translation, &bone.rotation, &bone.scale] {
                    if piste.global_sequence >= 0 {
                        continue;
                    }
                    for tableau in [&piste.timestamps, &piste.values] {
                        if si >= tableau.count as usize {
                            continue;
                        }
                        let entree = tableau.offset as usize + si * 8;
                        if entree + 8 > data.len() {
                            continue;
                        }
                        let nombre = u32::from_le_bytes(data[entree..entree + 4].try_into().unwrap());
                        if anim.is_some() && nombre > 0 {
                            let interieur = u32::from_le_bytes(data[entree + 4..entree + 8].try_into().unwrap());
                            data[entree + 4..entree + 8].copy_from_slice(&(interieur + base as u32).to_le_bytes());
                        } else {
                            data[entree..entree + 4].copy_from_slice(&0u32.to_le_bytes());
                        }
                    }
                }
            }
        }
        integrees
    }

    /// Parse un buffer binaire M2 (MD20 ou conteneur MD21).
    pub fn parse(data: &[u8]) -> io::Result<Self> {
        if data.len() < 8 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "Fichier M2 trop court"));
        }

        // Détection de l'en-tête (MD20 direct ou encapsulé dans MD21)
        let (md20_data, chunks_suivants) = if data.starts_with(b"MD20") {
            (data, &data[data.len()..])
        } else if data.starts_with(b"MD21") {
            let chunk_size = u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize;
            if data.len() < 8 + chunk_size {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "Chunk MD21 tronqué"));
            }
            (&data[8..8 + chunk_size], &data[8 + chunk_size..])
        } else {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "Magic M2 invalide (attendu MD20 ou MD21)"));
        };

        if md20_data.len() < 304 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "En-tête MD20 trop court (< 304 octets)"));
        }

        let magic = [md20_data[0], md20_data[1], md20_data[2], md20_data[3]];
        let version = u32::from_le_bytes(md20_data[4..8].try_into().unwrap());

        // TSK-009 (DEC-013) : l'en-tête MD20 N'A PAS la même taille/disposition
        // selon la version -- des champs entiers sont présents UNIQUEMENT en
        // vanilla/BC (`version <= 263`) et absents en WotLK+ (264+), ou
        // inversement. Lire à des offsets absolus figés (comme avant) suppose
        // silencieusement le layout WotLK et produit des tableaux garbage
        // (`M2Array{count, offset}` lus au mauvais endroit) sur tout modèle
        // vanilla/Turtle -- confirmé empiriquement (« Tableau u16 hors
        // limites » sur des modèles génériques comme des arbres/caisses,
        // client Capybara/Turtle WoW). Référence croisée :
        // warcraft-rs (`wow-m2/src/header.rs::M2Header::parse`), qui documente
        // précisément ces champs conditionnels. Curseur séquentiel ci-dessous,
        // au lieu d'offsets absolus, pour rester correct sur les DEUX formats.
        let is_legacy_layout = version <= 263;

        let mut cur = 8usize; // après magic(4)+version(4)
        let read_arr = |data: &[u8], cur: &mut usize| -> io::Result<M2Array> {
            let a = M2Array::read(data, *cur)
                .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "En-tête M2 tronqué (M2Array)"))?;
            *cur += 8;
            Ok(a)
        };
        let read_u32_field = |data: &[u8], cur: &mut usize| -> io::Result<u32> {
            if *cur + 4 > data.len() {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "En-tête M2 tronqué (u32)"));
            }
            let v = u32::from_le_bytes(data[*cur..*cur + 4].try_into().unwrap());
            *cur += 4;
            Ok(v)
        };

        let name_arr = read_arr(md20_data, &mut cur)?;
        let name = read_m2_string(md20_data, name_arr);
        let flags = read_u32_field(md20_data, &mut cur)?;

        let global_sequences_arr = read_arr(md20_data, &mut cur)?;
        let animations_arr = read_arr(md20_data, &mut cur)?;
        let animation_lookup_arr = read_arr(md20_data, &mut cur)?;
        // `playable_animation_lookup` : présent uniquement vanilla/BC (<=263),
        // absent en WotLK+ -- jamais exploité ici (pas de downranking natif
        // géré côté rendu), on avance juste le curseur pour ne pas désaligner
        // tout ce qui suit.
        if is_legacy_layout {
            let _playable_animation_lookup_arr = read_arr(md20_data, &mut cur)?;
        }
        let bones_arr = read_arr(md20_data, &mut cur)?;
        let key_bone_lookup_arr = read_arr(md20_data, &mut cur)?;
        let vertices_arr = read_arr(md20_data, &mut cur)?;
        // `views` (M2Array, vanilla/BC) vs `num_skin_profiles` (u32, WotLK+) --
        // ni l'un ni l'autre n'est exploité côté rendu ici (les skins/batches
        // viennent d'un fichier `.skin` séparé, lu ailleurs), seule la TAILLE
        // du champ (8 vs 4 octets) importe pour ne pas désaligner la suite.
        let mut views_arr: Option<M2Array> = None;
        let num_skin_profiles = if is_legacy_layout {
            views_arr = Some(read_arr(md20_data, &mut cur)?);
            0
        } else {
            read_u32_field(md20_data, &mut cur)?
        };
        let colors_arr = read_arr(md20_data, &mut cur)?;
        let textures_arr = read_arr(md20_data, &mut cur)?;
        let transparencies_arr = read_arr(md20_data, &mut cur)?;
        // TSK-1033 : pistes de 20 octets (3.3.5a) ; les anciennes mises en page ne sont pas lues.
        let (couleurs_statiques, poids_statiques) = if is_legacy_layout {
            (Vec::new(), Vec::new())
        } else {
            let couleurs = (0..colors_arr.count as usize)
                .map(|i| {
                    let o = colors_arr.offset as usize + i * 40;
                    // TSK-1191 : une teinte animee prend sa premiere cle (sans elle, la texture gardait sa
                    // couleur : le cercle de Mort et decomposition sortait cyan).
                    // shortcut: teinte figee a la premiere cle ; animer le RGB quand un effet en depend visiblement.
                    let rgb = valeur_statique(md20_data, o, 12).or_else(|| premiere_cle(md20_data, o, 12)).map(|v| {
                        [0, 4, 8].map(|k| f32::from_le_bytes(v[k..k + 4].try_into().unwrap()))
                    });
                    let a = valeur_statique(md20_data, o + 20, 2).map(|v| i16::from_le_bytes([v[0], v[1]]) as f32 / 32767.0);
                    (rgb, a)
                })
                .collect();
            let poids = (0..transparencies_arr.count as usize)
                .map(|i| {
                    valeur_statique(md20_data, transparencies_arr.offset as usize + i * 20, 2)
                        .map(|v| i16::from_le_bytes([v[0], v[1]]) as f32 / 32767.0)
                })
                .collect();
            (couleurs, poids)
        };
        // TSK-1188 : pistes animees (fondus des effets de sorts).
        let globales_brutes = parse_u32_array(md20_data, global_sequences_arr).unwrap_or_default();
        let (alphas_animes, poids_animes, couleurs_animees) = if is_legacy_layout {
            (Vec::new(), Vec::new(), Vec::new())
        } else {
            (
                (0..colors_arr.count as usize).map(|i| piste_d_opacite(md20_data, colors_arr.offset as usize + i * 40 + 20, &globales_brutes)).collect(),
                (0..transparencies_arr.count as usize).map(|i| piste_d_opacite(md20_data, transparencies_arr.offset as usize + i * 20, &globales_brutes)).collect(),
                (0..colors_arr.count as usize).map(|i| piste_rgb(md20_data, colors_arr.offset as usize + i * 40, &globales_brutes)).collect(),
            )
        };
        // `texture_flipbooks` : présent uniquement vanilla/BC (<=263).
        if is_legacy_layout {
            let _texture_flipbooks_arr = read_arr(md20_data, &mut cur)?;
        }
        let texture_transforms_arr = read_arr(md20_data, &mut cur)?;
        let _texture_combos_arr = read_arr(md20_data, &mut cur)?;
        let render_flags_arr = read_arr(md20_data, &mut cur)?;
        let bone_lookup_table_arr = read_arr(md20_data, &mut cur)?;
        let texture_lookup_table_arr = read_arr(md20_data, &mut cur)?;
        let texture_units_arr = read_arr(md20_data, &mut cur)?;
        let transparency_lookup_arr = read_arr(md20_data, &mut cur)?;
        let texture_transforms_lookup_arr = read_arr(md20_data, &mut cur)?;

        if cur + 24 + 4 + 24 + 4 > md20_data.len() {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "En-tête M2 tronqué (bounding/collision box)"));
        }
        let bounding_box = M2BoundingBox::parse(&md20_data[cur..cur + 24]);
        cur += 24;
        let bounding_sphere_radius = f32::from_le_bytes(md20_data[cur..cur + 4].try_into().unwrap());
        cur += 4;

        let collision_box = M2BoundingBox::parse(&md20_data[cur..cur + 24]);
        cur += 24;
        let collision_sphere_radius = f32::from_le_bytes(md20_data[cur..cur + 4].try_into().unwrap());
        cur += 4;

        let collision_triangles_arr = read_arr(md20_data, &mut cur)?;
        let collision_vertices_arr = read_arr(md20_data, &mut cur)?;
        let collision_normals_arr = read_arr(md20_data, &mut cur)?;

        let attachments_arr = read_arr(md20_data, &mut cur)?;
        let attachment_lookup_table_arr = read_arr(md20_data, &mut cur)?;
        let _events_arr = read_arr(md20_data, &mut cur)?;
        let lights_arr = read_arr(md20_data, &mut cur)?;
        let _cameras_arr = read_arr(md20_data, &mut cur)?;
        let camera_lookup_table_arr = read_arr(md20_data, &mut cur)?;

        // Extraction des tableaux
        let global_sequences = parse_u32_array(md20_data, global_sequences_arr)?;
        let animation_lookup = parse_u16_array(md20_data, animation_lookup_arr)?;
        let key_bone_lookup = parse_u16_array(md20_data, key_bone_lookup_arr)?;
        let bone_lookup_table = parse_u16_array(md20_data, bone_lookup_table_arr)?;
        let texture_lookup_table = parse_u16_array(md20_data, texture_lookup_table_arr)?;
        let texture_units = parse_u16_array(md20_data, texture_units_arr)?;
        let transparency_lookup = parse_u16_array(md20_data, transparency_lookup_arr)?;
        let texture_transforms_lookup = parse_u16_array(md20_data, texture_transforms_lookup_arr)?;
        let attachment_lookup_table = parse_u16_array(md20_data, attachment_lookup_table_arr)?;
        let camera_lookup_table = parse_u16_array(md20_data, camera_lookup_table_arr)?;

        // Animations
        let mut animations = Vec::with_capacity(animations_arr.count as usize);
        if let Some(slice) = animations_arr.get_slice(md20_data, M2Sequence::SIZE) {
            for chunk in slice.as_chunks::<{ M2Sequence::SIZE }>().0.iter() {
                animations.push(M2Sequence::parse(chunk));
            }
        }

        // Bones
        // TSK-367 : layout vanilla/BC (108 octets, pistes 28 octets) différent du
        // layout WotLK+ (88 octets, pistes 20 octets) -- cf. M2Bone::SIZE_LEGACY.
        let bone_stride = if is_legacy_layout { M2Bone::SIZE_LEGACY } else { M2Bone::SIZE };
        let mut bones = Vec::with_capacity(bones_arr.count as usize);
        if let Some(slice) = bones_arr.get_slice(md20_data, bone_stride) {
            for chunk in slice.chunks_exact(bone_stride) {
                bones.push(if is_legacy_layout { M2Bone::parse_legacy(chunk) } else { M2Bone::parse(chunk) });
            }
        }

        // Vertices
        let mut vertices = Vec::with_capacity(vertices_arr.count as usize);
        if let Some(slice) = vertices_arr.get_slice(md20_data, M2Vertex::SIZE) {
            for chunk in slice.as_chunks::<{ M2Vertex::SIZE }>().0.iter() {
                vertices.push(M2Vertex::parse(chunk));
            }
        }

        // Textures
        let mut textures = Vec::with_capacity(textures_arr.count as usize);
        if let Some(slice) = textures_arr.get_slice(md20_data, M2Texture::SIZE) {
            for chunk in slice.as_chunks::<{ M2Texture::SIZE }>().0.iter() {
                textures.push(M2Texture::parse(chunk, md20_data));
            }
        }

        // Render Flags / Materials
        let mut render_flags = Vec::with_capacity(render_flags_arr.count as usize);
        if let Some(slice) = render_flags_arr.get_slice(md20_data, M2RenderFlags::SIZE) {
            for chunk in slice.as_chunks::<{ M2RenderFlags::SIZE }>().0.iter() {
                render_flags.push(M2RenderFlags::parse(chunk));
            }
        }

        // Collision
        let collision_triangles = parse_u16_array(md20_data, collision_triangles_arr)?;
        let collision_vertices = parse_vec3_array(md20_data, collision_vertices_arr)?;
        let collision_normals = parse_vec3_array(md20_data, collision_normals_arr)?;

        // Attachments
        let mut attachments = Vec::with_capacity(attachments_arr.count as usize);
        if let Some(slice) = attachments_arr.get_slice(md20_data, M2Attachment::SIZE) {
            for chunk in slice.as_chunks::<{ M2Attachment::SIZE }>().0.iter() {
                attachments.push(M2Attachment::parse(chunk));
            }
        }

        // TSK-009 (DEC-013) : skin embarqué (vanilla/BC uniquement) -- première
        // « vue » (LOD la plus détaillée) de `views_arr`, même structure que
        // les fichiers `.skin` externes (WotLK+) mais sans le préfixe magic
        // « SKIN », directement dans le buffer M2.
        let embedded_skin = views_arr.and_then(|arr| parse_embedded_m2_view(md20_data, arr));
        let uv_animations = if is_legacy_layout { Vec::new() } else { parse_uv_animations(md20_data, &texture_transforms_arr, &global_sequences) };
        let lights = parse_lights(md20_data, &lights_arr, is_legacy_layout);
        // TSK-982 : chunks apres MD21 (`SFID`, `TXID`...).
        let (skin_file_ids, texture_file_ids) = lire_les_chunks_md21(chunks_suivants, num_skin_profiles as usize);
        for (t, id) in textures.iter_mut().zip(texture_file_ids.iter()) {
            if t.filename.is_empty() && *id != 0 {
                t.filename = format!("fdid:{id}");
            }
        }

        Ok(Self {
            magic,
            version,
            name,
            flags,
            global_sequences,
            animations,
            animation_lookup,
            bones,
            key_bone_lookup,
            vertices,
            num_skin_profiles,
            textures,
            render_flags,
            bone_lookup_table,
            texture_lookup_table,
            texture_units,
            transparency_lookup,
            couleurs_statiques,
            poids_statiques,
            alphas_animes,
            poids_animes,
            couleurs_animees,
            texture_transforms_lookup,
            uv_animations,
            bounding_box,
            bounding_sphere_radius,
            collision_box,
            collision_sphere_radius,
            collision_vertices,
            collision_triangles,
            collision_normals,
            attachments,
            attachment_lookup_table,
            camera_lookup_table,
            lights,
            embedded_skin,
            skin_file_ids,
            texture_file_ids,
        })
    }

    /// Recherche une animation par son ID (AnimationData.dbc).
    pub fn get_animation_by_id(&self, anim_id: u16) -> Option<&M2Sequence> {
        self.animations.iter().find(|a| a.id == anim_id)
    }

    /// Retourne la texture associée à un batch de Skin.
    pub fn get_batch_texture<'a>(&'a self, batch: &M2SkinBatch) -> Option<&'a M2Texture> {
        let lookup_idx = *self.texture_lookup_table.get(batch.texture_combo_index as usize)? as usize;
        self.textures.get(lookup_idx)
    }

    /// Retourne les drapeaux de rendu associés à un batch de Skin.
    pub fn get_batch_render_flags<'a>(&'a self, batch: &M2SkinBatch) -> Option<&'a M2RenderFlags> {
        self.render_flags.get(batch.material_index as usize)
    }

    /// Retourne tous les batches associés à un sous-maillage spécifique.
    pub fn get_submesh_batches<'a>(&'a self, skin: &'a M2Skin, submesh_index: usize) -> Vec<&'a M2SkinBatch> {
        skin.batches
            .iter()
            .filter(|b| b.skin_section_index as usize == submesh_index)
            .collect()
    }

    /// Indique si le modèle dispose d'un maillage de collision exploitable.
    pub fn has_collision(&self) -> bool {
        !self.collision_vertices.is_empty() && !self.collision_triangles.is_empty()
    }

    /// Extrait le maillage de collision complet du modèle.
    pub fn get_collision_mesh(&self) -> Option<M2CollisionMesh> {
        if !self.has_collision() {
            return None;
        }

        let mut triangles = Vec::with_capacity(self.collision_triangles.len() / 3);
        for chunk in self.collision_triangles.as_chunks::<3>().0.iter() {
            triangles.push([chunk[0], chunk[1], chunk[2]]);
        }

        Some(M2CollisionMesh {
            vertices: self.collision_vertices.clone(),
            triangles,
            normals: self.collision_normals.clone(),
            bounding_box: self.collision_box,
            sphere_radius: self.collision_sphere_radius,
        })
    }

    /// Résout les 4 indices de jointure d'un sommet.
    ///
    /// TSK-367 : `vertex.bone_indices` sont des indices DIRECTS dans le tableau `bones`
    /// (pas une indirection via `bone_lookup_table`) -- confirmé par la référence WoWee
    /// (`character_renderer.cpp`/`m2_renderer.cpp` : `vertex.boneIndices[influence]` utilisé
    /// tel quel comme index de bone, `boneLookupTable` parsé mais jamais consommé pour le
    /// skinning par sommet). Router via `bone_lookup_table` associait chaque sommet à un os
    /// quasi arbitraire (contenu de la table à cet offset, sans rapport), d'où l'explosion
    /// géométrique ("origami") du maillage skinné constatée en jeu.
    #[inline]
    pub fn resolve_bone_indices(&self, raw_indices: [u8; 4]) -> [u16; 4] {
        let max_bone = if self.bones.is_empty() { 0 } else { (self.bones.len() - 1) as u16 };
        if max_bone > 0 {
            [
                (raw_indices[0] as u16).min(max_bone),
                (raw_indices[1] as u16).min(max_bone),
                (raw_indices[2] as u16).min(max_bone),
                (raw_indices[3] as u16).min(max_bone),
            ]
        } else {
            [0, 0, 0, 0]
        }
    }

    /// Extrait la géométrie complète assemblée pour un fichier Skin donné.
    pub fn extract_full_geometry(&self, skin: &M2Skin) -> FullMeshGeometry {
        let mut indices = Vec::with_capacity(skin.triangles.len());
        for &skin_v_idx in &skin.triangles {
            if let Some(&m2_v_idx) = skin.indices.get(skin_v_idx as usize) {
                indices.push(m2_v_idx as u32);
            }
        }

        let mut positions = Vec::with_capacity(self.vertices.len());
        let mut normals = Vec::with_capacity(self.vertices.len());
        let mut uvs = Vec::with_capacity(self.vertices.len());
        let mut uv2s = Vec::with_capacity(self.vertices.len());
        let mut bone_weights = Vec::with_capacity(self.vertices.len());
        let mut bone_indices = Vec::with_capacity(self.vertices.len());

        for v in &self.vertices {
            positions.push(v.position);
            normals.push(v.normal);
            uvs.push(v.uv);
            uv2s.push(v.uv2);
            bone_weights.push([
                v.bone_weights[0] as f32 / 255.0,
                v.bone_weights[1] as f32 / 255.0,
                v.bone_weights[2] as f32 / 255.0,
                v.bone_weights[3] as f32 / 255.0,
            ]);
            bone_indices.push(self.resolve_bone_indices(v.bone_indices));
        }

        FullMeshGeometry {
            positions,
            normals,
            uvs,
            uv2s,
            bone_weights,
            bone_indices,
            indices,
        }
    }

    /// Extrait la géométrie isolée et réindexée d'un sous-maillage (submesh) spécifique.
    pub fn extract_submesh_geometry(&self, skin: &M2Skin, submesh_index: usize) -> Option<SubmeshGeometry> {
        let submesh = skin.submeshes.get(submesh_index)?;

        // TSK-1153 : au-dela de 65 535 indices (personnages HD), `level` porte les 16 bits hauts du
        // debut (wow.export `Skin.js`) ; en 3.3.5a, `level` a un autre sens et reste ignore.
        let haut = if skin.triangles.len() > 0xFFFF { (submesh.level as usize) << 16 } else { 0 };
        let start_tri = submesh.index_start as usize + haut;
        let end_tri = start_tri + submesh.index_count as usize;
        if end_tri > skin.triangles.len() {
            return None;
        }

        let mut positions = Vec::new();
        let mut normals = Vec::new();
        let mut uvs = Vec::new();
        let mut uv2s = Vec::new();
        let mut bone_weights = Vec::new();
        let mut bone_indices = Vec::new();
        let mut original_vertex_indices = Vec::new();
        let mut indices = Vec::with_capacity(submesh.index_count as usize);

        let mut skin_v_to_local = HashMap::new();

        for &skin_v_idx in &skin.triangles[start_tri..end_tri] {
            let local_idx = *skin_v_to_local.entry(skin_v_idx).or_insert_with(|| {
                let idx = positions.len() as u32;
                let m2_v_idx = skin.indices.get(skin_v_idx as usize).copied().unwrap_or(0) as usize;
                if let Some(v) = self.vertices.get(m2_v_idx) {
                    positions.push(v.position);
                    normals.push(v.normal);
                    uvs.push(v.uv);
                    uv2s.push(v.uv2);
                    bone_weights.push([
                        v.bone_weights[0] as f32 / 255.0,
                        v.bone_weights[1] as f32 / 255.0,
                        v.bone_weights[2] as f32 / 255.0,
                        v.bone_weights[3] as f32 / 255.0,
                    ]);
                    bone_indices.push(self.resolve_bone_indices(v.bone_indices));
                    original_vertex_indices.push(m2_v_idx);
                } else {
                    positions.push([0.0, 0.0, 0.0]);
                    normals.push([0.0, 1.0, 0.0]);
                    uvs.push([0.0, 0.0]);
                    uv2s.push([0.0, 0.0]);
                    bone_weights.push([0.0, 0.0, 0.0, 0.0]);
                    bone_indices.push([0, 0, 0, 0]);
                    original_vertex_indices.push(0);
                }
                idx
            });
            indices.push(local_idx);
        }

        Some(SubmeshGeometry {
            submesh_id: submesh.id,
            positions,
            normals,
            uvs,
            uv2s,
            bone_weights,
            bone_indices,
            indices,
            original_vertex_indices,
        })
    }

    /// Extrait les keyframes d'animation pour un os et une séquence donnés.
    /// Retourne un BoneAnimData potentiellement vide si aucun keyframe pour ce couple (bone, séquence).
    pub fn extract_bone_anim_data(
        &self,
        data: &[u8],          // buffer complet du fichier .m2
        bone_idx: usize,
        seq_idx: usize,
    ) -> BoneAnimData {
        let bone = &self.bones[bone_idx];
        let mut result = BoneAnimData::default();

        // --- Helper interne pour lire timestamps ---
        // M2Track.timestamps est un M2Array de M2Array (un tableau de timestamps par séquence)
        // Chaque entrée du tableau outer = 8 octets (count: u32 + offset: u32)
        fn read_timestamps(track: &M2Track, data: &[u8], seq_idx: usize) -> Vec<u32> {
            let outer = &track.timestamps;
            if outer.count == 0 || seq_idx >= outer.count as usize { return vec![]; }
            let entry_off = outer.offset as usize + seq_idx * 8;
            if entry_off + 8 > data.len() { return vec![]; }
            let inner_count = u32::from_le_bytes(data[entry_off..entry_off+4].try_into().unwrap_or([0;4])) as usize;
            let inner_off = u32::from_le_bytes(data[entry_off+4..entry_off+8].try_into().unwrap_or([0;4])) as usize;
            if inner_count == 0 || inner_off + inner_count * 4 > data.len() { return vec![]; }
            (0..inner_count)
                .map(|i| u32::from_le_bytes(data[inner_off + i*4..inner_off + i*4 + 4].try_into().unwrap_or([0;4])))
                .collect()
        }

        fn read_vec3_values(track: &M2Track, data: &[u8], seq_idx: usize) -> Vec<[f32; 4]> {
            let outer = &track.values;
            if outer.count == 0 || seq_idx >= outer.count as usize { return vec![]; }
            let entry_off = outer.offset as usize + seq_idx * 8;
            if entry_off + 8 > data.len() { return vec![]; }
            let inner_count = u32::from_le_bytes(data[entry_off..entry_off+4].try_into().unwrap_or([0;4])) as usize;
            let inner_off = u32::from_le_bytes(data[entry_off+4..entry_off+8].try_into().unwrap_or([0;4])) as usize;
            if inner_count == 0 || inner_off + inner_count * 12 > data.len() { return vec![]; }
            (0..inner_count).map(|i| {
                let base = inner_off + i * 12;
                [
                    f32::from_le_bytes(data[base..base+4].try_into().unwrap_or([0;4])),
                    f32::from_le_bytes(data[base+4..base+8].try_into().unwrap_or([0;4])),
                    f32::from_le_bytes(data[base+8..base+12].try_into().unwrap_or([0;4])),
                    0.0,
                ]
            }).collect()
        }

        // Quaternions: stockés en i16x4 dans WotLK (format compressé M2CompQuat)
        fn read_quat_values(track: &M2Track, data: &[u8], seq_idx: usize) -> Vec<[f32; 4]> {
            let outer = &track.values;
            if outer.count == 0 || seq_idx >= outer.count as usize { return vec![]; }
            let entry_off = outer.offset as usize + seq_idx * 8;
            if entry_off + 8 > data.len() { return vec![]; }
            let inner_count = u32::from_le_bytes(data[entry_off..entry_off+4].try_into().unwrap_or([0;4])) as usize;
            let inner_off = u32::from_le_bytes(data[entry_off+4..entry_off+8].try_into().unwrap_or([0;4])) as usize;
            if inner_count == 0 || inner_off + inner_count * 8 > data.len() { return vec![]; }
            (0..inner_count).map(|i| {
                let base = inner_off + i * 8;
                // WoW WotLK M2CompQuat: int16 [-32768..32767] avec mapping par décalage (offset mapping)
                // (val < 0 ? (val + 32768) : (val - 32767)) / 32767.0
                let xi = i16::from_le_bytes(data[base..base+2].try_into().unwrap_or([0;2])) as i32;
                let yi = i16::from_le_bytes(data[base+2..base+4].try_into().unwrap_or([0;2])) as i32;
                let zi = i16::from_le_bytes(data[base+4..base+6].try_into().unwrap_or([0;2])) as i32;
                let wi = i16::from_le_bytes(data[base+6..base+8].try_into().unwrap_or([0;2])) as i32;
                let fx = if xi < 0 { (xi + 32768) as f32 / 32767.0 } else { (xi - 32767) as f32 / 32767.0 };
                let fy = if yi < 0 { (yi + 32768) as f32 / 32767.0 } else { (yi - 32767) as f32 / 32767.0 };
                let fz = if zi < 0 { (zi + 32768) as f32 / 32767.0 } else { (zi - 32767) as f32 / 32767.0 };
                let fw = if wi < 0 { (wi + 32768) as f32 / 32767.0 } else { (wi - 32767) as f32 / 32767.0 };
                [fx, fy, fz, fw]
            }).collect()
        }

        result.translation = piste(read_timestamps(&bone.translation, data, seq_idx), read_vec3_values(&bone.translation, data, seq_idx), 3);
        result.rotation = piste(read_timestamps(&bone.rotation, data, seq_idx), read_quat_values(&bone.rotation, data, seq_idx), 4);
        result.scale = piste(read_timestamps(&bone.scale, data, seq_idx), read_vec3_values(&bone.scale, data, seq_idx), 3);
        result
    }
}

/// TSK-840 : une piste d'animation d'UV et la duree de sa boucle (sequence globale, sinon sequence 0), en ms.
#[derive(Debug, Clone, PartialEq)]
pub struct M2UvPiste {
    pub cles: AnimKeyframes,
    pub boucle_ms: u32,
}

/// TSK-840 : transformation de texture M2 (`M2TextureTransform` : translation, rotation autour de Z, echelle).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct M2UvAnimation {
    pub translation: Option<M2UvPiste>,
    /// Quaternion `x, y, z, w` (flottants, non compresse).
    pub rotation: Option<M2UvPiste>,
    pub echelle: Option<M2UvPiste>,
}

impl M2UvAnimation {
    pub fn est_animee(&self) -> bool {
        self.translation.is_some() || self.rotation.is_some() || self.echelle.is_some()
    }
}

/// Lit une piste (premiere sequence) : `dim` flottants par cle.
fn lire_piste_uv(md20: &[u8], piste: &M2Track, dim: usize, globales: &[u32]) -> Option<M2UvPiste> {
    let entree = |tableau: &M2Array| -> Option<(usize, usize)> {
        if tableau.count == 0 {
            return None;
        }
        let o = tableau.offset as usize;
        let n = u32::from_le_bytes(md20.get(o..o + 4)?.try_into().ok()?) as usize;
        let p = u32::from_le_bytes(md20.get(o + 4..o + 8)?.try_into().ok()?) as usize;
        (n > 0 && p + n * 4 <= md20.len()).then_some((n, p))
    };
    let (n, pt) = entree(&piste.timestamps)?;
    let (nv, pv) = entree(&piste.values)?;
    let n = n.min(nv);
    if pv + n * dim * 4 > md20.len() {
        return None;
    }
    let temps: Vec<u32> = (0..n).map(|i| u32::from_le_bytes(md20[pt + i * 4..pt + i * 4 + 4].try_into().unwrap())).collect();
    let valeurs: Vec<[f32; 4]> = (0..n)
        .map(|i| {
            let mut v = [0.0f32; 4];
            for (k, c) in v.iter_mut().enumerate().take(dim) {
                let b = pv + (i * dim + k) * 4;
                *c = f32::from_le_bytes(md20[b..b + 4].try_into().unwrap());
            }
            v
        })
        .collect();
    let boucle_ms = if piste.global_sequence >= 0 {
        globales.get(piste.global_sequence as usize).copied().unwrap_or(0)
    } else {
        temps.last().copied().unwrap_or(0)
    };
    // Une seule cle, ou une duree nulle : rien a animer.
    if n < 2 || boucle_ms == 0 {
        return None;
    }
    Some(M2UvPiste { cles: AnimKeyframes { timestamps_ms: temps, values_f32: valeurs, value_dim: dim as u8 }, boucle_ms })
}

/// TSK-945 : une lumiere M2 (`type` 0 directionnelle, 1 ponctuelle ; os d'attache ; position locale ;
/// couleurs et intensites a la premiere cle ; attenuation en yards).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct M2Light {
    pub light_type: u16,
    pub bone: i16,
    pub position: [f32; 3],
    pub ambient_color: [f32; 3],
    pub ambient_intensity: f32,
    pub diffuse_color: [f32; 3],
    pub diffuse_intensity: f32,
    pub attenuation_start: f32,
    pub attenuation_end: f32,
}

/// Premiere valeur d'une piste (`dim` flottants) : WotLK+ indirection par sequence, vanilla/BC
/// tableau direct.
fn premiere_valeur(md20: &[u8], piste: &M2Track, dim: usize, legacy: bool) -> Option<Vec<f32>> {
    if piste.values.count == 0 {
        return None;
    }
    let o = piste.values.offset as usize;
    let p = if legacy {
        o
    } else {
        let n = u32::from_le_bytes(md20.get(o..o + 4)?.try_into().ok()?);
        if n == 0 {
            return None;
        }
        u32::from_le_bytes(md20.get(o + 4..o + 8)?.try_into().ok()?) as usize
    };
    (0..dim).map(|k| Some(f32::from_le_bytes(md20.get(p + k * 4..p + k * 4 + 4)?.try_into().ok()?))).collect()
}

fn parse_lights(md20: &[u8], tableau: &M2Array, legacy: bool) -> Vec<M2Light> {
    let piste = if legacy { M2Track::SIZE_LEGACY } else { M2Track::SIZE };
    let taille = 16 + 7 * piste;
    let Some(tranche) = tableau.get_slice(md20, taille) else { return Vec::new() };
    let lire = |c: &[u8], i: usize| if legacy { M2Track::parse_legacy(&c[16 + i * piste..16 + (i + 1) * piste]) } else { M2Track::parse(&c[16 + i * piste..16 + (i + 1) * piste]) };
    tranche
        .chunks_exact(taille)
        .map(|c| {
            let v3 = |i: usize| premiere_valeur(md20, &lire(c, i), 3, legacy).map(|v| [v[0], v[1], v[2]]).unwrap_or([1.0; 3]);
            let f = |i: usize, defaut: f32| premiere_valeur(md20, &lire(c, i), 1, legacy).map(|v| v[0]).unwrap_or(defaut);
            M2Light {
                light_type: u16::from_le_bytes([c[0], c[1]]),
                bone: i16::from_le_bytes([c[2], c[3]]),
                position: [
                    f32::from_le_bytes(c[4..8].try_into().unwrap()),
                    f32::from_le_bytes(c[8..12].try_into().unwrap()),
                    f32::from_le_bytes(c[12..16].try_into().unwrap()),
                ],
                ambient_color: v3(0),
                ambient_intensity: f(1, 0.0),
                diffuse_color: v3(2),
                diffuse_intensity: f(3, 1.0),
                attenuation_start: f(4, 0.0),
                attenuation_end: f(5, 10.0),
            }
        })
        .collect()
}

fn parse_uv_animations(md20: &[u8], tableau: &M2Array, globales: &[u32]) -> Vec<M2UvAnimation> {
    const TAILLE: usize = M2Track::SIZE * 3;
    let Some(tranche) = tableau.get_slice(md20, TAILLE) else { return Vec::new() };
    tranche
        .as_chunks::<TAILLE>().0.iter()
        .map(|c| M2UvAnimation {
            translation: lire_piste_uv(md20, &M2Track::parse(&c[0..20]), 3, globales),
            rotation: lire_piste_uv(md20, &M2Track::parse(&c[20..40]), 4, globales),
            echelle: lire_piste_uv(md20, &M2Track::parse(&c[40..60]), 3, globales),
        })
        .collect()
}

/// Keyframe d'animation pour un canal d'un os (TSK-256).
#[derive(Debug, Clone, PartialEq)]
pub struct AnimKeyframes {
    pub timestamps_ms: Vec<u32>,      // millisecondes
    pub values_f32: Vec<[f32; 4]>,    // x,y,z,0 pour Vec3; x,y,z,w pour Quat
    pub value_dim: u8,                // 3 = Vec3, 4 = Quat
}

/// Résultat du décodage des pistes d'animation d'un os pour une séquence donnée (TSK-256).
#[derive(Debug, Clone, Default)]
pub struct BoneAnimData {
    pub translation: Option<AnimKeyframes>,
    pub rotation: Option<AnimKeyframes>,
    pub scale: Option<AnimKeyframes>,
}

/// Sous-maillage (geoset) dans un fichier Skin (48 octets).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct M2SkinSubmesh {
    pub id: u16,
    pub level: u16,
    pub vertex_start: u16,
    pub vertex_count: u16,
    pub index_start: u16,
    pub index_count: u16,
    pub bone_count: u16,
    pub bone_combo_index: u16,
    pub bone_influences: u16,
    pub center_bone_index: u16,
    pub center_position: [f32; 3],
    pub sort_center_position: [f32; 3],
    pub sort_radius: f32,
}

impl M2SkinSubmesh {
    pub const SIZE: usize = 48;
    /// TSK-009 (DEC-013) : taille vanilla/BC (`version <= 263`) -- structure
    /// SANS `sort_center_position`/`sort_radius` (champs ajoutés en WotLK).
    /// Mesuré empiriquement sur `WinterTree04.M2` (client Capybara/Turtle) :
    /// avec `SIZE=48`, seul le premier submesh (index 0) était cohérent, les
    /// suivants donnaient des `index_start`/`index_count` absurdes
    /// (dizaines de milliers, hors limites du tableau `triangles`) --
    /// confirmé en sondant le buffer brut à différents strides candidats :
    /// seul `SIZE_LEGACY=32` donne un `index_start` du 2e submesh
    /// EXACTEMENT égal à `index_start + index_count` du 1er (216), preuve de
    /// contiguïté correcte.
    pub const SIZE_LEGACY: usize = 32;

    pub fn parse(bytes: &[u8]) -> Self {
        Self {
            id: u16::from_le_bytes(bytes[0..2].try_into().unwrap()),
            level: u16::from_le_bytes(bytes[2..4].try_into().unwrap()),
            vertex_start: u16::from_le_bytes(bytes[4..6].try_into().unwrap()),
            vertex_count: u16::from_le_bytes(bytes[6..8].try_into().unwrap()),
            index_start: u16::from_le_bytes(bytes[8..10].try_into().unwrap()),
            index_count: u16::from_le_bytes(bytes[10..12].try_into().unwrap()),
            bone_count: u16::from_le_bytes(bytes[12..14].try_into().unwrap()),
            bone_combo_index: u16::from_le_bytes(bytes[14..16].try_into().unwrap()),
            bone_influences: u16::from_le_bytes(bytes[16..18].try_into().unwrap()),
            center_bone_index: u16::from_le_bytes(bytes[18..20].try_into().unwrap()),
            center_position: [
                f32::from_le_bytes(bytes[20..24].try_into().unwrap()),
                f32::from_le_bytes(bytes[24..28].try_into().unwrap()),
                f32::from_le_bytes(bytes[28..32].try_into().unwrap()),
            ],
            sort_center_position: [
                f32::from_le_bytes(bytes[32..36].try_into().unwrap()),
                f32::from_le_bytes(bytes[36..40].try_into().unwrap()),
                f32::from_le_bytes(bytes[40..44].try_into().unwrap()),
            ],
            sort_radius: f32::from_le_bytes(bytes[44..48].try_into().unwrap()),
        }
    }

    /// TSK-009 (DEC-013) : variante vanilla/BC (32 octets, sans
    /// `sort_center_position`/`sort_radius` -- valeurs par défaut à zéro /
    /// dupliquées de `center_position`).
    pub fn parse_legacy(bytes: &[u8]) -> Self {
        let center_position = [
            f32::from_le_bytes(bytes[20..24].try_into().unwrap()),
            f32::from_le_bytes(bytes[24..28].try_into().unwrap()),
            f32::from_le_bytes(bytes[28..32].try_into().unwrap()),
        ];
        Self {
            id: u16::from_le_bytes(bytes[0..2].try_into().unwrap()),
            level: u16::from_le_bytes(bytes[2..4].try_into().unwrap()),
            vertex_start: u16::from_le_bytes(bytes[4..6].try_into().unwrap()),
            vertex_count: u16::from_le_bytes(bytes[6..8].try_into().unwrap()),
            index_start: u16::from_le_bytes(bytes[8..10].try_into().unwrap()),
            index_count: u16::from_le_bytes(bytes[10..12].try_into().unwrap()),
            bone_count: u16::from_le_bytes(bytes[12..14].try_into().unwrap()),
            bone_combo_index: u16::from_le_bytes(bytes[14..16].try_into().unwrap()),
            bone_influences: u16::from_le_bytes(bytes[16..18].try_into().unwrap()),
            center_bone_index: u16::from_le_bytes(bytes[18..20].try_into().unwrap()),
            center_position,
            sort_center_position: center_position,
            sort_radius: 0.0,
        }
    }
}

/// Passe de rendu / Unité de texture (Texture Unit / Batch) dans un Skin (24 octets).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct M2SkinBatch {
    pub flags: u8,
    pub priority_plane: i8,
    pub shader_id: u16,
    pub skin_section_index: u16,
    pub geoset_index: u16,
    pub color_index: u16,
    pub material_index: u16,
    pub material_layer: u16,
    pub texture_count: u16,
    pub texture_combo_index: u16,
    pub texture_coord_combo_index: u16,
    pub texture_weight_combo_index: u16,
    pub texture_transform_combo_index: u16,
}

impl M2SkinBatch {
    pub const SIZE: usize = 24;

    pub fn parse(bytes: &[u8]) -> Self {
        Self {
            flags: bytes[0],
            priority_plane: bytes[1] as i8,
            shader_id: u16::from_le_bytes(bytes[2..4].try_into().unwrap()),
            skin_section_index: u16::from_le_bytes(bytes[4..6].try_into().unwrap()),
            geoset_index: u16::from_le_bytes(bytes[6..8].try_into().unwrap()),
            color_index: u16::from_le_bytes(bytes[8..10].try_into().unwrap()),
            material_index: u16::from_le_bytes(bytes[10..12].try_into().unwrap()),
            material_layer: u16::from_le_bytes(bytes[12..14].try_into().unwrap()),
            texture_count: u16::from_le_bytes(bytes[14..16].try_into().unwrap()),
            texture_combo_index: u16::from_le_bytes(bytes[16..18].try_into().unwrap()),
            texture_coord_combo_index: u16::from_le_bytes(bytes[18..20].try_into().unwrap()),
            texture_weight_combo_index: u16::from_le_bytes(bytes[20..22].try_into().unwrap()),
            texture_transform_combo_index: u16::from_le_bytes(bytes[22..24].try_into().unwrap()),
        }
    }
}

/// Fichier de skinning `.skin` (Skin Profile / View) WotLK 3.3.5a.
#[derive(Debug, Clone, PartialEq)]
pub struct M2Skin {
    pub indices: Vec<u16>,
    pub triangles: Vec<u16>,
    pub properties: Vec<u8>,
    pub submeshes: Vec<M2SkinSubmesh>,
    pub batches: Vec<M2SkinBatch>,
    pub bone_count_max: u32,
}

impl M2Skin {
    /// Parse un buffer binaire `.skin`.
    pub fn parse(data: &[u8]) -> io::Result<Self> {
        if data.len() < 48 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "Fichier Skin trop court (< 48 octets)"));
        }
        if !data.starts_with(b"SKIN") {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "Magic Skin invalide (attendu SKIN)"));
        }

        let indices_arr = M2Array::read(data, 4).unwrap_or_default();
        let triangles_arr = M2Array::read(data, 12).unwrap_or_default();
        let properties_arr = M2Array::read(data, 20).unwrap_or_default();
        let submeshes_arr = M2Array::read(data, 28).unwrap_or_default();
        let batches_arr = M2Array::read(data, 36).unwrap_or_default();
        let bone_count_max = u32::from_le_bytes(data[44..48].try_into().unwrap());

        let indices = parse_u16_array(data, indices_arr)?;
        let triangles = parse_u16_array(data, triangles_arr)?;
        let properties = parse_u8_array(data, properties_arr)?;

        let mut submeshes = Vec::with_capacity(submeshes_arr.count as usize);
        if let Some(slice) = submeshes_arr.get_slice(data, M2SkinSubmesh::SIZE) {
            for chunk in slice.as_chunks::<{ M2SkinSubmesh::SIZE }>().0.iter() {
                submeshes.push(M2SkinSubmesh::parse(chunk));
            }
        }

        let mut batches = Vec::with_capacity(batches_arr.count as usize);
        if let Some(slice) = batches_arr.get_slice(data, M2SkinBatch::SIZE) {
            for chunk in slice.as_chunks::<{ M2SkinBatch::SIZE }>().0.iter() {
                batches.push(M2SkinBatch::parse(chunk));
            }
        }

        Ok(Self {
            indices,
            triangles,
            properties,
            submeshes,
            batches,
            bone_count_max,
        })
    }
}

/// Géométrie extraite pour un sous-maillage (submesh) M2 avec sommets réindexés localement.
#[derive(Debug, Clone, PartialEq)]
pub struct SubmeshGeometry {
    pub submesh_id: u16,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub uv2s: Vec<[f32; 2]>,
    pub bone_weights: Vec<[f32; 4]>,
    pub bone_indices: Vec<[u16; 4]>,
    pub indices: Vec<u32>,
    pub original_vertex_indices: Vec<usize>,
}

/// Géométrie complète assemblée pour l'ensemble d'un modèle M2 + Skin.
#[derive(Debug, Clone, PartialEq)]
pub struct FullMeshGeometry {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub uv2s: Vec<[f32; 2]>,
    pub bone_weights: Vec<[f32; 4]>,
    pub bone_indices: Vec<[u16; 4]>,
    pub indices: Vec<u32>,
}

/// Maillage de collision M2.
#[derive(Debug, Clone, PartialEq)]
pub struct M2CollisionMesh {
    pub vertices: Vec<[f32; 3]>,
    pub triangles: Vec<[u16; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub bounding_box: M2BoundingBox,
    pub sphere_radius: f32,
}

// ---------------------------------------------------------------------------
// Fonctions utilitaires de parsing binaire
// ---------------------------------------------------------------------------

fn read_m2_string(data: &[u8], arr: M2Array) -> String {
    if arr.count == 0 {
        return String::new();
    }
    let start = arr.offset as usize;
    let len = arr.count as usize;
    if start >= data.len() {
        return String::new();
    }
    let end = (start + len).min(data.len());
    let slice = &data[start..end];
    let null_pos = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    String::from_utf8_lossy(&slice[..null_pos]).to_string()
}

fn parse_u16_array(data: &[u8], arr: M2Array) -> io::Result<Vec<u16>> {
    if arr.count == 0 {
        return Ok(Vec::new());
    }
    let slice = arr
        .get_slice(data, 2)
        .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "Tableau u16 hors limites"))?;
    let mut vec = Vec::with_capacity(arr.count as usize);
    for chunk in slice.as_chunks::<2>().0.iter() {
        vec.push(u16::from_le_bytes(*chunk));
    }
    Ok(vec)
}

fn parse_u32_array(data: &[u8], arr: M2Array) -> io::Result<Vec<u32>> {
    if arr.count == 0 {
        return Ok(Vec::new());
    }
    let slice = arr
        .get_slice(data, 4)
        .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "Tableau u32 hors limites"))?;
    let mut vec = Vec::with_capacity(arr.count as usize);
    for chunk in slice.as_chunks::<4>().0.iter() {
        vec.push(u32::from_le_bytes(*chunk));
    }
    Ok(vec)
}

fn parse_u8_array(data: &[u8], arr: M2Array) -> io::Result<Vec<u8>> {
    if arr.count == 0 {
        return Ok(Vec::new());
    }
    let slice = arr
        .get_slice(data, 1)
        .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "Tableau u8 hors limites"))?;
    Ok(slice.to_vec())
}

fn parse_vec3_array(data: &[u8], arr: M2Array) -> io::Result<Vec<[f32; 3]>> {
    if arr.count == 0 {
        return Ok(Vec::new());
    }
    let slice = arr
        .get_slice(data, 12)
        .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "Tableau Vec3 hors limites"))?;
    let mut vec = Vec::with_capacity(arr.count as usize);
    for chunk in slice.as_chunks::<12>().0.iter() {
        vec.push([
            f32::from_le_bytes(chunk[0..4].try_into().unwrap()),
            f32::from_le_bytes(chunk[4..8].try_into().unwrap()),
            f32::from_le_bytes(chunk[8..12].try_into().unwrap()),
        ]);
    }
    Ok(vec)
}

/// TSK-009 (DEC-013) : extrait le skin « embarqué » (M2View) d'un modèle
/// vanilla/BC (`version <= 263`) depuis le champ d'en-tête `views`
/// (`M2Array<M2View>`). Même disposition que `M2Skin::parse` (indices,
/// triangles, propriétés de sommets, submeshes, batches, bone_count_max) --
/// sans le préfixe magic `SKIN` puisque les données vivent directement dans
/// le buffer M2, adressées en offsets relatifs au début du fichier comme
/// tout le reste de l'en-tête. Ne prend que la PREMIèRE vue (LOD la plus
/// détaillée, même convention que `NomModele00.skin` en WotLK+).
fn parse_embedded_m2_view(md20_data: &[u8], views_arr: M2Array) -> Option<M2Skin> {
    if views_arr.count == 0 {
        return None;
    }
    const VIEW_SIZE: usize = 44; // 5x M2Array (8) + bone_count_max (u32, 4)
    let view_offset = views_arr.offset as usize;
    if view_offset + VIEW_SIZE > md20_data.len() {
        return None;
    }

    let indices_arr = M2Array::read(md20_data, view_offset)?;
    let triangles_arr = M2Array::read(md20_data, view_offset + 8)?;
    let properties_arr = M2Array::read(md20_data, view_offset + 16)?;
    let submeshes_arr = M2Array::read(md20_data, view_offset + 24)?;
    let batches_arr = M2Array::read(md20_data, view_offset + 32)?;
    let bone_count_max = u32::from_le_bytes(md20_data[view_offset + 36..view_offset + 40].try_into().ok()?);

    let indices = parse_u16_array(md20_data, indices_arr).ok()?;
    let triangles = parse_u16_array(md20_data, triangles_arr).ok()?;
    let properties = parse_u8_array(md20_data, properties_arr).ok()?;

    let mut submeshes = Vec::with_capacity(submeshes_arr.count as usize);
    // TSK-009 (DEC-013) : les vues embarquées (vanilla/BC) utilisent le
    // layout de submesh LEGACY (32 octets, sans sort_center_position/
    // sort_radius) -- voir doc de `M2SkinSubmesh::SIZE_LEGACY`.
    if let Some(slice) = submeshes_arr.get_slice(md20_data, M2SkinSubmesh::SIZE_LEGACY) {
        for chunk in slice.as_chunks::<{ M2SkinSubmesh::SIZE_LEGACY }>().0.iter() {
            submeshes.push(M2SkinSubmesh::parse_legacy(chunk));
        }
    }

    let mut batches = Vec::with_capacity(batches_arr.count as usize);
    if let Some(slice) = batches_arr.get_slice(md20_data, M2SkinBatch::SIZE) {
        for chunk in slice.as_chunks::<{ M2SkinBatch::SIZE }>().0.iter() {
            batches.push(M2SkinBatch::parse(chunk));
        }
    }

    Some(M2Skin {
        indices,
        triangles,
        properties,
        submeshes,
        batches,
        bone_count_max,
    })
}

/// Identifiants des animations de marche et de course d'un M2 (`AnimationData.dbc`).
pub const ANIM_MARCHE: u16 = 4;
pub const ANIM_COURSE: u16 = 5;

/// Instants de pas d'une animation : `(duree de la sequence en ms, instants en ms)`.
pub type PasDAnimation = (u32, Vec<u32>);

/// TSK-730 : instants des pas (`$FSD`) de la marche et de la course d'un M2
/// WotLK, tels que le modele les porte (Elfe de la nuit femelle : marche
/// 267 et 733 ms sur 933, course 234 et 567 ms sur 667).
///
/// Lit le tableau d'evenements (en-tete `0x100`/`0x104`, 36 octets chacun :
/// identifiant, donnee, os, position, piste de dates par sequence) et les
/// sequences (`0x1C`/`0x20`, 64 octets). Seule la variation 0 de chaque
/// sequence compte. Rend une table vide si le tampon est trop court.
/// TSK-1304 : le bloc MD20 d'un modele, nu (3.3.5) ou dans son chunk `MD21` (4.4, les offsets y sont relatifs).
fn bloc_md20(data: &[u8]) -> &[u8] {
    if data.starts_with(b"MD21") {
        let taille = data.get(4..8).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()) as usize);
        return data.get(8..8 + taille).unwrap_or(&[]);
    }
    data
}

pub fn instants_de_pas(md20: &[u8]) -> HashMap<u16, PasDAnimation> {
    let md20 = bloc_md20(md20);
    let u32_at = |o: usize| -> Option<u32> {
        md20.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()))
    };
    let mut sortie = HashMap::new();
    let (Some(n_anims), Some(o_anims), Some(n_events), Some(o_events)) =
        (u32_at(0x1C), u32_at(0x20), u32_at(0x100), u32_at(0x104))
    else {
        return sortie;
    };
    // (identifiant de sequence, variation, duree) par indice de sequence.
    let sequences: Vec<(u16, u16, u32)> = (0..n_anims as usize)
        .filter_map(|i| {
            let o = o_anims as usize + i * 64;
            let b = md20.get(o..o + 8)?;
            Some((
                u16::from_le_bytes([b[0], b[1]]),
                u16::from_le_bytes([b[2], b[3]]),
                u32::from_le_bytes(b[4..8].try_into().unwrap()),
            ))
        })
        .collect();
    for i in 0..n_events as usize {
        let o = o_events as usize + i * 36;
        if md20.get(o..o + 4) != Some(b"$FSD") {
            continue;
        }
        // Piste : type (2) + sequence globale (2) + tableau de tableaux de dates.
        let (Some(n_pistes), Some(o_pistes)) = (u32_at(o + 28), u32_at(o + 32)) else { continue };
        #[allow(clippy::needless_range_loop)] // TSK-1417 : l'indice sert aussi a l'adresse de la piste
        for k in 0..(n_pistes as usize).min(sequences.len()) {
            let (id, variation, duree) = sequences[k];
            if variation != 0 || (id != ANIM_MARCHE && id != ANIM_COURSE) {
                continue;
            }
            let (Some(n), Some(ofs)) = (u32_at(o_pistes as usize + k * 8), u32_at(o_pistes as usize + k * 8 + 4)) else { continue };
            let mut dates: Vec<u32> = (0..n as usize).filter_map(|j| u32_at(ofs as usize + j * 4)).collect();
            dates.sort_unstable();
            if !dates.is_empty() {
                sortie.insert(id, (duree, dates));
            }
        }
    }
    sortie
}

/// Sons d'une sequence d'animation (TSK-984 suite) : identifiant de sequence, duree, et
/// `(date_ms, SoundEntries)` tries par date.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SonsDeSequence {
    pub sequence: u16,
    pub duree_ms: u32,
    pub dates: Vec<(u32, u32)>,
}

/// Evenements `$SND` d'un M2 (sons joues par le modele lui-meme : feu de camp, forge, moulin) :
/// la donnee de l'evenement est l'entree `SoundEntries`, la piste donne les dates par sequence.
/// Seule la variation 0 de chaque sequence compte. Table vide si le tampon est trop court.
pub fn evenements_sonores(md20: &[u8]) -> Vec<SonsDeSequence> {
    let md20 = bloc_md20(md20);
    let u32_at = |o: usize| -> Option<u32> { md20.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())) };
    let mut sortie: Vec<SonsDeSequence> = Vec::new();
    let (Some(n_anims), Some(o_anims), Some(n_events), Some(o_events)) = (u32_at(0x1C), u32_at(0x20), u32_at(0x100), u32_at(0x104)) else {
        return sortie;
    };
    let sequences: Vec<(u16, u16, u32)> = (0..n_anims as usize)
        .filter_map(|i| {
            let o = o_anims as usize + i * 64;
            let b = md20.get(o..o + 8)?;
            Some((u16::from_le_bytes([b[0], b[1]]), u16::from_le_bytes([b[2], b[3]]), u32::from_le_bytes(b[4..8].try_into().unwrap())))
        })
        .collect();
    for i in 0..n_events as usize {
        let o = o_events as usize + i * 36;
        if md20.get(o..o + 4) != Some(b"$SND") {
            continue;
        }
        let Some(son) = u32_at(o + 4) else { continue };
        let (Some(n_pistes), Some(o_pistes)) = (u32_at(o + 28), u32_at(o + 32)) else { continue };
        #[allow(clippy::needless_range_loop)] // TSK-1417 : l'indice sert aussi a l'adresse de la piste
        for k in 0..(n_pistes as usize).min(sequences.len()) {
            let (id, variation, duree) = sequences[k];
            if variation != 0 || son == 0 {
                continue;
            }
            let (Some(n), Some(ofs)) = (u32_at(o_pistes as usize + k * 8), u32_at(o_pistes as usize + k * 8 + 4)) else { continue };
            let dates: Vec<u32> = (0..n as usize).filter_map(|j| u32_at(ofs as usize + j * 4)).collect();
            if dates.is_empty() {
                continue;
            }
            let entree = match sortie.iter_mut().find(|s| s.sequence == id) {
                Some(e) => e,
                None => {
                    sortie.push(SonsDeSequence { sequence: id, duree_ms: duree, dates: Vec::new() });
                    sortie.last_mut().unwrap()
                }
            };
            entree.dates.extend(dates.into_iter().map(|d| (d, son)));
        }
    }
    for e in &mut sortie {
        e.dates.sort_unstable();
    }
    sortie
}


/// Une piste a autant d'instants que de valeurs, sinon rien. TSK-1222 : une sequence dont les
/// valeurs sont dans un `.anim` externe non lu a des instants sans valeurs ; les consommateurs
/// indexent `values_f32[0]` des qu'il y a un instant.
fn piste(mut timestamps_ms: Vec<u32>, mut values_f32: Vec<[f32; 4]>, value_dim: u8) -> Option<AnimKeyframes> {
    let n = timestamps_ms.len().min(values_f32.len());
    timestamps_ms.truncate(n);
    values_f32.truncate(n);
    (n > 0).then_some(AnimKeyframes { timestamps_ms, values_f32, value_dim })
}

#[cfg(test)]
mod tests {
    /// TSK-1304 : un modele 4.4 (`MD21`) se lit comme son bloc MD20 ; un fichier 3.3.5 reste tel quel.
    #[test]
    fn le_bloc_md20_se_deballe_d_un_md21() {
        let mut md21 = b"MD21".to_vec();
        md21.extend_from_slice(&4u32.to_le_bytes());
        md21.extend_from_slice(b"MD20SUITE");
        assert_eq!(super::bloc_md20(&md21), b"MD20");
        assert_eq!(super::bloc_md20(b"MD20xyz"), b"MD20xyz");
    }

    /// TSK-984 suite : un M2 a une sequence (Stand, 0, 4000 ms) et un evenement `$SND` (son 1234)
    /// a deux dates ; un `$FSD` voisin est ignore.
    #[test]
    fn evenements_sonores_lit_les_snd_de_la_sequence_stand() {
        let mut d = vec![0u8; 0x300];
        let put = |d: &mut Vec<u8>, o: usize, v: u32| d[o..o + 4].copy_from_slice(&v.to_le_bytes());
        put(&mut d, 0x1C, 1);
        put(&mut d, 0x20, 0x200);
        put(&mut d, 0x204, 4000);
        put(&mut d, 0x100, 2);
        put(&mut d, 0x104, 0x150);
        d[0x150..0x154].copy_from_slice(b"$SND");
        put(&mut d, 0x154, 1234);
        put(&mut d, 0x150 + 28, 1);
        put(&mut d, 0x150 + 32, 0x180);
        put(&mut d, 0x180, 2);
        put(&mut d, 0x184, 0x1A0);
        put(&mut d, 0x1A0, 3000);
        put(&mut d, 0x1A4, 500);
        d[0x174..0x178].copy_from_slice(b"$FSD");
        put(&mut d, 0x174 + 28, 0);
        let sons = super::evenements_sonores(&d);
        assert_eq!(sons, vec![super::SonsDeSequence { sequence: 0, duree_ms: 4000, dates: vec![(500, 1234), (3000, 1234)] }]);
        assert!(super::evenements_sonores(&d[..0x40]).is_empty());
    }

    /// TSK-730 : un M2 minimal a deux sequences (marche, course) et un
    /// evenement `$FSD` portant deux dates pour chacune.
    #[test]
    fn instants_de_pas_lit_marche_et_course() {
        let mut d = vec![0u8; 0x300];
        let put = |d: &mut Vec<u8>, o: usize, v: u32| d[o..o + 4].copy_from_slice(&v.to_le_bytes());
        // Deux sequences a 0x200 : (id 4, variation 0, 933 ms) et (id 5, 0, 667 ms).
        put(&mut d, 0x1C, 2);
        put(&mut d, 0x20, 0x200);
        d[0x200..0x202].copy_from_slice(&4u16.to_le_bytes());
        put(&mut d, 0x204, 933);
        d[0x240..0x242].copy_from_slice(&5u16.to_le_bytes());
        put(&mut d, 0x244, 667);
        // Un evenement a 0x100 de 36 octets, identifiant `$FSD`.
        put(&mut d, 0x100, 1);
        put(&mut d, 0x104, 0x150);
        d[0x150..0x154].copy_from_slice(b"$FSD");
        // Piste : deux tableaux de dates (un par sequence) a 0x180.
        put(&mut d, 0x150 + 28, 2);
        put(&mut d, 0x150 + 32, 0x180);
        put(&mut d, 0x180, 2); put(&mut d, 0x184, 0x1A0);
        put(&mut d, 0x188, 2); put(&mut d, 0x18C, 0x1B0);
        put(&mut d, 0x1A0, 733); put(&mut d, 0x1A4, 267);
        put(&mut d, 0x1B0, 234); put(&mut d, 0x1B4, 567);
        let pas = instants_de_pas(&d);
        assert_eq!(pas.get(&ANIM_MARCHE), Some(&(933, vec![267, 733])));
        assert_eq!(pas.get(&ANIM_COURSE), Some(&(667, vec![234, 567])));
        assert!(instants_de_pas(&d[..0x40]).is_empty());
    }

    use super::*;
    use quest3d_mpq::MpqSet;
    use std::path::Path;

    #[test]
    fn test_synthetic_m2_and_skin_parsing() {
        // Construction d'un modèle M2 synthétique valide
        let mut m2_bytes = vec![0u8; 304];

        // Magic MD20 & Version 264
        m2_bytes[0..4].copy_from_slice(b"MD20");
        m2_bytes[4..8].copy_from_slice(&264u32.to_le_bytes());

        // Name
        let name_offset = m2_bytes.len() as u32;
        let name_str = b"TestModel.m2\0";
        m2_bytes.extend_from_slice(name_str);
        m2_bytes[8..12].copy_from_slice(&(name_str.len() as u32).to_le_bytes());
        m2_bytes[12..16].copy_from_slice(&name_offset.to_le_bytes());

        // Global Sequences (1 sequence: 1000ms)
        let gseq_offset = m2_bytes.len() as u32;
        m2_bytes.extend_from_slice(&1000u32.to_le_bytes());
        m2_bytes[20..24].copy_from_slice(&1u32.to_le_bytes());
        m2_bytes[24..28].copy_from_slice(&gseq_offset.to_le_bytes());

        // Animations (1 animation Stand: id=0, duration=1000)
        let anim_offset = m2_bytes.len() as u32;
        let mut anim_data = vec![0u8; M2Sequence::SIZE];
        anim_data[0..2].copy_from_slice(&0u16.to_le_bytes()); // id: Stand
        anim_data[4..8].copy_from_slice(&1000u32.to_le_bytes()); // duration
        m2_bytes.extend_from_slice(&anim_data);
        m2_bytes[28..32].copy_from_slice(&1u32.to_le_bytes());
        m2_bytes[32..36].copy_from_slice(&anim_offset.to_le_bytes());

        // Bones (1 bone: key_bone_id=-1, pivot=[0.0, 1.0, 2.0])
        let bone_offset = m2_bytes.len() as u32;
        let mut bone_data = vec![0u8; M2Bone::SIZE];
        bone_data[0..4].copy_from_slice(&(-1i32).to_le_bytes());
        bone_data[76..80].copy_from_slice(&0.0f32.to_le_bytes());
        bone_data[80..84].copy_from_slice(&1.0f32.to_le_bytes());
        bone_data[84..88].copy_from_slice(&2.0f32.to_le_bytes());
        m2_bytes.extend_from_slice(&bone_data);
        m2_bytes[44..48].copy_from_slice(&1u32.to_le_bytes());
        m2_bytes[48..52].copy_from_slice(&bone_offset.to_le_bytes());

        // Vertices (3 vertices)
        let vert_offset = m2_bytes.len() as u32;
        let v1 = M2Vertex {
            position: [0.0, 0.0, 0.0],
            bone_weights: [255, 0, 0, 0],
            bone_indices: [0, 0, 0, 0],
            normal: [0.0, 1.0, 0.0],
            uv: [0.0, 0.0],
            uv2: [0.0, 0.0],
        };
        let v2 = M2Vertex {
            position: [1.0, 0.0, 0.0],
            bone_weights: [255, 0, 0, 0],
            bone_indices: [0, 0, 0, 0],
            normal: [0.0, 1.0, 0.0],
            uv: [1.0, 0.0],
            uv2: [0.0, 0.0],
        };
        let v3 = M2Vertex {
            position: [0.0, 1.0, 0.0],
            bone_weights: [255, 0, 0, 0],
            bone_indices: [0, 0, 0, 0],
            normal: [0.0, 1.0, 0.0],
            uv: [0.0, 1.0],
            uv2: [0.0, 0.0],
        };

        for v in &[v1, v2, v3] {
            let mut v_bytes = vec![0u8; M2Vertex::SIZE];
            v_bytes[0..4].copy_from_slice(&v.position[0].to_le_bytes());
            v_bytes[4..8].copy_from_slice(&v.position[1].to_le_bytes());
            v_bytes[8..12].copy_from_slice(&v.position[2].to_le_bytes());
            v_bytes[12..16].copy_from_slice(&v.bone_weights);
            v_bytes[16..20].copy_from_slice(&v.bone_indices);
            v_bytes[20..24].copy_from_slice(&v.normal[0].to_le_bytes());
            v_bytes[24..28].copy_from_slice(&v.normal[1].to_le_bytes());
            v_bytes[28..32].copy_from_slice(&v.normal[2].to_le_bytes());
            v_bytes[32..36].copy_from_slice(&v.uv[0].to_le_bytes());
            v_bytes[36..40].copy_from_slice(&v.uv[1].to_le_bytes());
            v_bytes[40..44].copy_from_slice(&v.uv2[0].to_le_bytes());
            v_bytes[44..48].copy_from_slice(&v.uv2[1].to_le_bytes());
            m2_bytes.extend_from_slice(&v_bytes);
        }
        m2_bytes[60..64].copy_from_slice(&3u32.to_le_bytes());
        m2_bytes[64..68].copy_from_slice(&vert_offset.to_le_bytes());

        // Skin profiles count
        m2_bytes[68..72].copy_from_slice(&1u32.to_le_bytes());

        // Textures (1 texture)
        let tex_name_offset = m2_bytes.len() as u32;
        let tex_filename = b"Textures/TestSkin.blp\0";
        m2_bytes.extend_from_slice(tex_filename);

        let tex_offset = m2_bytes.len() as u32;
        let mut tex_data = vec![0u8; M2Texture::SIZE];
        tex_data[0..4].copy_from_slice(&0u32.to_le_bytes()); // Hardcoded texture
        tex_data[8..12].copy_from_slice(&(tex_filename.len() as u32).to_le_bytes());
        tex_data[12..16].copy_from_slice(&tex_name_offset.to_le_bytes());
        m2_bytes.extend_from_slice(&tex_data);
        m2_bytes[80..84].copy_from_slice(&1u32.to_le_bytes());
        m2_bytes[84..88].copy_from_slice(&tex_offset.to_le_bytes());

        // Render Flags (1 material: AlphaBlend)
        let rf_offset = m2_bytes.len() as u32;
        let mut rf_data = vec![0u8; M2RenderFlags::SIZE];
        rf_data[0..2].copy_from_slice(&0x04u16.to_le_bytes()); // two-sided
        rf_data[2..4].copy_from_slice(&2u16.to_le_bytes()); // AlphaBlend
        m2_bytes.extend_from_slice(&rf_data);
        m2_bytes[112..116].copy_from_slice(&1u32.to_le_bytes());
        m2_bytes[116..120].copy_from_slice(&rf_offset.to_le_bytes());

        // Texture lookup table (1 entry: index 0)
        let tex_lookup_offset = m2_bytes.len() as u32;
        m2_bytes.extend_from_slice(&0u16.to_le_bytes());
        m2_bytes[128..132].copy_from_slice(&1u32.to_le_bytes());
        m2_bytes[132..136].copy_from_slice(&tex_lookup_offset.to_le_bytes());

        // Bounding Box
        m2_bytes[160..164].copy_from_slice(&(-1.0f32).to_le_bytes());
        m2_bytes[164..168].copy_from_slice(&(-1.0f32).to_le_bytes());
        m2_bytes[168..172].copy_from_slice(&(-1.0f32).to_le_bytes());
        m2_bytes[172..176].copy_from_slice(&1.0f32.to_le_bytes());
        m2_bytes[176..180].copy_from_slice(&1.0f32.to_le_bytes());
        m2_bytes[180..184].copy_from_slice(&1.0f32.to_le_bytes());
        m2_bytes[184..188].copy_from_slice(&1.732f32.to_le_bytes()); // bounding sphere

        // Collision box & mesh
        m2_bytes[188..192].copy_from_slice(&(-1.0f32).to_le_bytes());
        m2_bytes[192..196].copy_from_slice(&(-1.0f32).to_le_bytes());
        m2_bytes[196..200].copy_from_slice(&(-1.0f32).to_le_bytes());
        m2_bytes[200..204].copy_from_slice(&1.0f32.to_le_bytes());
        m2_bytes[204..208].copy_from_slice(&1.0f32.to_le_bytes());
        m2_bytes[208..212].copy_from_slice(&1.0f32.to_le_bytes());
        m2_bytes[212..216].copy_from_slice(&1.732f32.to_le_bytes());

        // Collision triangles (1 triangle: indices 0, 1, 2)
        let col_t_offset = m2_bytes.len() as u32;
        m2_bytes.extend_from_slice(&0u16.to_le_bytes());
        m2_bytes.extend_from_slice(&1u16.to_le_bytes());
        m2_bytes.extend_from_slice(&2u16.to_le_bytes());
        m2_bytes[216..220].copy_from_slice(&3u32.to_le_bytes());
        m2_bytes[220..224].copy_from_slice(&col_t_offset.to_le_bytes());

        // Collision vertices (3 vertices)
        let col_v_offset = m2_bytes.len() as u32;
        let test_positions: [[f32; 3]; 3] = [[0.0f32, 0.0f32, 0.0f32], [1.0f32, 0.0f32, 0.0f32], [0.0f32, 1.0f32, 0.0f32]];
        for pos in &test_positions {
            m2_bytes.extend_from_slice(&pos[0].to_le_bytes());
            m2_bytes.extend_from_slice(&pos[1].to_le_bytes());
            m2_bytes.extend_from_slice(&pos[2].to_le_bytes());
        }
        m2_bytes[224..228].copy_from_slice(&3u32.to_le_bytes());
        m2_bytes[228..232].copy_from_slice(&col_v_offset.to_le_bytes());

        // Collision normals (1 normal: [0.0, 0.0, 1.0])
        let col_n_offset = m2_bytes.len() as u32;
        m2_bytes.extend_from_slice(&0.0f32.to_le_bytes());
        m2_bytes.extend_from_slice(&0.0f32.to_le_bytes());
        m2_bytes.extend_from_slice(&1.0f32.to_le_bytes());
        m2_bytes[232..236].copy_from_slice(&1u32.to_le_bytes());
        m2_bytes[236..240].copy_from_slice(&col_n_offset.to_le_bytes());

        // Attachments (1 attachment: id=1, bone=0, pos=[0.5, 0.5, 0.0])
        let att_offset = m2_bytes.len() as u32;
        let mut att_data = vec![0u8; M2Attachment::SIZE];
        att_data[0..4].copy_from_slice(&1u32.to_le_bytes());
        att_data[4..6].copy_from_slice(&0u16.to_le_bytes());
        att_data[8..12].copy_from_slice(&0.5f32.to_le_bytes());
        att_data[12..16].copy_from_slice(&0.5f32.to_le_bytes());
        att_data[16..20].copy_from_slice(&0.0f32.to_le_bytes());
        m2_bytes.extend_from_slice(&att_data);
        m2_bytes[240..244].copy_from_slice(&1u32.to_le_bytes());
        m2_bytes[244..248].copy_from_slice(&att_offset.to_le_bytes());

        // Parsing M2
        let model = M2Model::parse(&m2_bytes).expect("Parsing synthetic M2");
        assert_eq!(&model.magic, b"MD20");
        assert_eq!(model.version, 264);
        assert_eq!(model.name, "TestModel.m2");
        assert_eq!(model.global_sequences, vec![1000]);
        assert_eq!(model.animations.len(), 1);
        assert_eq!(model.animations[0].id, 0);
        assert_eq!(model.bones.len(), 1);
        assert_eq!(model.bones[0].pivot, [0.0, 1.0, 2.0]);
        assert_eq!(model.vertices.len(), 3);
        assert_eq!(model.vertices[0].position, [0.0, 0.0, 0.0]);
        assert_eq!(model.textures.len(), 1);
        assert_eq!(model.textures[0].filename, "Textures/TestSkin.blp");
        assert_eq!(model.render_flags.len(), 1);
        assert_eq!(model.render_flags[0].mode(), BlendingMode::AlphaBlend);
        assert!(model.render_flags[0].is_two_sided());
        assert!(model.has_collision());

        let col_mesh = model.get_collision_mesh().expect("Collision mesh");
        assert_eq!(col_mesh.vertices.len(), 3);
        assert_eq!(col_mesh.triangles, vec![[0, 1, 2]]);
        assert_eq!(col_mesh.normals, vec![[0.0, 0.0, 1.0]]);

        // Construction d'un Skin synthétique valide
        let mut skin_bytes = vec![0u8; 48];
        skin_bytes[0..4].copy_from_slice(b"SKIN");

        // Indices (3 indices : 0, 1, 2)
        let s_ind_offset = skin_bytes.len() as u32;
        skin_bytes.extend_from_slice(&0u16.to_le_bytes());
        skin_bytes.extend_from_slice(&1u16.to_le_bytes());
        skin_bytes.extend_from_slice(&2u16.to_le_bytes());
        skin_bytes[4..8].copy_from_slice(&3u32.to_le_bytes());
        skin_bytes[8..12].copy_from_slice(&s_ind_offset.to_le_bytes());

        // Triangles (3 indices : 0, 1, 2)
        let s_tri_offset = skin_bytes.len() as u32;
        skin_bytes.extend_from_slice(&0u16.to_le_bytes());
        skin_bytes.extend_from_slice(&1u16.to_le_bytes());
        skin_bytes.extend_from_slice(&2u16.to_le_bytes());
        skin_bytes[12..16].copy_from_slice(&3u32.to_le_bytes());
        skin_bytes[16..20].copy_from_slice(&s_tri_offset.to_le_bytes());

        // Submeshes (1 submesh: id=0, vertex_start=0, vertex_count=3, index_start=0, index_count=3)
        let s_sub_offset = skin_bytes.len() as u32;
        let mut sub_data = vec![0u8; M2SkinSubmesh::SIZE];
        sub_data[0..2].copy_from_slice(&0u16.to_le_bytes()); // id: 0
        sub_data[4..6].copy_from_slice(&0u16.to_le_bytes()); // vertex_start: 0
        sub_data[6..8].copy_from_slice(&3u16.to_le_bytes()); // vertex_count: 3
        sub_data[8..10].copy_from_slice(&0u16.to_le_bytes()); // index_start: 0
        sub_data[10..12].copy_from_slice(&3u16.to_le_bytes()); // index_count: 3
        skin_bytes.extend_from_slice(&sub_data);
        skin_bytes[28..32].copy_from_slice(&1u32.to_le_bytes());
        skin_bytes[32..36].copy_from_slice(&s_sub_offset.to_le_bytes());

        // Batches (1 batch: skin_section_index=0, material_index=0, texture_combo_index=0)
        let s_bat_offset = skin_bytes.len() as u32;
        let mut bat_data = vec![0u8; M2SkinBatch::SIZE];
        bat_data[4..6].copy_from_slice(&0u16.to_le_bytes()); // section 0
        bat_data[10..12].copy_from_slice(&0u16.to_le_bytes()); // material 0
        bat_data[16..18].copy_from_slice(&0u16.to_le_bytes()); // texture lookup 0
        skin_bytes.extend_from_slice(&bat_data);
        skin_bytes[36..40].copy_from_slice(&1u32.to_le_bytes());
        skin_bytes[40..44].copy_from_slice(&s_bat_offset.to_le_bytes());

        // Bone count max
        skin_bytes[44..48].copy_from_slice(&1u32.to_le_bytes());

        // Parsing Skin
        let skin = M2Skin::parse(&skin_bytes).expect("Parsing synthetic Skin");
        assert_eq!(skin.indices, vec![0, 1, 2]);
        assert_eq!(skin.triangles, vec![0, 1, 2]);
        assert_eq!(skin.submeshes.len(), 1);
        assert_eq!(skin.batches.len(), 1);

        // Extraction de géométrie
        let sub_geo = model.extract_submesh_geometry(&skin, 0).expect("Extract submesh 0");
        assert_eq!(sub_geo.submesh_id, 0);
        assert_eq!(sub_geo.positions.len(), 3);
        assert_eq!(sub_geo.indices, vec![0, 1, 2]);
        assert_eq!(sub_geo.bone_weights[0], [1.0, 0.0, 0.0, 0.0]);

        let full_geo = model.extract_full_geometry(&skin);
        assert_eq!(full_geo.positions.len(), 3);
        assert_eq!(full_geo.indices, vec![0, 1, 2]);

        // Helpers de batch
        let batch = &skin.batches[0];
        let batch_tex = model.get_batch_texture(batch).expect("Batch texture");
        assert_eq!(batch_tex.filename, "Textures/TestSkin.blp");
        let batch_rf = model.get_batch_render_flags(batch).expect("Batch render flags");
        assert_eq!(batch_rf.mode(), BlendingMode::AlphaBlend);
    }

    /// TSK-1029 : SitGround (97) de HumanMale est dans `HumanMale0097-00.anim`. Lue dans le `.m2`, ses
    /// rotations ne sont pas des quaternions unitaires (maillage deforme a l'ecran) ; integree, elles le sont.
    #[test]
    fn tsk1029_les_anims_externes_sont_lues_dans_leur_fichier() {
        let Some(data_dir) = [quest3d_mpq::chemin_du_client_de_test()].into_iter().find(|d| Path::new(d).existe()) else {
            eprintln!("Dossier WotLK non trouvé sur ce poste, test ignoré");
            return;
        };
        let mpq = MpqSet::open(data_dir, &[format!("{data_dir}/enUS")]).expect("MpqSet");
        let chemin = r"Character\Human\Male\HumanMale";
        let mut octets = mpq.read(&format!("{chemin}.m2")).expect("HumanMale.m2");
        let m2 = M2Model::parse(&octets).unwrap();
        let si = m2.animations.iter().position(|a| a.id == 97).expect("SitGround");
        assert_eq!(m2.animations[si].flags & 0x20, 0, "SitGround doit etre externe");
        let unitaires = |octets: &[u8]| {
            let (mut bons, mut total) = (0, 0);
            for b in 0..m2.bones.len() {
                for q in m2.extract_bone_anim_data(octets, b, si).rotation.map(|k| k.values_f32).unwrap_or_default() {
                    total += 1;
                    if ((q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt() - 1.0).abs() < 0.01 {
                        bons += 1;
                    }
                }
            }
            (bons, total)
        };
        let avant = unitaires(&octets);
        assert!(avant.0 * 2 < avant.1, "avant : {avant:?} (attendu : images-cles illisibles)");
        let n = m2.integrer_les_anims_externes(&mut octets, |id, sub| mpq.read(&format!("{chemin}{id:04}-{sub:02}.anim")));
        let (bons, total) = unitaires(&octets);
        assert!(n > 0 && total > 0 && bons == total, "apres : {bons}/{total} unitaires (avant {avant:?}), {n} .anim");
    }

    #[test]
    fn test_read_real_wotlk_m2_and_skin() {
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
            eprintln!("Dossier WotLK non trouvé sur ce poste, test ignoré");
            return;
        };

        let enus_dir = format!("{}/enUS", data_dir);
        let mpq_set = MpqSet::open(data_dir, &[enus_dir]).expect("Ouverture MpqSet WotLK");
        assert!(mpq_set.archive_count() > 0);

        // Modèles de test réels : Loup, Baril décoratif, Humain Homme
        let test_models = [
            (r"Creature\Wolf\Wolf.m2", r"Creature\Wolf\Wolf00.skin"),
            (r"World\Generic\Human\Passive Doodads\Barrels\Barrel01.m2", r"World\Generic\Human\Passive Doodads\Barrels\Barrel0100.skin"),
            (r"Character\Human\Male\HumanMale.m2", r"Character\Human\Male\HumanMale00.skin"),
            (r"Character\NightElf\Male\NightElfMale.m2", r"Character\NightElf\Male\NightElfMale00.skin"),
            (r"Creature\AncientOfWar\AncientOfWar.m2", r"Creature\AncientOfWar\AncientOfWar00.skin"),
            (r"Creature\Treant\Treant.m2", r"Creature\Treant\Treant00.skin"),
            (r"Creature\AncientProtector\AncientProtector.m2", r"Creature\AncientProtector\AncientProtector00.skin"),
        ];

        for (m2_path, skin_path) in test_models {
            if let Some(m2_bytes) = mpq_set.read(m2_path) {
                println!("Lecture réussie de {} ({} octets)", m2_path, m2_bytes.len());
                let m2 = M2Model::parse(&m2_bytes).unwrap_or_else(|e| panic!("Erreur parsing M2 {}: {}", m2_path, e));
                println!(
                    "  M2 '{}' : sommets={}, os={}, anims={}",
                    m2.name,
                    m2.vertices.len(),
                    m2.bones.len(),
                    m2.animations.len(),
                );
                assert!(!m2.vertices.is_empty(), "Les sommets M2 doivent être non vides");

                if let Some(skin_bytes) = mpq_set.read(skin_path) {
                    println!("  Lecture réussie de {} ({} octets)", skin_path, skin_bytes.len());
                    let skin = M2Skin::parse(&skin_bytes).unwrap_or_else(|e| panic!("Erreur parsing Skin {}: {}", skin_path, e));
                    println!(
                        "  Skin : indices={}, triangles={}, submeshes={}, batches={}",
                        skin.indices.len(),
                        skin.triangles.len(),
                        skin.submeshes.len(),
                        skin.batches.len(),
                    );
                    assert!(!skin.submeshes.is_empty(), "Le Skin doit contenir au moins un submesh");
                    assert!(!skin.triangles.is_empty(), "Le Skin doit contenir des triangles");

                    // Extraction du premier submesh
                    let submesh_geo = m2.extract_submesh_geometry(&skin, 0).expect("Extraction sous-maillage 0");
                    println!(
                        "  Submesh 0 extrait : {} positions, {} normales, {} UVs, {} indices de triangles",
                        submesh_geo.positions.len(),
                        submesh_geo.normals.len(),
                        submesh_geo.uvs.len(),
                        submesh_geo.indices.len(),
                    );
                    assert_eq!(submesh_geo.positions.len(), submesh_geo.normals.len());
                    assert_eq!(submesh_geo.positions.len(), submesh_geo.uvs.len());
                    assert!(!submesh_geo.indices.is_empty());
                }
            } else {
                println!("Modèle optionnel non présent dans l'archive : {}", m2_path);
            }
        }
    }

    #[test]
    fn tsk1033_une_piste_a_une_cle_est_statique_une_piste_animee_non() {
        // Piste a l'offset 0 : interp, seq, horodatages (1 sequence), valeurs (1 sequence).
        let mut d = vec![0u8; 64];
        let ecrire = |d: &mut Vec<u8>, o: usize, v: u32| d[o..o + 4].copy_from_slice(&v.to_le_bytes());
        ecrire(&mut d, 12, 1); // une sequence de valeurs
        ecrire(&mut d, 16, 32); // tableau des sequences en 32
        ecrire(&mut d, 32, 1); // une cle
        ecrire(&mut d, 36, 48); // valeurs en 48
        d[48..50].copy_from_slice(&(16384i16).to_le_bytes());
        assert_eq!(valeur_statique(&d, 0, 2), Some(&d[48..50]));
        ecrire(&mut d, 32, 3); // trois cles : animee
        assert_eq!(valeur_statique(&d, 0, 2), None);
        ecrire(&mut d, 12, 0);
        assert_eq!(valeur_statique(&d, 0, 2), None, "aucune sequence");
    }

    #[test]
    fn tsk1033_les_modes_de_fusion_suivent_la_table_du_client() {
        let attendu = [
            BlendingMode::Opaque,
            BlendingMode::AlphaTesting,
            BlendingMode::AlphaBlend,
            BlendingMode::Additive,
            BlendingMode::BlendAdd,
            BlendingMode::Modulate,
            BlendingMode::Modulate2x,
        ];
        for (v, m) in attendu.iter().enumerate() {
            assert_eq!(BlendingMode::from(v as u16), *m, "valeur {v}");
        }
        assert_eq!(BlendingMode::from(7), BlendingMode::Unknown(7));
    }

    #[test]
    fn test_orc_male_eyeglow_batch_uses_modulate_material() {
        // TSK-367 : régression -- documente que le batch "eye glow" (texture
        // `deathKnightEyeGlow.blp`, texture_type=0) d'OrcMale.m2 référence bien
        // un matériau additif (valeur 4, `BlendingMode::BlendAdd` depuis TSK-1033) + `is_unlit` (material_index=3),
        // PAS `Opaque`. Si ce test passe mais que le rendu en jeu montre un
        // rectangle noir opaque à la place de la lueur des yeux, le bug est en
        // aval (résolution de `AlphaMode`/Bevy dans `m2_loader.rs`), pas dans
        // le parsing `quest3d-mpq`.
        let possible_dirs = [
            quest3d_mpq::chemin_du_client_de_test(),
            &quest3d_mpq::wow("Client/Data"),
        ];
        let Some(data_dir) = possible_dirs.iter().find(|d| Path::new(d).existe()) else {
            eprintln!("Dossier WotLK non trouvé, test ignoré");
            return;
        };
        let enus_dir = format!("{}/enUS", data_dir);
        let mpq_set = MpqSet::open(data_dir, &[enus_dir]).expect("Ouverture MpqSet WotLK");
        let m2_bytes = mpq_set.read(r"Character\Orc\Male\OrcMale.m2").expect("OrcMale.m2");
        let m2 = M2Model::parse(&m2_bytes).expect("parse OrcMale.m2");
        let skin_bytes = mpq_set.read(r"Character\Orc\Male\OrcMale00.skin").expect("OrcMale00.skin");
        let skin = M2Skin::parse(&skin_bytes).expect("parse skin");

        let eyeglow_batch = skin.batches.iter().find(|b| {
            m2.texture_lookup_table
                .get(b.texture_combo_index as usize)
                .and_then(|&ti| m2.textures.get(ti as usize))
                .is_some_and(|t| t.filename.ends_with("deathKnightEyeGlow.blp"))
        }).expect("un batch eye glow doit exister sur OrcMale.m2");

        let render_flags = m2.render_flags.get(eyeglow_batch.material_index as usize)
            .expect("material_index du batch eye glow doit être valide");
        assert_eq!(render_flags.mode(), BlendingMode::BlendAdd, "valeur brute {}", render_flags.blending_mode);
        assert!(render_flags.is_unlit());
    }

    #[test]
    fn test_inspect_ui_frame_textures() {
        let possible_dirs = [
            quest3d_mpq::chemin_du_client_de_test(),
            &quest3d_mpq::wow("Client/Data"),
        ];
        let Some(data_dir) = possible_dirs.iter().find(|d| Path::new(d).existe()) else {
            return;
        };
        let enus_dir = format!("{}/enUS", data_dir);
        let mpq_set = MpqSet::open(data_dir, &[enus_dir]).expect("Ouverture MpqSet WotLK");
        assert!(mpq_set.read(r"Interface\PaperDollInfoFrame\UI-Character-General-TopLeft.blp").is_some());
    }

    #[test]
    fn test_read_real_mop_m2_and_skin() {
        // TSK-336 : d'après warcraft-rs (wow-m2/src/version.rs), MoP (5.4.8)
        // utilise le même header version 272 en format inline (non chunké,
        // le format chunké n'apparaît qu'en Legion+) que Cataclysm/WotLK --
        // donc le même branchement `is_legacy_layout` (version <= 263) doit
        // suffire sans code dédié. Ce test le confirme sur des fichiers réels.
        let data_dir = &quest3d_mpq::wow("clients/mop - 5/Data");

        if !Path::new(data_dir).existe() {
            eprintln!("Dossier MoP non trouvé sur ce poste, test ignoré");
            return;
        }

        let mpq_set = MpqSet::open(data_dir, &[] as &[&str]).expect("Ouverture MpqSet MoP");
        assert!(mpq_set.archive_count() > 0);

        let test_models = [
            (
                r"World\Generic\PassiveDoodads\FloatingDebris\FloatingBoards01.M2",
                r"World\Generic\PassiveDoodads\FloatingDebris\FloatingBoards0100.skin",
            ),
            (
                r"World\Azeroth\Elwynn\PassiveDoodads\Jugs\Jug01.M2",
                r"World\Azeroth\Elwynn\PassiveDoodads\Jugs\Jug0100.skin",
            ),
        ];

        for (m2_path, skin_path) in test_models {
            let Some(m2_bytes) = mpq_set.read(m2_path) else {
                println!("Modèle optionnel non présent dans l'archive : {}", m2_path);
                continue;
            };
            println!("Lecture réussie de {} ({} octets)", m2_path, m2_bytes.len());
            let m2 = M2Model::parse(&m2_bytes).unwrap_or_else(|e| panic!("Erreur parsing M2 MoP {}: {}", m2_path, e));
            assert_eq!(m2.version, 272, "Le header M2 MoP doit être en version 272 (Cataclysm/MoP)");
            assert!(!m2.vertices.is_empty(), "Les sommets M2 doivent être non vides");
            assert!(!m2.bones.is_empty(), "Les os M2 doivent être non vides");

            let Some(skin_bytes) = mpq_set.read(skin_path) else {
                continue;
            };
            let skin = M2Skin::parse(&skin_bytes).unwrap_or_else(|e| panic!("Erreur parsing Skin MoP {}: {}", skin_path, e));
            assert!(!skin.submeshes.is_empty(), "Le Skin MoP doit contenir au moins un submesh");
            assert!(!skin.triangles.is_empty(), "Le Skin MoP doit contenir des triangles");

            let submesh_geo = m2.extract_submesh_geometry(&skin, 0).expect("Extraction sous-maillage 0 (MoP)");
            assert_eq!(submesh_geo.positions.len(), submesh_geo.normals.len());
            assert_eq!(submesh_geo.positions.len(), submesh_geo.uvs.len());
            assert!(!submesh_geo.indices.is_empty());
        }
    }

    /// TSK-009 (DEC-013) : régression sur le layout d'en-tête M2 vanilla/BC
    /// (version <= 263) -- champs conditionnels `playable_animation_lookup`
    /// (présent uniquement <=263), `views` (M2Array <=263) vs
    /// `num_skin_profiles` (u32 264+), `texture_flipbooks` (présent
    /// uniquement <=263). Sans prise en compte de ces champs, le parsing
    /// déraille progressivement (tableaux `count`/`offset` lus au mauvais
    /// endroit) sur TOUT modèle générique vanilla/Turtle (confirmé avant fix :
    /// « Tableau u16 hors limites » sur des modèles aussi simples qu'une
    /// caisse ou un arbre). Sonde des modèles génériques réels (pas des
    /// personnages, pour rester indépendant de la taille `M2Bone` qui differe
    /// aussi entre versions et n'est pas traitée ici -- hors périmètre de ce
    /// fix, modèles statiques uniquement).
    #[test]
    fn test_read_real_vanilla_turtle_m2_generic_doodads() {
        let data_dir = &quest3d_mpq::wow("clients/Capybara WoW v1181 HD v3 2/Game/Data");
        if !Path::new(data_dir).existe() {
            eprintln!("Client Capybara/Turtle non trouvé sur ce poste, test ignoré");
            return;
        }
        let mpq_set = MpqSet::open(data_dir, &[] as &[&str]).expect("Ouverture MpqSet Capybara");
        assert!(mpq_set.archive_count() > 0);

        // Modèles de doodads génériques statiques (pas de personnages) --
        // observés en échec total avant le fix (log `compare.log` : «
        // placement (mpq) manquant » pour des milliers de doodads).
        let test_models = [
            r"WORLD\GENERIC\DARKIRONDWARF\PASSIVE DOODADS\CRATES\DARKIRONCRATE01.M2",
            r"WORLD\GENERIC\HUMAN\PASSIVE DOODADS\LANTERNS\GENERALLANTERN01.M2",
            r"WORLD\KHAZMODAN\IRONFORGE\PASSIVEDOODADS\TREES\WINTERTREE04.M2",
        ];

        let mut tested_any = false;
        for m2_path in test_models {
            let Some(m2_bytes) = mpq_set.read(m2_path) else {
                println!("Modèle optionnel non présent dans l'archive : {m2_path}");
                continue;
            };
            tested_any = true;
            let m2 = M2Model::parse(&m2_bytes).unwrap_or_else(|e| panic!("Erreur parsing M2 vanilla {m2_path}: {e}"));
            println!(
                "  M2 vanilla '{}' : version={}, sommets={}, textures={}",
                m2.name, m2.version, m2.vertices.len(), m2.textures.len()
            );
            assert!(m2.version <= 263, "attendu un modèle vanilla/BC (<=263) pour {m2_path}, obtenu version={}", m2.version);
            assert!(!m2.vertices.is_empty(), "les sommets M2 ne doivent pas être vides pour {m2_path}");
            assert!(m2.vertices.len() < 5000, "nombre de sommets aberrant pour {m2_path} ({}) -- layout d'en-tête probablement mal détecté", m2.vertices.len());
            assert!(!m2.textures.is_empty(), "les textures M2 ne doivent pas être vides pour {m2_path}");
            assert!(m2.textures.len() < 50, "nombre de textures aberrant pour {m2_path} ({}) -- layout d'en-tête probablement mal détecté", m2.textures.len());

            // TSK-009 (DEC-013) : les fichiers `.skin` externes n'existent
            // PAS sur un client vanilla -- le skin doit être EMBARQUÉ dans
            // le M2 lui-même (champ d'en-tête `views`). Sans ça,
            // `m2_loader.rs::load_m2_model` échoue systématiquement (fichier
            // introuvable), même après le fix du layout d'en-tête MD20
            // ci-dessus (confirmé par l'utilisateur : « toujours pas
            // d'arbres » après ce premier fix).
            let skin = m2
                .embedded_skin
                .as_ref()
                .unwrap_or_else(|| panic!("embedded_skin absent pour {m2_path} (modèle vanilla sans .skin externe)"));
            assert!(!skin.submeshes.is_empty(), "le skin embarqué de {m2_path} doit avoir au moins un submesh");
            assert!(!skin.batches.is_empty(), "le skin embarqué de {m2_path} doit avoir au moins un batch");
            assert!(!skin.triangles.is_empty(), "le skin embarqué de {m2_path} doit avoir des triangles");
        }
        assert!(tested_any, "aucun des modèles de test n'a été trouvé dans l'archive Capybara");
    }

    #[test]
    fn test_m2_bone_index_resolution() {
        // TSK-367 : les `bone_indices` de sommet sont des index DIRECTS dans `bones`
        // (pas une indirection via `bone_lookup_table`, qui sert aux combos de
        // sous-maillages -- voir la référence WoWee, jamais consommée pour le
        // skinning par sommet). Seul le clamp à `bones.len() - 1` s'applique.
        let m2 = M2Model {
            bones: vec![
                M2Bone::default(),
                M2Bone::default(),
                M2Bone::default(),
            ],
            ..Default::default()
        };

        let resolved = m2.resolve_bone_indices([0, 1, 2, 99]);
        assert_eq!(resolved, [0, 1, 2, 2]); // clamped to max_bone = 2
    }

    #[test]
    fn test_m2_bone_vanilla_layout_parsing() {
        // TSK-367 : régression sur le layout `M2Bone` vanilla/BC (108 octets,
        // pistes `M2Track` de 28 octets) -- parser ce layout avec la taille
        // WotLK (88 octets/pistes 20 octets) désynchronise chaque os suivant,
        // produisant des pivots aberrants ("origami" du squelette skinné).
        // Deux os consécutifs suffisent à détecter la désynchronisation.
        let mut buf = vec![0u8; M2Bone::SIZE_LEGACY * 2];

        // Os 0 : key_bone_id=5, pivot=[1.0, 2.0, 3.0]
        buf[0..4].copy_from_slice(&5i32.to_le_bytes());
        buf[96..100].copy_from_slice(&1.0f32.to_le_bytes());
        buf[100..104].copy_from_slice(&2.0f32.to_le_bytes());
        buf[104..108].copy_from_slice(&3.0f32.to_le_bytes());

        // Os 1 : key_bone_id=7, pivot=[4.0, 5.0, 6.0]
        let base = M2Bone::SIZE_LEGACY;
        buf[base..base + 4].copy_from_slice(&7i32.to_le_bytes());
        buf[base + 96..base + 100].copy_from_slice(&4.0f32.to_le_bytes());
        buf[base + 100..base + 104].copy_from_slice(&5.0f32.to_le_bytes());
        buf[base + 104..base + 108].copy_from_slice(&6.0f32.to_le_bytes());

        let bones: Vec<M2Bone> = buf
            .as_chunks::<{ M2Bone::SIZE_LEGACY }>().0.iter()
            .map(|c| M2Bone::parse_legacy(c))
            .collect();

        assert_eq!(bones.len(), 2);
        assert_eq!(bones[0].key_bone_id, 5);
        assert_eq!(bones[0].pivot, [1.0, 2.0, 3.0]);
        assert_eq!(bones[1].key_bone_id, 7);
        assert_eq!(bones[1].pivot, [4.0, 5.0, 6.0]);
    }
}

#[cfg(test)]
mod tests_tsk982 {
    #[test]
    fn chunks_sfid_et_txid() {
        let mut d = Vec::new();
        d.extend_from_slice(b"SFID");
        d.extend_from_slice(&12u32.to_le_bytes());
        for id in [1001u32, 1002, 1003] {
            d.extend_from_slice(&id.to_le_bytes());
        }
        d.extend_from_slice(b"AFID");
        d.extend_from_slice(&0u32.to_le_bytes());
        d.extend_from_slice(b"TXID");
        d.extend_from_slice(&8u32.to_le_bytes());
        for id in [5000u32, 0] {
            d.extend_from_slice(&id.to_le_bytes());
        }
        let (skins, textures) = super::lire_les_chunks_md21(&d, 2);
        assert_eq!(skins, vec![1001, 1002], "les num_skins premiers (les autres sont des LOD)");
        assert_eq!(textures, vec![5000, 0]);
        assert_eq!(super::lire_les_chunks_md21(&[], 1), (vec![], vec![]));
    }

    /// TSK-1188 : interpolation d'une piste d'opacite, bornes, boucle d'une sequence globale.
    #[test]
    fn une_piste_d_opacite_s_interpole() {
        use super::PisteDOpacite;
        let p = PisteDOpacite { temps: vec![0, 100, 300], valeurs: vec![0.0, 1.0, 0.0], globale: None };
        assert_eq!((p.valeur(-5.0), p.valeur(50.0), p.valeur(100.0), p.valeur(200.0), p.valeur(900.0)), (0.0, 0.5, 1.0, 0.5, 0.0));
        let g = PisteDOpacite { globale: Some(300), ..p };
        assert_eq!(g.valeur(350.0), 0.5, "une piste globale boucle");
    }
}

#[cfg(test)]
mod tests_tsk1222 {
    use super::piste;

    #[test]
    fn une_piste_sans_valeurs_n_existe_pas_et_une_piste_inegale_est_coupee() {
        assert!(piste(vec![0], vec![], 3).is_none());
        let p = piste(vec![0, 10, 20], vec![[1.0; 4], [2.0; 4]], 3).unwrap();
        assert_eq!((p.timestamps_ms, p.values_f32.len()), (vec![0, 10], 2));
        assert!(piste(vec![], vec![[1.0; 4]], 4).is_none());
    }
}
