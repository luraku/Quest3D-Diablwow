//! TSK-010 (DEC-013) : sampler de texture tuilable partagé.
//!
//! Bevy utilise par défaut `ImageAddressMode::ClampToEdge` pour toute image
//! chargée sans sampler explicite (`ImageSamplerDescriptor::default()`,
//! `bevy_image`). Or la quasi-totalité des textures WoW (sol, mur, glace,
//! écorce...) sont conçues pour être répétées plusieurs fois sur une même
//! surface via des UV qui dépassent volontairement `[0,1]` (ex. mesuré sur
//! `md_icecave03.wmo` : u=[0.00,3.00] v=[-2.00,1.00] pour couvrir une paroi
//! de ~66x78 unités avec une texture 1024x1024).
//!
//! Avec `ClampToEdge`, un UV hors `[0,1]` clampe au pixel de bord au lieu de
//! retuiler -- résultat observé en jeu : texture visuellement "étirée et
//! baveuse" (un seul pixel de bord étalé sur toute la zone hors [0,1]),
//! alors que le bake (export glTF, wrap `REPEAT` par défaut du format)
//! affiche la texture correctement répétée. Confirmé par sonde directe
//! (`src/bin/check_uv_range.rs`, supprimé après usage) sur le batch
//! `material_id=15` (texture `JLO_MCAVES_ICE.BLP`) de `md_icecave03.wmo` --
//! pas une hypothèse, une mesure.
//!
//! Ce sampler doit être appliqué à TOUTE texture WMO/M2/terrain chargée
//! dans ce projet (aucune texture WoW connue n'est censée être en
//! `ClampToEdge` -- les cas d'UV volontairement hors-tuile, ex. atlas de
//! decal, sont rares et non identifiés dans ce POC pour l'instant).
#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use bevy::image::{ImageSampler, ImageSamplerDescriptor, ImageAddressMode, ImageFilterMode};
use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use quest3d_formats::blp::{BlpFormat, BlpImage};

/// TSK-924 : le GPU accepte-t-il BC1/BC2/BC3 (DXT1/3/5) tels quels ? Detecte au demarrage par
/// `detecter_la_compression_bc_system` ; `false` tant que ce n'est pas fait (binaires d'apercu,
/// tests) -> chaine RGBA8. `QUEST3D_TEXTURES_BC=0` force le repli pour comparer.
static COMPRESSION_BC: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

pub fn compression_bc_supportee() -> bool {
    COMPRESSION_BC.get().copied().unwrap_or(false)
}

pub fn detecter_la_compression_bc_system(device: Option<Res<bevy::render::renderer::RenderDevice>>) {
    let forcee_off = quest3d_plateforme::env::var("QUEST3D_TEXTURES_BC").is_ok_and(|v| v == "0");
    let supportee = !forcee_off
        && device.is_some_and(|d| d.features().contains(bevy::render::render_resource::WgpuFeatures::TEXTURE_COMPRESSION_BC));
    let _ = COMPRESSION_BC.set(supportee);
    info!("[textures] compression BC {} (QUEST3D_TEXTURES_BC)", if supportee { "activee" } else { "indisponible : RGBA8" });
    // TSK-1107 : dans le releve du lancement, ce qui decide la memoire des textures.
    crate::memoire::noter(&format!(
        "textures : compression BC {}, plafond {} texels (QUEST3D_TEXTURE_MAX)",
        if supportee { "oui" } else { "non (RGBA8, 4 a 8 fois plus lourd)" },
        plafond_de_texture()
    ));
}

/// TSK-1170 : une peau composee (RGBA8 sRGB, sans mipmaps) passe en BC1 si elle est opaque, en BC3
/// si un texel n'est pas opaque : 8 fois (BC1) ou 4 fois (BC3) moins de memoire GPU. Laissee telle
/// quelle si le GPU n'accepte pas le BC, si ses cotes ne sont pas multiples de 4, sous Android (pas
/// d'encodeur) ou avec `QUEST3D_PEAUX_BC=0` (comparaison).
pub fn compresser_une_composition(image: Image) -> Image {
    let avant = image.data.as_ref().map_or(0, |d| d.len());
    let sortie = if !compression_bc_supportee() || quest3d_plateforme::env::var("QUEST3D_PEAUX_BC").is_ok_and(|v| v == "0") {
        image
    } else {
        compresser_en_bc(image)
    };
    bilan_des_peaux(avant, sortie.data.as_ref().map_or(0, |d| d.len()));
    sortie
}

/// TSK-1170 C03 : bilan cumule des peaux composees (octets RGBA8 produits, octets envoyes au GPU),
/// journalise toutes les 10 peaux pour comparer `QUEST3D_PEAUX_BC=0` et le defaut en jeu.
fn bilan_des_peaux(avant: usize, apres: usize) {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    static N: AtomicUsize = AtomicUsize::new(0);
    static AVANT: AtomicUsize = AtomicUsize::new(0);
    static APRES: AtomicUsize = AtomicUsize::new(0);
    let n = N.fetch_add(1, Relaxed) + 1;
    let (a, b) = (AVANT.fetch_add(avant, Relaxed) + avant, APRES.fetch_add(apres, Relaxed) + apres);
    if n.is_multiple_of(10) {
        info!("[textures] peaux composees : {n}, {:.1} Mo produits, {:.1} Mo envoyes au GPU", a as f64 / 1_048_576.0, b as f64 / 1_048_576.0);
    }
}

/// Le coeur de `compresser_une_composition`, sans la detection du GPU (pour les tests).
pub fn compresser_en_bc(image: Image) -> Image {
    #[cfg(any(target_os = "android", target_arch = "wasm32"))]
    {
        image
    }
    #[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
    {
        use ctt_intel_texture_compressor::{bc1, bc3, RgbaSurface};
        let (largeur, hauteur) = (image.width(), image.height());
        let format_source = image.texture_descriptor.format;
        let Some(donnees) = image.data.as_deref() else { return image };
        if format_source != TextureFormat::Rgba8UnormSrgb
            || largeur % 4 != 0
            || hauteur % 4 != 0
            || image.texture_descriptor.mip_level_count != 1
            || donnees.len() != (largeur * hauteur * 4) as usize
        {
            return image;
        }
        let surface = RgbaSurface { data: donnees, width: largeur, height: hauteur, stride: largeur * 4 };
        let opaque = donnees.as_chunks::<4>().0.iter().all(|p| p[3] == 255);
        let (blocs, format) = if opaque {
            (bc1::compress_blocks(&surface), TextureFormat::Bc1RgbaUnormSrgb)
        } else {
            (bc3::compress_blocks(&surface), TextureFormat::Bc3RgbaUnormSrgb)
        };
        let mut compressee = Image::new_uninit(
            Extent3d { width: largeur, height: hauteur, depth_or_array_layers: 1 },
            TextureDimension::D2,
            format,
            image.asset_usage,
        );
        compressee.data = Some(blocs);
        compressee.sampler = image.sampler.clone();
        compressee
    }
}

/// TSK-924 : image Bevy d'un BLP avec toute sa chaine de mipmaps -- en BC1/BC2/BC3 sans decodage
/// quand le GPU le permet, sinon en RGBA8 (niveaux du fichier, puis generes). Jusqu'ici seul le
/// niveau 0 etait televerse : scintillement au loin, et le filtre de mip du sampler sans effet.
pub fn image_depuis_blp(blp: &BlpImage, sampler: ImageSampler) -> Image {
    let taille = Extent3d { width: blp.width, height: blp.height, depth_or_array_layers: 1 };
    let compressee = if compression_bc_supportee() { blp.chaine_compressee() } else { None };
    let mut image = match compressee {
        Some((donnees, niveaux)) => {
            let format = match blp.format {
                BlpFormat::Dxt1 => TextureFormat::Bc1RgbaUnormSrgb,
                BlpFormat::Dxt3 => TextureFormat::Bc2RgbaUnormSrgb,
                BlpFormat::Dxt5 => TextureFormat::Bc3RgbaUnormSrgb,
                BlpFormat::Rgba8 => unreachable!("chaine_compressee rend None pour RGBA8"),
            };
            // `Image::new` compare (en debug) la taille des donnees au seul niveau 0 : avec la
            // chaine de mipmaps il panique. `new_uninit` + `data` evite l'assertion.
            let mut image = Image::new_uninit(taille, TextureDimension::D2, format, RenderAssetUsages::default());
            image.texture_descriptor.mip_level_count = niveaux;
            image.data = Some(donnees);
            image
        }
        None => {
            let (donnees, niveaux) = blp.chaine_rgba8();
            let mut image = Image::new_uninit(taille, TextureDimension::D2, TextureFormat::Rgba8UnormSrgb, RenderAssetUsages::default());
            image.texture_descriptor.mip_level_count = niveaux;
            image.data = Some(donnees);
            image
        }
    };
    image.sampler = sampler;
    abaisser_au_plafond(image, plafond_de_texture())
}

/// TSK-1107 : cote maximal (texels) d'une texture de decor ou de terrain chargee depuis un BLP.
/// Sous Android, 512 par defaut : les niveaux de mip plus grands ne sont pas televerses (une texture
/// 1024x1024 en RGBA8 avec ses mips passe de 5,3 a 1,3 Mio ; sans BC sur le GPU, tout est en RGBA8).
/// Ailleurs, aucun plafond : le bureau WotLK est inchange. `QUEST3D_TEXTURE_MAX` l'impose (0 : aucun).
pub fn plafond_de_texture() -> u32 {
    static PLAFOND: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *PLAFOND.get_or_init(|| plafond_depuis(quest3d_plateforme::env::var("QUEST3D_TEXTURE_MAX").ok().as_deref(), cfg!(target_os = "android")))
}

fn plafond_depuis(variable: Option<&str>, mobile: bool) -> u32 {
    match variable.and_then(|v| v.trim().parse::<u32>().ok()) {
        Some(n) => n,
        None if mobile => 512,
        None => 0,
    }
}

/// Octets d'un niveau `largeur` x `hauteur` dans `format` (formats produits par ce module seulement).
fn octets_du_niveau(format: TextureFormat, largeur: u32, hauteur: u32) -> Option<usize> {
    let blocs = |octets: usize| largeur.div_ceil(4) as usize * hauteur.div_ceil(4) as usize * octets;
    match format {
        TextureFormat::Rgba8UnormSrgb | TextureFormat::Rgba8Unorm => Some(largeur as usize * hauteur as usize * 4),
        TextureFormat::Bc1RgbaUnormSrgb => Some(blocs(8)),
        TextureFormat::Bc2RgbaUnormSrgb | TextureFormat::Bc3RgbaUnormSrgb | TextureFormat::Bc7RgbaUnormSrgb => Some(blocs(16)),
        _ => None,
    }
}

/// TSK-1107 : retire les premiers niveaux de mip d'une image tant que son plus grand cote depasse
/// `plafond` (0 : rien). Le niveau garde doit exister dans la chaine (une image sans mips reste
/// telle quelle) et, pour un format compresse, avoir des cotes multiples de 4 (exigence de wgpu).
/// Les UV etant normalises, le rendu ne change que par la finesse.
pub fn abaisser_au_plafond(mut image: Image, plafond: u32) -> Image {
    if plafond == 0 {
        return image;
    }
    let format = image.texture_descriptor.format;
    let compresse = format != TextureFormat::Rgba8UnormSrgb && format != TextureFormat::Rgba8Unorm;
    let (mut l, mut h) = (image.width(), image.height());
    let niveaux = image.texture_descriptor.mip_level_count;
    let Some(donnees) = image.data.as_ref() else { return image };
    let mut retires = 0u32;
    let mut debut = 0usize;
    while l.max(h) > plafond && retires + 1 < niveaux {
        let (l2, h2) = ((l / 2).max(1), (h / 2).max(1));
        if compresse && (l2 % 4 != 0 || h2 % 4 != 0) {
            break;
        }
        let Some(n) = octets_du_niveau(format, l, h) else { return image };
        if debut + n >= donnees.len() {
            break;
        }
        debut += n;
        retires += 1;
        (l, h) = (l2, h2);
    }
    if retires == 0 {
        return image;
    }
    let reste = donnees[debut..].to_vec();
    image.data = Some(reste);
    image.texture_descriptor.size = Extent3d { width: l, height: h, depth_or_array_layers: 1 };
    image.texture_descriptor.mip_level_count = niveaux - retires;
    image
}

/// TSK-1166 : comme `image_depuis_blp`, mais un BLP non compresse prend sa version BC7 de
/// GenAssets (`assets/textures_bc7/`, etape `textures`) quand elle existe et que le GPU accepte le
/// BC : 4 fois moins de memoire GPU. `QUEST3D_TEXTURES_BC7=0` l'ignore.
pub fn image_depuis_blp_de(blp: &BlpImage, chemin: &str, sampler: ImageSampler) -> Image {
    static DOSSIER: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
    let assets = DOSSIER.get_or_init(|| {
        let d = crate::chemins::racine().join("assets");
        let actif = quest3d_plateforme::env::var("QUEST3D_TEXTURES_BC7").map_or(true, |v| v != "0") && d.join(quest3d_assets::textures::DOSSIER).est_dossier();
        actif.then_some(d)
    });
    if blp.format == BlpFormat::Rgba8 && compression_bc_supportee() {
        if let Some(image) = assets.as_deref().and_then(|a| image_bc7(a, chemin, blp)) {
            let mut image = image;
            image.sampler = sampler;
            return abaisser_au_plafond(image, plafond_de_texture());
        }
    }
    image_depuis_blp(blp, sampler)
}

/// L'image BC7 precompressee de `chemin`, si elle existe et a la taille du BLP.
fn image_bc7(assets: &std::path::Path, chemin: &str, blp: &BlpImage) -> Option<Image> {
    let octets = quest3d_plateforme::fs::read(quest3d_assets::textures::chemin(assets, chemin)).ok()?;
    let t = quest3d_assets::textures::lire(&octets)?;
    if (t.largeur, t.hauteur) != (blp.width, blp.height) {
        return None;
    }
    let taille = Extent3d { width: t.largeur, height: t.hauteur, depth_or_array_layers: 1 };
    let mut image = Image::new_uninit(taille, TextureDimension::D2, TextureFormat::Bc7RgbaUnormSrgb, RenderAssetUsages::default());
    image.texture_descriptor.mip_level_count = t.niveaux;
    image.data = Some(t.donnees);
    Some(image)
}

pub fn tiled_image_sampler() -> ImageSampler {
    ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        address_mode_w: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        ..Default::default()
    })
}

#[cfg(all(test, not(any(target_os = "android", target_arch = "wasm32"))))]
mod tests_tsk1170 {
    use super::*;
    use quest3d_formats::blp::{decoder_rgba8, BlpFormat};

    fn image_rgba(l: u32, h: u32, alpha: impl Fn(u32) -> u8) -> Image {
        let mut d = Vec::with_capacity((l * h * 4) as usize);
        for i in 0..l * h {
            let (x, y) = (i % l, i / l);
            d.extend_from_slice(&[(x * 255 / l) as u8, (y * 255 / h) as u8, ((x ^ y) & 0xFF) as u8, alpha(i)]);
        }
        Image::new(Extent3d { width: l, height: h, depth_or_array_layers: 1 }, TextureDimension::D2, d, TextureFormat::Rgba8UnormSrgb, RenderAssetUsages::default())
    }

    /// Ecart moyen par canal entre l'image d'origine et sa version BC decodee.
    fn ecart_moyen(origine: &[u8], bc: &Image, format: BlpFormat) -> f64 {
        let d = decoder_rgba8(format, bc.width(), bc.height(), bc.data.as_deref().unwrap());
        origine.iter().zip(&d).map(|(a, b)| (*a as f64 - *b as f64).abs()).sum::<f64>() / origine.len() as f64
    }

    #[test]
    fn une_peau_opaque_passe_en_bc1_et_reste_fidele() {
        let img = image_rgba(512, 512, |_| 255);
        let origine = img.data.clone().unwrap();
        let bc = compresser_en_bc(img);
        assert_eq!(bc.texture_descriptor.format, TextureFormat::Bc1RgbaUnormSrgb);
        assert_eq!(bc.data.as_ref().unwrap().len(), 512 * 512 / 2, "8 fois moins que le RGBA8");
        let e = ecart_moyen(&origine, &bc, BlpFormat::Dxt1);
        assert!(e < 6.0, "ecart moyen par canal {e:.2}");
    }

    #[test]
    fn une_peau_avec_transparence_passe_en_bc3() {
        let img = image_rgba(256, 256, |i| if i % 7 == 0 { 0 } else { 255 });
        let origine = img.data.clone().unwrap();
        let bc = compresser_en_bc(img);
        assert_eq!(bc.texture_descriptor.format, TextureFormat::Bc3RgbaUnormSrgb);
        assert_eq!(bc.data.as_ref().unwrap().len(), 256 * 256, "4 fois moins que le RGBA8");
        assert!(ecart_moyen(&origine, &bc, BlpFormat::Dxt5) < 6.0);
    }

    #[test]
    fn une_taille_non_multiple_de_4_ou_un_autre_format_reste_intact() {
        let img = image_rgba(510, 512, |_| 255);
        assert_eq!(compresser_en_bc(img).texture_descriptor.format, TextureFormat::Rgba8UnormSrgb);
    }

    /// C02 : temps d'encodage d'une peau HD 2048x1024 et d'un atlas 3.3.5a 512x512 (`--nocapture`).
    #[test]
    fn temps_d_encodage() {
        for (l, h) in [(512u32, 512u32), (2048, 1024)] {
            let img = image_rgba(l, h, |_| 255);
            let t = quest3d_plateforme::time::Instant::now();
            let bc = compresser_en_bc(img);
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            println!("[TSK-1170] {l}x{h} : {ms:.2} ms, {} Ko au lieu de {} Ko", bc.data.as_ref().unwrap().len() / 1024, l * h * 4 / 1024);
            assert!(ms < 200.0, "{l}x{h} : {ms} ms");
        }
    }
}

#[cfg(test)]
mod tests_bc7 {
    use super::*;

    /// TSK-1166 : le fichier precompresse devient une image BC7 sRGB avec ses niveaux ; une taille
    /// differente du BLP (fichier perime) est refusee.
    #[test]
    fn la_texture_precompressee_devient_une_image_bc7() {
        let dossier = quest3d_plateforme::env::temp_dir().join(format!("q3d_bc7_{}", std::process::id()));
        let t = quest3d_assets::textures::TextureBc7 { largeur: 8, hauteur: 8, niveaux: 4, donnees: vec![0; quest3d_assets::textures::taille_des_niveaux(8, 8, 4)] };
        let f = quest3d_assets::textures::chemin(&dossier, r"World\Test\Mur.blp");
        quest3d_plateforme::fs::create_dir_all(f.parent().unwrap()).unwrap();
        quest3d_plateforme::fs::write(&f, quest3d_assets::textures::ecrire(&t)).unwrap();
        let blp = |l, h| BlpImage { width: l, height: h, format: BlpFormat::Rgba8, mip_data: Vec::new(), num_mipmaps: 1, niveaux_suivants: Vec::new() };
        let image = image_bc7(&dossier, r"world\test\mur.BLP", &blp(8, 8)).expect("image");
        assert_eq!(image.texture_descriptor.format, TextureFormat::Bc7RgbaUnormSrgb);
        assert_eq!(image.texture_descriptor.mip_level_count, 4);
        assert!(image_bc7(&dossier, r"World\Test\Mur.blp", &blp(16, 16)).is_none());
        assert!(image_bc7(&dossier, r"World\Test\Absent.blp", &blp(8, 8)).is_none());
        let _ = quest3d_plateforme::fs::remove_dir_all(dossier);
    }
}

/// TSK-1107 : plafond de resolution des textures (Android).
#[cfg(test)]
mod tests_plafond {
    use super::*;

    fn chaine(format: TextureFormat, cote: u32) -> Image {
        let (mut c, mut total, mut niveaux) = (cote, 0usize, 0u32);
        loop {
            total += octets_du_niveau(format, c, c).unwrap();
            niveaux += 1;
            if c == 1 {
                break;
            }
            c /= 2;
        }
        let mut image = Image::new_uninit(Extent3d { width: cote, height: cote, depth_or_array_layers: 1 }, TextureDimension::D2, format, RenderAssetUsages::default());
        image.texture_descriptor.mip_level_count = niveaux;
        image.data = Some((0..total).map(|i| (i % 251) as u8).collect());
        image
    }

    #[test]
    fn le_plafond_vaut_512_sous_android_et_rien_sur_le_bureau() {
        assert_eq!(plafond_depuis(None, true), 512);
        assert_eq!(plafond_depuis(None, false), 0);
        assert_eq!(plafond_depuis(Some("256"), false), 256);
        assert_eq!(plafond_depuis(Some("0"), true), 0);
        assert_eq!(plafond_depuis(Some("n'importe"), true), 512);
    }

    #[test]
    fn une_chaine_rgba8_perd_ses_grands_niveaux() {
        let image = chaine(TextureFormat::Rgba8UnormSrgb, 1024);
        let attendu: Vec<u8> = image.data.as_ref().unwrap()[1024 * 1024 * 4..].to_vec();
        let image = abaisser_au_plafond(image, 512);
        assert_eq!((image.width(), image.height(), image.texture_descriptor.mip_level_count), (512, 512, 10));
        assert_eq!(image.data.as_ref().unwrap(), &attendu, "le niveau 1 devient le niveau 0, octet pour octet");
    }

    #[test]
    fn une_chaine_bc_s_arrete_avant_un_cote_non_multiple_de_4() {
        let image = abaisser_au_plafond(chaine(TextureFormat::Bc1RgbaUnormSrgb, 256), 2);
        // 256 -> 4 : six niveaux retires, restent 4x4, 2x2 et 1x1 (un bloc de 8 octets chacun).
        assert_eq!((image.width(), image.texture_descriptor.mip_level_count), (4, 3));
        assert_eq!(image.data.as_ref().unwrap().len(), 3 * 8);
        let bc3 = abaisser_au_plafond(chaine(TextureFormat::Bc3RgbaUnormSrgb, 1024), 512);
        assert_eq!((bc3.width(), bc3.texture_descriptor.mip_level_count), (512, 10));
    }

    #[test]
    fn sans_mips_ou_sans_plafond_rien_ne_change() {
        let mut seule = chaine(TextureFormat::Rgba8UnormSrgb, 1024);
        seule.texture_descriptor.mip_level_count = 1;
        seule.data.as_mut().unwrap().truncate(1024 * 1024 * 4);
        assert_eq!(abaisser_au_plafond(seule, 256).width(), 1024);
        assert_eq!(abaisser_au_plafond(chaine(TextureFormat::Rgba8UnormSrgb, 1024), 0).width(), 1024);
        assert_eq!(abaisser_au_plafond(chaine(TextureFormat::Rgba8UnormSrgb, 256), 512).width(), 256);
    }
}
