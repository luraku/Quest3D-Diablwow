//! TSK-1438 : mesure des formats des BLP du client WotLK et du gain d'une recompression (outil sans
//! fenetre, ne change rien au jeu).
//!
//! Monte le client comme le jeu (`world_source::open_world_mpq_set(true)` : dossier `Data`, dossiers de
//! langue, sans les `backup-*.MPQ`, meme priorite des correctifs), parcourt tous les `.blp` de la liste
//! de fichiers des archives, relit l'en-tete BLP2 (encodage, profondeur et type d'alpha, taille, mips),
//! classe chaque texture par usage et calcule la memoire video selon plusieurs scenarios ; puis les
//! textures d'un cas realiste (tuiles de Hurlevent et d'Elwynn) et le temps d'encodage d'un echantillon.
//!
//! `QUEST3D_MPQ_CLIENT=<Data> cargo run --release --example mesure_textures -- [--tsv <fichier>]
//!  [--echantillon <n>]`
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use quest3d_mpq::MpqSet;

const PLAFOND_ANDROID: u32 = 512;
const ATLAS_DU_SOL: u64 = 256;
const ALPHA_DU_SOL: u64 = 1024;

/// En-tete BLP2 (relu ici : `quest3d_formats::blp` n'expose ni l'encodage ni la profondeur d'alpha).
#[derive(Debug, Clone, Copy)]
struct Entete {
    encodage: u8,
    profondeur_alpha: u8,
    type_alpha: u8,
    largeur: u32,
    hauteur: u32,
    mips_du_fichier: u32,
}

fn lire_l_entete(o: &[u8]) -> Option<(Entete, [u32; 16], [u32; 16])> {
    if o.len() < 148 || &o[0..4] != b"BLP2" {
        return None;
    }
    let u = |i: usize| u32::from_le_bytes([o[i], o[i + 1], o[i + 2], o[i + 3]]);
    let (largeur, hauteur) = (u(12), u(16));
    if largeur == 0 || hauteur == 0 {
        return None;
    }
    let mut decalages = [0u32; 16];
    let mut longueurs = [0u32; 16];
    for i in 0..16 {
        decalages[i] = u(20 + i * 4);
        longueurs[i] = u(84 + i * 4);
    }
    let max = niveaux_complets(largeur, hauteur);
    let mut mips = 0u32;
    if o[11] != 0 {
        for i in 0..(max as usize).min(16) {
            let (d, l) = (decalages[i] as usize, longueurs[i] as usize);
            if d == 0 || l == 0 || d.saturating_add(l) > o.len() {
                break;
            }
            mips += 1;
        }
    } else {
        mips = 1;
    }
    let e = Entete { encodage: o[8], profondeur_alpha: o[9], type_alpha: o[10], largeur, hauteur, mips_du_fichier: mips.max(1) };
    Some((e, decalages, longueurs))
}

fn niveaux_complets(l: u32, h: u32) -> u32 {
    32 - l.max(h).max(1).leading_zeros()
}

/// L'alpha du niveau 0 vaut-il partout le maximum ? (palettise : bits d'alpha apres les indices ;
/// brut : BGRA). Faux si les donnees manquent.
fn reellement_opaque(e: &Entete, o: &[u8], d0: u32, l0: u32) -> bool {
    let Some(n) = o.get(d0 as usize..(d0 as usize).saturating_add(l0 as usize)) else { return false };
    let px = e.largeur as usize * e.hauteur as usize;
    match (e.encodage, e.profondeur_alpha) {
        (1, 0) => true,
        (1, 1) => n.get(px..px + px.div_ceil(8)).is_some_and(|a| a.iter().all(|&b| b == 0xFF)),
        (1, 4) => n.get(px..px + px.div_ceil(2)).is_some_and(|a| a.iter().all(|&b| b == 0xFF)),
        (1, 8) => n.get(px..px * 2).is_some_and(|a| a.iter().all(|&b| b == 0xFF)),
        (3, _) => n.len() >= px * 4 && n.as_chunks::<4>().0.iter().take(px).all(|p| p[3] == 0xFF),
        (2, 0) => true,
        _ => false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Format {
    Dxt1,
    Dxt1Alpha,
    Dxt3,
    Dxt5,
    Palette0,
    Palette1,
    Palette4,
    Palette8,
    Brut,
    Autre,
}

impl Format {
    fn de(e: &Entete) -> Self {
        match (e.encodage, e.type_alpha, e.profondeur_alpha) {
            (2, 0, 0) => Self::Dxt1,
            (2, 0, _) => Self::Dxt1Alpha,
            (2, 1, _) => Self::Dxt3,
            (2, 7, _) => Self::Dxt5,
            (1, _, 0) => Self::Palette0,
            (1, _, 1) => Self::Palette1,
            (1, _, 4) => Self::Palette4,
            (1, _, 8) => Self::Palette8,
            (3, _, _) => Self::Brut,
            _ => Self::Autre,
        }
    }
    fn nom(self) -> &'static str {
        match self {
            Self::Dxt1 => "DXT1 (sans alpha)",
            Self::Dxt1Alpha => "DXT1 (alpha 1 bit)",
            Self::Dxt3 => "DXT3",
            Self::Dxt5 => "DXT5",
            Self::Palette0 => "palettise, sans alpha",
            Self::Palette1 => "palettise, alpha 1 bit",
            Self::Palette4 => "palettise, alpha 4 bits",
            Self::Palette8 => "palettise, alpha 8 bits",
            Self::Brut => "brut ARGB8888",
            Self::Autre => "autre (inconnu)",
        }
    }
    fn dxt(self) -> bool {
        matches!(self, Self::Dxt1 | Self::Dxt1Alpha | Self::Dxt3 | Self::Dxt5)
    }
    fn octets_du_bloc_dxt(self) -> u64 {
        if matches!(self, Self::Dxt1 | Self::Dxt1Alpha) {
            8
        } else {
            16
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Usage {
    Terrain,
    Liquides,
    Wmo,
    DoodadsM2,
    Ciel,
    Creatures,
    PnjCuits,
    PersonnagesComposes,
    ObjetsModeles,
    ObjetsComposes,
    EffetsSorts,
    Interface,
    Minicarte,
    Emblemes,
    Autres,
}

impl Usage {
    fn nom(self) -> &'static str {
        match self {
            Self::Terrain => "monde : terrain (tilesets)",
            Self::Liquides => "monde : liquides (XTextures)",
            Self::Wmo => "monde : WMO",
            Self::DoodadsM2 => "monde : doodads M2",
            Self::Ciel => "ciel (Environments)",
            Self::Creatures => "creatures",
            Self::PnjCuits => "PNJ : peaux cuites (Textures\\BakedNpcTextures)",
            Self::PersonnagesComposes => "personnages (peaux, composees CPU)",
            Self::ObjetsModeles => "objets portes : modeles (armes, epaules, casques)",
            Self::ObjetsComposes => "objets portes : habits (composes CPU)",
            Self::EffetsSorts => "effets / sorts / particules",
            Self::Interface => "interface",
            Self::Minicarte => "minicarte",
            Self::Emblemes => "emblemes de guilde (composes CPU)",
            Self::Autres => "autres",
        }
    }
    /// Echantillonnee telle quelle par le GPU via `image_depuis_blp` (modeles, decor).
    fn chemin_modele(self) -> bool {
        matches!(self, Self::Liquides | Self::Wmo | Self::DoodadsM2 | Self::Ciel | Self::Creatures | Self::PnjCuits | Self::ObjetsModeles | Self::EffetsSorts | Self::Autres)
    }
}

fn normaliser(nom: &str) -> String {
    let n = nom.trim_end_matches('\0').replace('/', "\\").to_ascii_lowercase();
    if let Some(base) = n.strip_suffix(".mdx").or_else(|| n.strip_suffix(".mdl")) {
        format!("{base}.m2")
    } else {
        n
    }
}

fn usage_du_chemin(n: &str, refs_wmo: &HashSet<String>, refs_m2_monde: &HashSet<String>) -> Usage {
    let commence = |p: &str| n.starts_with(p);
    if commence("interface\\") {
        Usage::Interface
    } else if commence("textures\\minimap\\") {
        Usage::Minicarte
    } else if commence("textures\\guildemblems\\") {
        Usage::Emblemes
    } else if commence("character\\") {
        Usage::PersonnagesComposes
    } else if commence("item\\texturecomponents\\") {
        Usage::ObjetsComposes
    } else if commence("item\\") {
        Usage::ObjetsModeles
    } else if commence("textures\\bakednpctextures\\") {
        Usage::PnjCuits
    } else if commence("creature\\") {
        Usage::Creatures
    } else if commence("spells\\") || commence("particles\\") || commence("textures\\spells") || commence("textures\\particles") {
        Usage::EffetsSorts
    } else if commence("tileset\\") {
        Usage::Terrain
    } else if commence("xtextures\\") {
        Usage::Liquides
    } else if commence("environments\\") || n.contains("\\sky") || n.contains("skybox") {
        Usage::Ciel
    } else if refs_wmo.contains(n) {
        Usage::Wmo
    } else if refs_m2_monde.contains(n) {
        Usage::DoodadsM2
    } else if commence("dungeons\\") || n.contains("\\wmo\\") || n.contains("\\buildings\\") {
        Usage::Wmo
    } else if commence("world\\") {
        Usage::DoodadsM2
    } else {
        Usage::Autres
    }
}

// --- Tailles ------------------------------------------------------------------------------------

fn dim(v: u32, i: u32) -> u64 {
    u64::from((v >> i).max(1))
}

/// Somme des niveaux `debut..fin` avec `taille(l, h)`.
fn chaine(l: u32, h: u32, debut: u32, fin: u32, taille: impl Fn(u64, u64) -> u64) -> u64 {
    (debut..fin).map(|i| taille(dim(l, i), dim(h, i))).sum()
}

fn rgba8(l: u64, h: u64) -> u64 {
    l * h * 4
}
fn blocs(octets: u64) -> impl Fn(u64, u64) -> u64 {
    move |l, h| l.div_ceil(4) * h.div_ceil(4) * octets
}
fn astc(bx: u64, by: u64) -> impl Fn(u64, u64) -> u64 {
    move |l, h| l.div_ceil(bx) * h.div_ceil(by) * 16
}

/// Premier niveau garde sous un plafond (`abaisser_au_plafond`) dans une chaine de `niveaux`.
fn premier_niveau_sous(l: u32, h: u32, niveaux: u32, plafond: u32) -> u32 {
    let mut i = 0;
    while dim(l, i).max(dim(h, i)) > u64::from(plafond) && i + 1 < niveaux {
        i += 1;
    }
    i
}

/// Une texture et ses tailles dans chaque scenario (octets).
#[derive(Debug, Clone)]
struct Mesure {
    nom: String,
    format: Format,
    usage: Usage,
    largeur: u32,
    hauteur: u32,
    mips: u32,
    opaque: bool,
    taille_fichier: u64,
    /// 0 bureau actuel, 1 bureau BC7 (non-DXT), 2 bureau BC1/BC3 (non-DXT), 3 Android actuel (RGBA8, 512),
    /// 4 Android avec BC (512), 5 Android ASTC 6x6 (512), 6 Android ETC2 (512), 7 Android ASTC 8x8 (512).
    octets: [u64; 8],
}

const SCENARIOS: [&str; 8] = [
    "bureau actuel",
    "bureau, non-DXT en BC7",
    "bureau, non-DXT en BC1/BC3",
    "Android actuel sans BC (RGBA8, 512)",
    "Android avec BC (Adreno, 512)",
    "Android ASTC 6x6 (512)",
    "Android ETC2 (512)",
    "Android ASTC 8x8 (512)",
];

fn mesurer(nom: &str, e: &Entete, opaque: bool, usage: Usage, taille_fichier: u64) -> Mesure {
    let f = Format::de(e);
    let (l, h) = (e.largeur, e.hauteur);
    let complet = niveaux_complets(l, h);
    let multiple_de_4 = l.is_multiple_of(4) && h.is_multiple_of(4);
    let dxt_direct = f.dxt() && multiple_de_4;
    // Bureau actuel : DXT tel quel (niveaux du fichier), sinon RGBA8 (chaine complete jusqu'a 1x1).
    let bureau = if dxt_direct { chaine(l, h, 0, e.mips_du_fichier, blocs(f.octets_du_bloc_dxt())) } else { chaine(l, h, 0, complet, rgba8) };
    let non_dxt = |b: &dyn Fn(u64, u64) -> u64| if dxt_direct { bureau } else { chaine(l, h, 0, complet, b) };
    let bc7 = non_dxt(&blocs(16));
    let bc1_bc3 = non_dxt(&blocs(if opaque { 8 } else { 16 }));
    // Android : plafond 512 (premiers niveaux retires).
    let p_rgba = premier_niveau_sous(l, h, complet, PLAFOND_ANDROID);
    let android_rgba = chaine(l, h, p_rgba, complet, rgba8);
    let android_bc = if dxt_direct {
        let p = premier_niveau_sous(l, h, e.mips_du_fichier, PLAFOND_ANDROID);
        chaine(l, h, p, e.mips_du_fichier, blocs(f.octets_du_bloc_dxt()))
    } else {
        android_rgba
    };
    let astc66 = chaine(l, h, p_rgba, complet, astc(6, 6));
    let astc88 = chaine(l, h, p_rgba, complet, astc(8, 8));
    // ETC2 : RGB8 ou RGB8A1 (0,5 o/px) si opaque ou DXT1 ; RGBA8 EAC (1 o/px) sinon.
    let etc2_demi = opaque || matches!(f, Format::Dxt1 | Format::Dxt1Alpha);
    let etc2 = chaine(l, h, p_rgba, complet, blocs(if etc2_demi { 8 } else { 16 }));
    Mesure {
        nom: nom.to_string(),
        format: f,
        usage,
        largeur: l,
        hauteur: h,
        mips: e.mips_du_fichier,
        opaque,
        taille_fichier,
        octets: [bureau, bc7, bc1_bc3, android_rgba, android_bc, astc66, etc2, astc88],
    }
}

// --- References (WMO, M2, ADT) -------------------------------------------------------------------

/// Chunks de premier niveau (`id` inverse dans le fichier : `XTOM` pour `MOTX`).
fn chunks(o: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut v = Vec::new();
    let mut i = 0usize;
    while i + 8 <= o.len() {
        let id = [o[i + 3], o[i + 2], o[i + 1], o[i]];
        let taille = u32::from_le_bytes([o[i + 4], o[i + 5], o[i + 6], o[i + 7]]) as usize;
        let fin = (i + 8).saturating_add(taille).min(o.len());
        v.push((id, &o[i + 8..fin]));
        i = i + 8 + taille;
    }
    v
}

fn chaines(o: &[u8]) -> Vec<String> {
    o.split(|&b| b == 0).filter(|s| !s.is_empty()).map(|s| normaliser(&String::from_utf8_lossy(s))).collect()
}

/// Textures codees en dur (type 0) d'un M2 WotLK (`MD20`, tableau des textures a 0x50).
fn textures_du_m2(o: &[u8]) -> Vec<String> {
    if o.len() < 0x58 || &o[0..4] != b"MD20" {
        return Vec::new();
    }
    let u = |i: usize| o.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let (Some(n), Some(ofs)) = (u(0x50), u(0x54)) else { return Vec::new() };
    let mut v = Vec::new();
    for k in 0..n.min(256) {
        let base = ofs + k * 16;
        let (Some(typ), Some(len), Some(d)) = (u(base), u(base + 8), u(base + 12)) else { break };
        if typ == 0 && len > 1 {
            if let Some(s) = o.get(d..d + len) {
                v.extend(chaines(s));
            }
        }
    }
    v
}

fn est_un_groupe_wmo(n: &str) -> bool {
    let b = n.trim_end_matches(".wmo");
    b.len() > 4 && b.as_bytes()[b.len() - 4] == b'_' && b[b.len() - 3..].bytes().all(|c| c.is_ascii_digit())
}

/// Textures (MOTX) et doodads (MODN) d'un WMO racine.
fn contenu_du_wmo(o: &[u8]) -> (Vec<String>, Vec<String>) {
    let (mut t, mut d) = (Vec::new(), Vec::new());
    for (id, c) in chunks(o) {
        match &id {
            b"MOTX" => t.extend(chaines(c)),
            b"MODN" => d.extend(chaines(c)),
            _ => {}
        }
    }
    (t, d)
}

// --- Encodage -------------------------------------------------------------------------------------

#[derive(Default)]
struct Chrono {
    pixels: u64,
    secondes: f64,
}

impl Chrono {
    fn mpx_par_s(&self) -> f64 {
        if self.secondes > 0.0 {
            self.pixels as f64 / 1e6 / self.secondes
        } else {
            0.0
        }
    }
}

fn mesurer_l_encodage(set: &MpqSet, echantillon: &[&Mesure]) -> Vec<(&'static str, Chrono)> {
    use ctt_intel_texture_compressor::{bc1, bc3, bc7, RgbaSurface};
    let noms = ["BC1 (intel ispc)", "BC3 (intel ispc)", "BC7 basic (intel ispc)", "BC7 slow (intel ispc)"];
    let mut chronos: Vec<Chrono> = (0..noms.len()).map(|_| Chrono::default()).collect();
    for m in echantillon {
        let Some(o) = set.read(&m.nom) else { continue };
        let Ok((rgba, l, h)) = quest3d_formats::blp::decode_blp(&o) else { continue };
        if !l.is_multiple_of(4) || !h.is_multiple_of(4) || rgba.len() != (l * h * 4) as usize {
            continue;
        }
        let s = RgbaSurface { data: &rgba, width: l, height: h, stride: l * 4 };
        let px = u64::from(l) * u64::from(h);
        let mut chrono = |i: usize, f: &dyn Fn() -> usize| {
            let t = Instant::now();
            std::hint::black_box(f());
            chronos[i].secondes += t.elapsed().as_secs_f64();
            chronos[i].pixels += px;
        };
        chrono(0, &|| bc1::compress_blocks(&s).len());
        chrono(1, &|| bc3::compress_blocks(&s).len());
        let (basic, slow) = if m.opaque { (bc7::opaque_basic_settings(), bc7::opaque_slow_settings()) } else { (bc7::alpha_basic_settings(), bc7::alpha_slow_settings()) };
        chrono(2, &|| bc7::compress_blocks(&basic, &s).len());
        chrono(3, &|| bc7::compress_blocks(&slow, &s).len());
        // ETC1 (intel ispc, `etc1::slow_settings`) abandonne : abort du processus sur un BLP 128x256 (TSK-1438).
        // ASTC (astcenc) : chronométré une fois le 2026-12-03 (voir docs/audits/TSK-1438/2026-12-03-mesure/temps.log),
        // puis retiré pour ne pas imposer la compilation C++ d'astcenc à tous les `cargo test` du client.
    }
    noms.into_iter().zip(chronos).collect()
}

// --- Rapport ---------------------------------------------------------------------------------------

fn mo(o: u64) -> String {
    format!("{:.1}", o as f64 / 1_048_576.0)
}

#[derive(Default, Clone)]
struct Cumul {
    n: u64,
    pixels: u64,
    octets: [u64; 8],
}

impl Cumul {
    fn ajouter(&mut self, m: &Mesure) {
        self.n += 1;
        self.pixels += u64::from(m.largeur) * u64::from(m.hauteur);
        for (a, b) in self.octets.iter_mut().zip(m.octets) {
            *a += b;
        }
    }
}

fn tableau<K: Ord + Copy>(titre: &str, lignes: &BTreeMap<K, Cumul>, nom: impl Fn(K) -> String) {
    println!("\n## {titre}\n");
    print!("| cle | textures | Mpx (niv. 0) |");
    for s in SCENARIOS {
        print!(" {s} (Mio) |");
    }
    println!();
    println!("|{}", " --- |".repeat(3 + SCENARIOS.len()));
    let mut total = Cumul::default();
    for (k, c) in lignes {
        print!("| {} | {} | {:.1} |", nom(*k), c.n, c.pixels as f64 / 1e6);
        for o in c.octets {
            print!(" {} |", mo(o));
        }
        println!();
        total.n += c.n;
        total.pixels += c.pixels;
        for (a, b) in total.octets.iter_mut().zip(c.octets) {
            *a += b;
        }
    }
    print!("| **total** | {} | {:.1} |", total.n, total.pixels as f64 / 1e6);
    for o in total.octets {
        print!(" {} |", mo(o));
    }
    println!();
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut tsv: Option<PathBuf> = None;
    let mut taille_echantillon = 400usize;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--tsv" => tsv = args.next().map(PathBuf::from),
            "--echantillon" => taille_echantillon = args.next().and_then(|v| v.parse().ok()).unwrap_or(taille_echantillon),
            autre => panic!("argument inconnu : {autre}"),
        }
    }
    let data = PathBuf::from(std::env::var("QUEST3D_MPQ_CLIENT").expect("QUEST3D_MPQ_CLIENT (dossier Data du client WotLK)"));
    // Comme `world_source::open_world_mpq_set(true)` : dossiers de langue presents, sans les backups.
    let langues: Vec<PathBuf> = ["enUS", "frFR", "deDE", "esES", "ruRU"].iter().map(|l| data.join(l)).filter(|p| p.is_dir()).collect();
    let set = MpqSet::open_without_backups(&data, &langues).expect("archives MPQ");
    println!("# TSK-1438 : mesure des textures BLP\n");
    println!("Client : {} ; {} archives montees, par priorite decroissante :", data.display(), set.archive_count());
    for p in set.chemins_des_archives() {
        println!("- {}", p.strip_prefix(&data).unwrap_or(p).display());
    }
    let t0 = Instant::now();
    let fichiers = set.liste_des_fichiers();
    let blp: Vec<&String> = fichiers.iter().filter(|n| n.to_ascii_lowercase().ends_with(".blp")).collect();
    let m2: Vec<&String> = fichiers.iter().filter(|n| n.to_ascii_lowercase().ends_with(".m2")).collect();
    let wmo: Vec<&String> = fichiers.iter().filter(|n| { let b = n.to_ascii_lowercase(); b.ends_with(".wmo") && !est_un_groupe_wmo(&b) }).collect();
    println!("\nListe de fichiers : {} noms, {} .blp, {} .m2, {} WMO racines.", fichiers.len(), blp.len(), m2.len(), wmo.len());

    let fils = std::thread::available_parallelism().map_or(4, |n| n.get());
    let en_parallele = |n: usize, f: &(dyn Fn(usize) + Sync)| {
        let suivant = AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..fils {
                s.spawn(|| loop {
                    let i = suivant.fetch_add(1, Ordering::Relaxed);
                    if i >= n {
                        break;
                    }
                    f(i);
                });
            }
        });
    };

    // References : textures des WMO (et leurs doodads), textures des M2 du monde.
    let textures_wmo = Mutex::new(HashMap::<String, Vec<String>>::new());
    let doodads_wmo = Mutex::new(HashMap::<String, Vec<String>>::new());
    en_parallele(wmo.len(), &|i| {
        let Some(o) = set.read(wmo[i]) else { return };
        let (t, d) = contenu_du_wmo(&o);
        let n = normaliser(wmo[i]);
        textures_wmo.lock().unwrap().insert(n.clone(), t);
        doodads_wmo.lock().unwrap().insert(n, d);
    });
    let textures_m2 = Mutex::new(HashMap::<String, Vec<String>>::new());
    en_parallele(m2.len(), &|i| {
        let Some(o) = set.read(m2[i]) else { return };
        textures_m2.lock().unwrap().insert(normaliser(m2[i]), textures_du_m2(&o));
    });
    let (textures_wmo, doodads_wmo, textures_m2) = (textures_wmo.into_inner().unwrap(), doodads_wmo.into_inner().unwrap(), textures_m2.into_inner().unwrap());
    let refs_wmo: HashSet<String> = textures_wmo.values().flatten().cloned().collect();
    let refs_m2_monde: HashSet<String> = textures_m2.iter().filter(|(n, _)| n.starts_with("world\\") || n.starts_with("environments\\")).flat_map(|(_, t)| t.iter().cloned()).collect();
    println!("References : {} textures citees par les WMO, {} par les M2 du monde ({:.1} s).", refs_wmo.len(), refs_m2_monde.len(), t0.elapsed().as_secs_f64());

    // Tous les BLP.
    let t1 = Instant::now();
    let mesures = Mutex::new(Vec::<Mesure>::with_capacity(blp.len()));
    let illisibles = Mutex::new(Vec::<String>::new());
    en_parallele(blp.len(), &|i| {
        let nom = blp[i];
        let n = normaliser(nom);
        let lu = set.read(nom);
        let Some((e, d, l)) = lu.as_deref().and_then(lire_l_entete) else {
            illisibles.lock().unwrap().push(nom.clone());
            return;
        };
        let o = lu.as_deref().unwrap_or_default();
        let opaque = reellement_opaque(&e, o, d[0], l[0]);
        let m = mesurer(&n, &e, opaque, usage_du_chemin(&n, &refs_wmo, &refs_m2_monde), o.len() as u64);
        mesures.lock().unwrap().push(m);
    });
    let mut mesures = mesures.into_inner().unwrap();
    mesures.sort_by(|a, b| a.nom.cmp(&b.nom));
    let illisibles = illisibles.into_inner().unwrap();
    println!("BLP lus : {} ({} illisibles ou absents) en {:.1} s sur {fils} fils.", mesures.len(), illisibles.len(), t1.elapsed().as_secs_f64());
    for n in illisibles.iter().take(10) {
        println!("- illisible : {n}");
    }

    println!("\nScenarios (octets GPU avec mipmaps) :");
    println!("- bureau actuel : DXT1/3/5 a cotes multiples de 4 en BC1/2/3 (niveaux du fichier) ; le reste en RGBA8, chaine complete jusqu'a 1x1 (`image_depuis_blp`).");
    println!("- bureau BC7 / BC1-BC3 : idem, mais les non-DXT en BC7 (1 o/px) ou en BC1 si l'alpha du niveau 0 est partout opaque, BC3 sinon.");
    println!("- Android actuel : tout en RGBA8, premiers niveaux retires jusqu'a 512 de cote (TSK-1107).");
    println!("- Android avec BC : comme le bureau actuel, plafond 512 (GPU Adreno 840, BC accepte d'apres TSK-1166).");
    println!("- ASTC 6x6 (0,89 o/px), ETC2 (RGB8/RGB8A1 0,5 o/px si opaque ou DXT1, RGBA8 EAC 1 o/px sinon), ASTC 8x8 (0,25 o/px) : chaine complete, plafond 512.");
    println!("Ces totaux supposent chaque BLP charge directement ; voir les usages pour ce qui ne l'est pas (interface, terrain, peaux).");

    let mut par_format: BTreeMap<Format, Cumul> = BTreeMap::new();
    let mut par_usage: BTreeMap<Usage, Cumul> = BTreeMap::new();
    let mut croise: BTreeMap<(Usage, bool), Cumul> = BTreeMap::new();
    let mut opaques_non_dxt = (0u64, 0u64);
    let mut dxt_non_multiple = 0u64;
    let mut tailles: BTreeMap<u32, u64> = BTreeMap::new();
    let mut mips_incomplets = 0u64;
    for m in &mesures {
        par_format.entry(m.format).or_default().ajouter(m);
        par_usage.entry(m.usage).or_default().ajouter(m);
        croise.entry((m.usage, m.format.dxt())).or_default().ajouter(m);
        if !m.format.dxt() {
            opaques_non_dxt.1 += 1;
            if m.opaque {
                opaques_non_dxt.0 += 1;
            }
        } else if !(m.largeur.is_multiple_of(4) && m.hauteur.is_multiple_of(4)) {
            dxt_non_multiple += 1;
        }
        *tailles.entry(m.largeur.max(m.hauteur)).or_default() += 1;
        if m.mips < niveaux_complets(m.largeur, m.hauteur) {
            mips_incomplets += 1;
        }
    }
    tableau("Par format (tout le client)", &par_format, |f| f.nom().to_string());
    tableau("Par usage (tout le client)", &par_usage, |u| u.nom().to_string());
    tableau("Par usage et famille (DXT / non-DXT)", &croise, |(u, d)| format!("{} - {}", u.nom(), if d { "DXT" } else { "non-DXT" }));
    println!("\nNon-DXT dont l'alpha du niveau 0 est partout opaque : {} sur {}.", opaques_non_dxt.0, opaques_non_dxt.1);
    println!("DXT a cotes non multiples de 4 (partent en RGBA8) : {dxt_non_multiple}.");
    println!("Textures dont la chaine de mips du fichier est incomplete : {mips_incomplets}.");
    println!("\nRepartition par plus grand cote :");
    for (c, n) in &tailles {
        println!("- {c} : {n}");
    }
    let mut grosses: Vec<&Mesure> = mesures.iter().filter(|m| !m.format.dxt() && m.usage.chemin_modele()).collect();
    grosses.sort_by_key(|m| std::cmp::Reverse(m.octets[0]));
    println!("\nPlus grosses textures non-DXT echantillonnees telles quelles (bureau actuel) :");
    for m in grosses.iter().take(25) {
        println!("- {} {}x{} {} : {} Mio ({})", m.nom, m.largeur, m.hauteur, m.format.nom(), mo(m.octets[0]), m.usage.nom());
    }

    // Cas realiste : Hurlevent et Elwynn.
    let index: HashMap<&str, &Mesure> = mesures.iter().map(|m| (m.nom.as_str(), m)).collect();
    for (titre, xs, ys) in [("Hurlevent + Elwynn (Azeroth 30..35 x 48..50, 18 tuiles)", 30..=35, 48..=50), ("Comte-de-l'Or et alentours (Azeroth 30..32 x 48..50, 9 tuiles)", 30..=32, 48..=50)] {
        let mut tuiles = 0u64;
        let mut couches = 0u64;
        let mut terrain: HashSet<String> = HashSet::new();
        let mut modeles: HashSet<String> = HashSet::new();
        let mut wmos: HashSet<String> = HashSet::new();
        for x in xs.clone() {
            for y in ys.clone() {
                let Some(o) = set.read(&format!("World\\Maps\\Azeroth\\Azeroth_{x}_{y}.adt")) else { continue };
                tuiles += 1;
                for (id, c) in chunks(&o) {
                    match &id {
                        b"MTEX" => {
                            let t = chaines(c);
                            couches += t.len() as u64;
                            terrain.extend(t);
                        }
                        b"MMDX" => modeles.extend(chaines(c)),
                        b"MWMO" => wmos.extend(chaines(c)),
                        _ => {}
                    }
                }
            }
        }
        let mut textures: HashSet<String> = HashSet::new();
        for w in &wmos {
            textures.extend(textures_wmo.get(w).into_iter().flatten().cloned());
            modeles.extend(doodads_wmo.get(w).into_iter().flatten().cloned());
        }
        for m in &modeles {
            textures.extend(textures_m2.get(m).into_iter().flatten().cloned());
        }
        let mut cumul: BTreeMap<(Usage, bool), Cumul> = BTreeMap::new();
        let mut absentes = 0;
        for t in &textures {
            match index.get(t.as_str()) {
                Some(m) => cumul.entry((m.usage, m.format.dxt())).or_default().ajouter(m),
                None => absentes += 1,
            }
        }
        println!("\n## Cas realiste : {titre}\n");
        println!("{tuiles} tuiles ADT lues ; {} modeles M2 distincts, {} WMO ; {} textures de modeles distinctes ({absentes} introuvables).", modeles.len(), wmos.len(), textures.len());
        tableau(&format!("Textures des modeles et WMO ({titre})"), &cumul, |(u, d)| format!("{} - {}", u.nom(), if d { "DXT" } else { "non-DXT" }));
        // Terrain : atlas 256x256 RGBA8 par couche distincte de chaque tuile (avec mips) et alpha 1024x1024 RGBA8 par tuile.
        let atlas = couches * chaine(ATLAS_DU_SOL as u32, ATLAS_DU_SOL as u32, 0, niveaux_complets(256, 256), rgba8);
        let alpha = tuiles * ALPHA_DU_SOL * ALPHA_DU_SOL * 4;
        println!(
            "\nTerrain (hors BLP charges directement) : {} textures de sol distinctes, {couches} couches au total -> atlas RGBA8 {} Mio ; cartes d'alpha 1024x1024 RGBA8 {} Mio (bureau et Android). En BC1 l'atlas ferait {} Mio.",
            terrain.len(),
            mo(atlas),
            mo(alpha),
            mo(couches * chaine(256, 256, 0, niveaux_complets(256, 256), blocs(8)))
        );
    }

    // Encodage : echantillon reparti (une texture sur k) parmi les textures echantillonnees par le GPU.
    let candidates: Vec<&Mesure> = mesures.iter().filter(|m| m.usage.chemin_modele() && m.largeur.is_multiple_of(4) && m.hauteur.is_multiple_of(4) && m.largeur >= 16 && m.hauteur >= 16).collect();
    let pas = (candidates.len() / taille_echantillon.max(1)).max(1);
    let echantillon: Vec<&Mesure> = candidates.iter().step_by(pas).copied().take(taille_echantillon).collect();
    let px_echantillon: u64 = echantillon.iter().map(|m| u64::from(m.largeur) * u64::from(m.hauteur)).sum();
    println!("\n## Encodage (un fil, niveau 0, echantillon de {} textures, {:.1} Mpx, une sur {pas})\n", echantillon.len(), px_echantillon as f64 / 1e6);
    let t2 = Instant::now();
    let chronos = mesurer_l_encodage(&set, &echantillon);
    let px_non_dxt: u64 = mesures.iter().filter(|m| !m.format.dxt() && m.usage.chemin_modele()).map(|m| u64::from(m.largeur) * u64::from(m.hauteur)).sum();
    let px_tous: u64 = mesures.iter().filter(|m| m.usage.chemin_modele()).map(|m| u64::from(m.largeur) * u64::from(m.hauteur)).sum();
    // Android : la chaine encodee part du niveau garde sous 512.
    let px_android: u64 = mesures
        .iter()
        .filter(|m| m.usage.chemin_modele())
        .map(|m| {
            let p = premier_niveau_sous(m.largeur, m.hauteur, niveaux_complets(m.largeur, m.hauteur), PLAFOND_ANDROID);
            dim(m.largeur, p) * dim(m.hauteur, p)
        })
        .sum();
    println!("| encodeur | Mpx/s (1 fil) | non-DXT des modeles ({:.0} Mpx x 4/3) sur {fils} fils | tous les modeles ({:.0} Mpx x 4/3) sur {fils} fils | tous les modeles plafonnes a 512 ({:.0} Mpx x 4/3) sur {fils} fils |", px_non_dxt as f64 / 1e6, px_tous as f64 / 1e6, px_android as f64 / 1e6);
    println!("| --- | --- | --- | --- | --- |");
    for (nom, c) in &chronos {
        let v = c.mpx_par_s().max(1e-9) * fils as f64;
        let s = |px: u64| px as f64 * 4.0 / 3.0 / 1e6 / v;
        println!("| {nom} | {:.2} | {:.0} s | {:.0} s | {:.0} s |", c.mpx_par_s(), s(px_non_dxt), s(px_tous), s(px_android));
    }
    println!("\n(mesure de l'encodage : {:.1} s ; duree totale : {:.1} s)", t2.elapsed().as_secs_f64(), t0.elapsed().as_secs_f64());

    if let Some(chemin) = tsv {
        let mut s = String::from("nom\tformat\tusage\tlargeur\thauteur\tmips\topaque\toctets_fichier");
        for sc in SCENARIOS {
            s.push('\t');
            s.push_str(sc);
        }
        s.push('\n');
        for m in &mesures {
            s.push_str(&format!("{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}", m.nom, m.format.nom(), m.usage.nom(), m.largeur, m.hauteur, m.mips, m.opaque, m.taille_fichier));
            for o in m.octets {
                s.push_str(&format!("\t{o}"));
            }
            s.push('\n');
        }
        std::fs::write(&chemin, s).expect("ecriture du TSV");
        println!("TSV : {}", Path::new(&chemin).display());
    }
}
