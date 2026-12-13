//! TSK-1166 : textures precompressees. 36 587 BLP du client 3.3.5a ne sont pas compresses
//! (palette ou RGBA) : 2,4 Go de GPU en RGBA8 si tout etait charge, contre 3,5 Go pour les 74 485
//! en DXT (mesure `tsk1166_formats_blp`). En BC7, un octet par pixel au lieu de quatre.
//!
//! GenAssets (etape `textures`, fonctionnalite `encodeur`) encode en BC7 sRGB, avec la chaine
//! de mipmaps complete, les BLP non compresses que le client echantillonne tels quels (modeles,
//! decors, terrain). Il exclut ce qui est recompose sur le CPU (peaux et habits des personnages :
//! `Character\`, `Item\TextureComponents\`, emblemes de guilde) et l'interface (chargeur a part).
//! Mesure du 2026-11-09 (client 3.3.5a d'origine) : il reste ~140 textures (4 Mo de BC7) ; les 2,4 Go
//! non compresses sont presque tous recomposes sur le CPU. Le gisement est la texture composee de
//! chaque personnage, envoyee en RGBA8 (suite de TSK-1166). Le client lit le
//! fichier quand il existe et que le GPU accepte le BC (`lire`), sinon il garde son chemin RGBA8.
//!
//! Format `.q3b7` : `Q3B7`, largeur, hauteur, niveaux (u32 LE), puis les niveaux BC7 bout a bout.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::path::{Path, PathBuf};

pub const DOSSIER: &str = "textures_bc7";
const MAGIC: &[u8; 4] = b"Q3B7";

/// Une texture BC7 et ses niveaux.
#[derive(Debug, Clone, PartialEq)]
pub struct TextureBc7 {
    pub largeur: u32,
    pub hauteur: u32,
    pub niveaux: u32,
    pub donnees: Vec<u8>,
}

/// Le fichier d'une texture du client sous `<assets>/textures_bc7/`.
pub fn chemin(assets: &Path, texture: &str) -> PathBuf {
    let rel = texture.replace('\\', "/").to_ascii_lowercase();
    let rel = rel.strip_suffix(".blp").unwrap_or(&rel);
    assets.join(DOSSIER).join(format!("{rel}.q3b7"))
}

/// Taille en octets des `niveaux` premiers niveaux BC7 (blocs de 4x4, 16 octets).
pub fn taille_des_niveaux(largeur: u32, hauteur: u32, niveaux: u32) -> usize {
    (0..niveaux).map(|n| (((largeur >> n).max(1)).div_ceil(4) * ((hauteur >> n).max(1)).div_ceil(4) * 16) as usize).sum()
}

/// La texture est-elle a precompresser ? (non compressee, echantillonnee telle quelle)
pub fn a_precompresser(nom: &str) -> bool {
    let n = nom.replace('/', "\\").to_ascii_lowercase();
    // Recomposes sur le CPU (peaux, habits, emblemes du tabard) ou charges par l'interface.
    const EXCLUS: [&str; 4] = ["character\\", "item\\texturecomponents\\", "interface\\", "textures\\guildemblems\\"];
    n.ends_with(".blp") && !EXCLUS.iter().any(|e| n.starts_with(e))
}

pub fn ecrire(t: &TextureBc7) -> Vec<u8> {
    let mut v = Vec::with_capacity(16 + t.donnees.len());
    v.extend_from_slice(MAGIC);
    for x in [t.largeur, t.hauteur, t.niveaux] {
        v.extend_from_slice(&x.to_le_bytes());
    }
    v.extend_from_slice(&t.donnees);
    v
}

/// Lit un `.q3b7` ; `None` s'il est absent, tronque ou incoherent.
pub fn lire(octets: &[u8]) -> Option<TextureBc7> {
    if octets.get(0..4)? != MAGIC {
        return None;
    }
    let u = |i: usize| octets.get(i..i + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    let (largeur, hauteur, niveaux) = (u(4)?, u(8)?, u(12)?);
    let donnees = octets[16..].to_vec();
    (largeur > 0 && hauteur > 0 && niveaux > 0 && donnees.len() == taille_des_niveaux(largeur, hauteur, niveaux)).then_some(TextureBc7 { largeur, hauteur, niveaux, donnees })
}

/// Encode une image RGBA8 sRGB en BC7 avec toute sa chaine de mipmaps.
#[cfg(feature = "encodeur")]
pub fn encoder(rgba: &[u8], largeur: u32, hauteur: u32) -> Result<TextureBc7, String> {
    use ctt::encoders::Encoder;
    use ctt::{AlphaMode, ColorSpace, Container, ConvertSettings, Format, FormatDesc, ImageRef, SurfaceRef, TargetFormat, TextureKind};
    let surface = SurfaceRef { data: rgba, width: largeur, height: hauteur, depth: 1, stride: largeur * 4, slice_stride: 0 };
    let image = ImageRef {
        surfaces: vec![vec![surface]],
        kind: TextureKind::Texture2D,
        desc: FormatDesc { format: Format::R8G8B8A8_SRGB, color_space: ColorSpace::Srgb, alpha: AlphaMode::Straight },
    };
    let sortie = ctt::convert(
        image,
        ConvertSettings {
            format: Some(TargetFormat::Compressed { format: Format::BC7_SRGB_BLOCK, encoder: Encoder::Auto }),
            container: Container::Raw,
            mipmap: true,
            ..Default::default()
        },
    )
    .map_err(|e| e.to_string())?;
    let ctt::PipelineOutput::Raw(img) = sortie else { return Err("sortie encodee au lieu de brute".into()) };
    // Une seule tranche (2D) ; ses niveaux, du plus grand au plus petit, bout a bout.
    let niveaux_ctt = img.surfaces.first().map_or(&[][..], |v| v.as_slice());
    let donnees: Vec<u8> = niveaux_ctt.iter().flat_map(|s| s.data.iter().copied()).collect();
    let niveaux = niveaux_ctt.len() as u32;
    let t = TextureBc7 { largeur, hauteur, niveaux, donnees };
    if t.donnees.len() != taille_des_niveaux(largeur, hauteur, niveaux) {
        return Err(format!("{} octets pour {largeur}x{hauteur} en {niveaux} niveaux", t.donnees.len()));
    }
    Ok(t)
}

/// Bilan de l'etape.
#[derive(Debug, Default)]
pub struct Rapport {
    pub encodees: usize,
    pub deja_la: usize,
    pub octets_rgba: u64,
    pub octets_bc7: u64,
    pub erreurs: Vec<String>,
}

/// L'etape `textures` : chaque BLP non compresse a precompresser, sur tous les coeurs.
#[cfg(feature = "encodeur")]
pub fn produire(set: &quest3d_mpq::MpqSet, assets: &Path, forcer: bool) -> Rapport {
    use std::sync::Mutex;
    let noms: Vec<String> = set.liste_des_fichiers().into_iter().filter(|n| a_precompresser(n)).collect();
    let rapport = Mutex::new(Rapport::default());
    let suivant = std::sync::atomic::AtomicUsize::new(0);
    let fils = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|s| {
        for _ in 0..fils {
            s.spawn(|| loop {
                let i = suivant.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(nom) = noms.get(i) else { break };
                let sortie = chemin(assets, nom);
                if !forcer && sortie.est_fichier() {
                    rapport.lock().unwrap().deja_la += 1;
                    continue;
                }
                let Some(octets) = set.read(nom) else { continue };
                let Ok(blp) = quest3d_formats::blp::BlpImage::parse(&octets) else { continue };
                // Les DXT partent deja compresses ; les tres petites (moins d'un bloc) aussi en RGBA8.
                if blp.format != quest3d_formats::blp::BlpFormat::Rgba8 || blp.width % 4 != 0 || blp.height % 4 != 0 {
                    continue;
                }
                let Ok((rgba, l, h)) = quest3d_formats::blp::decode_blp(&octets) else { continue };
                let resultat = encoder(&rgba, l, h).and_then(|t| {
                    quest3d_plateforme::fs::create_dir_all(sortie.parent().unwrap()).map_err(|e| e.to_string())?;
                    quest3d_plateforme::fs::write(&sortie, ecrire(&t)).map_err(|e| e.to_string())?;
                    Ok(t.donnees.len())
                });
                let mut r = rapport.lock().unwrap();
                match resultat {
                    Ok(n) => {
                        r.encodees += 1;
                        r.octets_rgba += rgba.len() as u64 * 4 / 3;
                        r.octets_bc7 += n as u64;
                    }
                    Err(e) => r.erreurs.push(format!("{nom} : {e}")),
                }
            });
        }
    });
    rapport.into_inner().unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_format_se_relit_et_refuse_l_incoherent() {
        let t = TextureBc7 { largeur: 8, hauteur: 4, niveaux: 4, donnees: vec![7; taille_des_niveaux(8, 4, 4)] };
        assert_eq!(taille_des_niveaux(8, 4, 4), 2 * 16 + 16 + 16 + 16);
        assert_eq!(lire(&ecrire(&t)), Some(t.clone()));
        let mut tronque = ecrire(&t);
        tronque.pop();
        assert_eq!(lire(&tronque), None);
        assert_eq!(lire(b"XXXX"), None);
    }

    #[test]
    fn le_chemin_et_le_tri_des_textures() {
        assert_eq!(chemin(Path::new("a"), r"World\Generic\Foo.BLP"), Path::new("a/textures_bc7/world/generic/foo.q3b7"));
        assert!(a_precompresser(r"Item\ObjectComponents\Weapon\Sword_1H.blp"));
        assert!(!a_precompresser(r"Item\TextureComponents\ArmUpperTexture\x.blp"));
        assert!(!a_precompresser(r"Character\Human\Male\HumanMaleSkin00_00.blp"));
        assert!(!a_precompresser(r"Interface\Icons\x.blp"));
        assert!(!a_precompresser(r"Textures\GuildEmblems\Emblem_00_15.blp"));
        assert!(!a_precompresser(r"World\x.m2"));
    }

    #[cfg(feature = "encodeur")]
    #[test]
    fn un_degrade_s_encode_en_bc7_avec_ses_mipmaps() {
        let (l, h) = (64u32, 32u32);
        let rgba: Vec<u8> = (0..l * h).flat_map(|i| [(i % l * 4) as u8, (i / l * 8) as u8, 128, 255]).collect();
        let t = encoder(&rgba, l, h).expect("encodage");
        assert_eq!(t.niveaux, 7);
        assert_eq!(t.donnees.len(), taille_des_niveaux(l, h, 7));
        assert_eq!(lire(&ecrire(&t)), Some(t));
    }
}
