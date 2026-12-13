//! TSK-1428 -- capture du direct sans copie pleine taille sur le fil principal.
//!
//! Voie GPU (par defaut quand le GPU sait faire du calcul) : quand une capture est due, le fil
//! principal ne fait que deposer une `Demande` (numero, instant de capture, hauteur du flux). Le
//! monde de rendu la recoit a l'extraction ; pour cette trame, la sortie de la fenetre principale
//! est redirigee vers une texture de capture recyclee (toutes les cameras, interface comprise, y
//! dessinent), puis, apres le graphe de rendu (`RenderGraphSystems::Finish`) :
//! 1. la texture est recopiee dans la chaine d'echange (meme passe que `Screenshot`) ;
//! 2. un shader de calcul WESL (`shaders/capture_i420.wesl`) la reduit a la taille du flux et
//!    ecrit de l'I420 dans un tampon de stockage ;
//! 3. ce tampon est copie dans un anneau de 3 tampons `MAP_READ`, relus par `map_async` sans
//!    attente ; le rappel remet la lecture (tampon encore projete) au fil `quest3d-stream`, qui
//!    encode directement depuis la memoire projetee puis libere l'emplacement.
//!
//! Si l'enregistrement (TSK-957, `Screenshot`) capture la meme trame, Bevy remplace notre sortie
//! par la sienne : le calcul lit alors la texture de `Screenshot` (sans recopie de notre part).
//!
//! Voie de repli (WebGL, GPU sans calcul, ou `QUEST3D_STREAM_CAPTURE=screenshot`) : l'ancien
//! chemin `Screenshot` ; la trame brute est convertie en I420 sur le fil de diffusion par
//! `convertir_en_i420`, reference CPU exacte du shader.

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::mpsc::SyncSender;
use std::sync::{Arc, Mutex};

use quest3d_plateforme::time::Instant;

use bevy::prelude::*;
use bevy::render::render_resource::binding_types::{storage_buffer_sized, texture_2d, uniform_buffer_sized};
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, Buffer, BufferDescriptor, BufferUsages, CachedComputePipelineId, CachedRenderPipelineId, CommandEncoderDescriptor,
    ComputePassDescriptor, ComputePipelineDescriptor, DownlevelFlags, Extent3d, LoadOp, MapMode, Operations, PipelineCache, RenderPassColorAttachment, RenderPassDescriptor, ShaderStages,
    SpecializedRenderPipelines, StoreOp, Texture, TextureDescriptor, TextureDimension, TextureFormat, TextureSampleType, TextureUsages, TextureView,
};
use bevy::render::renderer::{RenderAdapter, RenderDevice, RenderGraph, RenderGraphSystems, RenderQueue};
use bevy::render::sync_world::MainEntity;
use bevy::render::texture::OutputColorAttachment;
use bevy::render::view::screenshot::ScreenshotToScreenPipeline;
use bevy::render::view::{prepare_view_attachments, prepare_windows, ExtractedWindow, ViewTargetAttachments};
use bevy::render::{ExtractSchedule, Render, RenderApp, RenderStartup, RenderSystems};

use crate::diffusion::Statut;

/// Nombre d'emplacements de l'anneau de relecture.
pub const ANNEAU: usize = 3;

// ---------------------------------------------------------------------------------------------
// Ce qui part vers le fil de diffusion.

/// Une trame du direct : son numero, l'instant ou elle a ete demandee (horodatage du flux) et
/// l'image, brute (voie de repli) ou deja en I420 dans un tampon GPU projete (voie GPU).
pub struct TrameDiffusion {
    pub numero: u64,
    pub capturee: Instant,
    pub image: ImageCapturee,
}

pub enum ImageCapturee {
    /// Image de la fenetre, BGRA ou RGBA 8 bits, pleine taille.
    Brute { largeur: u32, hauteur: u32, bgra: bool, octets: Vec<u8> },
    /// I420 a la taille du flux, dans un emplacement de l'anneau (libere a la destruction).
    Gpu(LectureGpu),
}

/// Ce qu'il faut pour remettre une trame au fil de diffusion, depuis n'importe quel fil.
#[derive(Clone)]
pub struct Remise {
    pub envoi: SyncSender<TrameDiffusion>,
    /// Trames dans le canal, pas encore prises par le fil (le canal n'a pas de `len`).
    pub en_attente: Arc<AtomicUsize>,
    pub statut: Arc<Mutex<Statut>>,
}

impl Remise {
    /// Envoie sans jamais attendre ; canal plein ou ferme : la trame est jetee (comptee).
    pub fn remettre(&self, trame: TrameDiffusion) -> bool {
        self.en_attente.fetch_add(1, Ordering::SeqCst);
        if self.envoi.try_send(trame).is_ok() {
            return true;
        }
        self.en_attente.fetch_sub(1, Ordering::SeqCst);
        if let Ok(mut s) = self.statut.lock() {
            s.trames_jetees += 1;
        }
        false
    }

    /// Le fil ne suivra pas : inutile de capturer.
    pub fn sature(&self, capacite: usize) -> bool {
        self.en_attente.load(Ordering::SeqCst) >= capacite
    }

    pub fn sauter(&self) {
        if let Ok(mut s) = self.statut.lock() {
            s.trames_sautees += 1;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// I420 : disposition et reference CPU du shader.

/// Octets d'une image I420 (Y plein, U et V au quart).
pub fn taille_i420(largeur: u32, hauteur: u32) -> usize {
    largeur as usize * hauteur as usize * 3 / 2
}

/// Les trois plans d'une image I420 contigue.
pub fn plans_i420(octets: &[u8], largeur: u32, hauteur: u32) -> (&[u8], &[u8], &[u8]) {
    let plan = largeur as usize * hauteur as usize;
    let (y, reste) = octets[..taille_i420(largeur, hauteur)].split_at(plan);
    let (u, v) = reste.split_at(plan / 4);
    (y, u, v)
}

/// Encodage sRGB d'une composante lineaire (meme formule que `vers_srgb` du shader).
#[cfg(test)]
pub fn lineaire_vers_srgb(c: f32) -> f32 {
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// Decodage sRGB (ce que fait le GPU en lisant une vue `*Srgb`).
#[cfg(test)]
pub fn srgb_vers_lineaire(c: f32) -> f32 {
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn luma(p: [f32; 3]) -> u8 {
    (0.097_656_25f32.mul_add(p[2], 0.257_812_5f32.mul_add(p[0], 0.503_906_25 * p[1])) + 16.0) as u8
}

fn chroma_u(p: [f32; 3]) -> u8 {
    (0.4375f32.mul_add(p[2], (-0.148_437_5f32).mul_add(p[0], -0.289_062_5 * p[1])) + 128.0) as u8
}

fn chroma_v(p: [f32; 3]) -> u8 {
    ((-0.070_312_5f32).mul_add(p[2], 0.4375f32.mul_add(p[0], -0.367_187_5 * p[1])) + 128.0) as u8
}

/// Reduit une image BGRA/RGBA (moyenne entiere des texels couverts, comme `reduire_en_rgb`) et la
/// convertit en I420 avec les coefficients d'openh264 (BT.601 plage limitee) : reference exacte du
/// shader `capture_i420.wesl`, et conversion de la voie de repli. `cible` : largeur multiple de 8,
/// hauteur paire. `sortie` est reutilise d'une trame a l'autre.
#[allow(clippy::manual_checked_ops)] // TSK-1417 : trois divisions par le meme compte
pub fn convertir_en_i420(octets: &[u8], largeur: u32, hauteur: u32, bgra: bool, cible: (u32, u32), sortie: &mut Vec<u8>) {
    let (cw, ch) = (cible.0 as usize, cible.1 as usize);
    let (sw, sh) = (largeur as usize, hauteur as usize);
    sortie.clear();
    sortie.resize(taille_i420(cible.0, cible.1), 0);
    let (r_i, b_i) = if bgra { (2usize, 0usize) } else { (0, 2) };
    let pixel = |x: usize, y: usize| -> [u32; 3] {
        let x0 = x * sw / cw;
        let x1 = ((x + 1) * sw / cw).max(x0 + 1).min(sw);
        let y0 = y * sh / ch;
        let y1 = ((y + 1) * sh / ch).max(y0 + 1).min(sh);
        let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
        for yy in y0..y1 {
            let ligne = yy * sw * 4;
            for xx in x0..x1 {
                let p = ligne + xx * 4;
                if p + 3 < octets.len() {
                    r += u32::from(octets[p + r_i]);
                    g += u32::from(octets[p + 1]);
                    b += u32::from(octets[p + b_i]);
                    n += 1;
                }
            }
        }
        if n == 0 {
            [0, 0, 0]
        } else {
            [r / n, g / n, b / n]
        }
    };
    let f = |p: [u32; 3]| [p[0] as f32, p[1] as f32, p[2] as f32];
    let plan = cw * ch;
    let demi = cw / 2;
    let (plan_y, reste) = sortie.split_at_mut(plan);
    let (plan_u, plan_v) = reste.split_at_mut(plan / 4);
    for j in 0..ch / 2 {
        for i in 0..demi {
            let (x, y) = (2 * i, 2 * j);
            let a = pixel(x, y);
            let b = pixel(x + 1, y);
            let c = pixel(x, y + 1);
            let d = pixel(x + 1, y + 1);
            plan_y[y * cw + x] = luma(f(a));
            plan_y[y * cw + x + 1] = luma(f(b));
            plan_y[(y + 1) * cw + x] = luma(f(c));
            plan_y[(y + 1) * cw + x + 1] = luma(f(d));
            let m = [(a[0] + b[0] + c[0] + d[0]) as f32 / 4.0, (a[1] + b[1] + c[1] + d[1]) as f32 / 4.0, (a[2] + b[2] + c[2] + d[2]) as f32 / 4.0];
            plan_u[j * demi + i] = chroma_u(m);
            plan_v[j * demi + i] = chroma_v(m);
        }
    }
}

/// Groupes de travail du shader (blocs de 8 x 2 pixels, groupes de 8 x 8 blocs).
pub fn groupes_de_travail(cible: (u32, u32)) -> (u32, u32) {
    (cible.0.div_ceil(8).div_ceil(8), (cible.1 / 2).div_ceil(8))
}

/// Taille du tampon de sortie : l'I420 arrondi au mot de 4 octets (copie de tampon a tampon).
pub fn taille_du_tampon(cible: (u32, u32)) -> u64 {
    (taille_i420(cible.0, cible.1) as u64).div_ceil(4) * 4
}

// ---------------------------------------------------------------------------------------------
// Etat partage entre le monde principal et le monde de rendu.

const VOIE_INCONNUE: u8 = 0;
const VOIE_GPU: u8 = 1;
const VOIE_REPLI: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoieDeCapture {
    /// Le rendu n'a pas encore demarre.
    Inconnue,
    /// Calcul sur le GPU, anneau de tampons.
    Gpu,
    /// `Screenshot` et conversion sur le fil de diffusion.
    Repli,
}

/// Une capture demandee par le fil principal.
pub struct Demande {
    pub numero: u64,
    pub capturee: Instant,
    pub hauteur_cible: u32,
    /// Fenetre principale (entite du monde principal).
    pub fenetre: Entity,
    pub remise: Remise,
}

#[derive(Default)]
pub struct Partage {
    voie: AtomicU8,
    /// Une session de direct est ouverte (sinon le rendu libere ses textures et tampons).
    pub actif: AtomicBool,
    pub demande: Mutex<Option<Demande>>,
}

/// Ressource des deux mondes (meme `Arc`).
#[derive(Resource, Clone, Default)]
pub struct CaptureGpu(pub Arc<Partage>);

impl CaptureGpu {
    pub fn voie(&self) -> VoieDeCapture {
        match self.0.voie.load(Ordering::SeqCst) {
            VOIE_GPU => VoieDeCapture::Gpu,
            VOIE_REPLI => VoieDeCapture::Repli,
            _ => VoieDeCapture::Inconnue,
        }
    }

    pub fn fixer_la_voie(&self, voie: VoieDeCapture) {
        let v = match voie {
            VoieDeCapture::Gpu => VOIE_GPU,
            VoieDeCapture::Repli => VOIE_REPLI,
            VoieDeCapture::Inconnue => VOIE_INCONNUE,
        };
        self.0.voie.store(v, Ordering::SeqCst);
    }

    /// Depose une demande ; faux si la precedente n'a pas encore ete prise par le rendu.
    pub fn demander(&self, demande: Demande) -> bool {
        let Ok(mut d) = self.0.demande.lock() else { return false };
        if d.is_some() {
            return false;
        }
        *d = Some(demande);
        true
    }
}

/// Choix de la voie : GPU si le calcul est la (et pas de `QUEST3D_STREAM_CAPTURE=screenshot`).
pub fn choisir_la_voie(calcul: bool, forcer_le_repli: bool) -> VoieDeCapture {
    if calcul && !forcer_le_repli {
        VoieDeCapture::Gpu
    } else {
        VoieDeCapture::Repli
    }
}

// ---------------------------------------------------------------------------------------------
// Anneau de relecture.

const EMPLACEMENT_LIBRE: u8 = 0;
const EMPLACEMENT_PRIS: u8 = 1;

pub struct Emplacement {
    tampon: Buffer,
    etat: AtomicU8,
}

impl Emplacement {
    fn prendre(&self) -> bool {
        self.etat.compare_exchange(EMPLACEMENT_LIBRE, EMPLACEMENT_PRIS, Ordering::SeqCst, Ordering::SeqCst).is_ok()
    }
}

/// Une image I420 dans un emplacement projete ; l'emplacement est rendu a la destruction.
pub struct LectureGpu {
    emplacement: Arc<Emplacement>,
    pub largeur: u32,
    pub hauteur: u32,
}

impl LectureGpu {
    /// Donne les octets I420 (memoire projetee, sans copie) a `f`.
    pub fn lire<R>(&self, f: impl FnOnce(&[u8]) -> R) -> Option<R> {
        let taille = taille_i420(self.largeur, self.hauteur);
        let tranche = self.emplacement.tampon.slice(..);
        let vue = tranche.get_mapped_range().ok()?;
        Some(f(&vue[..taille.min(vue.len())]))
    }
}

impl Drop for LectureGpu {
    fn drop(&mut self) {
        self.emplacement.tampon.unmap();
        self.emplacement.etat.store(EMPLACEMENT_LIBRE, Ordering::SeqCst);
    }
}

// ---------------------------------------------------------------------------------------------
// Monde de rendu.

#[derive(Resource, Default)]
struct DemandeExtraite(Option<Demande>);

#[derive(Resource)]
struct PipelineDeCapture {
    disposition: BindGroupLayoutDescriptor,
    calcul: CachedComputePipelineId,
}

struct CibleDeCapture {
    taille: (u32, u32),
    format: TextureFormat,
    _texture: Texture,
    vue: TextureView,
}

struct Anneau {
    cible: (u32, u32),
    sortie: Buffer,
    uniforme: Buffer,
    emplacements: Vec<Arc<Emplacement>>,
}

struct CaptureEnCours {
    demande: Demande,
    cle: bevy::camera::NormalizedRenderTarget,
    fenetre: Entity,
    emplacement: Arc<Emplacement>,
    source: (u32, u32),
    cible: (u32, u32),
    blit: CachedRenderPipelineId,
}

#[derive(Resource, Default)]
struct EtatDeCapture {
    cible: Option<CibleDeCapture>,
    anneau: Option<Anneau>,
    en_cours: Option<CaptureEnCours>,
}

fn initialiser(mut commands: Commands, adaptateur: Res<RenderAdapter>, appareil: Res<RenderDevice>, pipeline_cache: Res<PipelineCache>, asset_server: Res<AssetServer>, partage: Res<CaptureGpu>) {
    let calcul = adaptateur.get_downlevel_capabilities().flags.contains(DownlevelFlags::COMPUTE_SHADERS) && appareil.limits().max_storage_buffers_per_shader_stage >= 1;
    let forcer = std::env::var("QUEST3D_STREAM_CAPTURE").is_ok_and(|v| v.eq_ignore_ascii_case("screenshot"));
    let voie = choisir_la_voie(calcul, forcer);
    partage.fixer_la_voie(voie);
    info!("[stream] capture du direct : {voie:?} (calcul GPU {calcul}, repli impose {forcer})");
    if voie != VoieDeCapture::Gpu {
        return;
    }
    let disposition = BindGroupLayoutDescriptor::new(
        "capture du direct : disposition",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (texture_2d(TextureSampleType::Float { filterable: false }), storage_buffer_sized(false, None), uniform_buffer_sized(false, std::num::NonZeroU64::new(32))),
        ),
    );
    let calcul = pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some("capture du direct : I420".into()),
        layout: vec![disposition.clone()],
        shader: asset_server.load("shaders/capture_i420.wesl"),
        entry_point: Some("principal".into()),
        zero_initialize_workgroup_memory: false,
        ..default()
    });
    commands.insert_resource(PipelineDeCapture { disposition, calcul });
}

fn extraire(partage: bevy::render::Extract<Res<CaptureGpu>>, mut demande: ResMut<DemandeExtraite>) {
    if let Ok(mut d) = partage.0.demande.lock() {
        if let Some(nouvelle) = d.take() {
            if let Some(ancienne) = demande.0.replace(nouvelle) {
                ancienne.remise.sauter();
            }
        }
    }
}

/// Avant `prepare_view_attachments` : redirige la sortie de la fenetre vers la texture de capture.
#[allow(clippy::too_many_arguments)]
fn preparer(
    partage: Res<CaptureGpu>,
    mut demande: ResMut<DemandeExtraite>,
    mut etat: ResMut<EtatDeCapture>,
    fenetres: Query<(MainEntity, &ExtractedWindow)>,
    mut sorties: ResMut<ViewTargetAttachments>,
    appareil: Res<RenderDevice>,
    pipeline_cache: Res<PipelineCache>,
    capture: Option<Res<PipelineDeCapture>>,
    recopie: Option<Res<ScreenshotToScreenPipeline>>,
    mut recopies: ResMut<SpecializedRenderPipelines<ScreenshotToScreenPipeline>>,
) {
    if let Some(c) = etat.en_cours.take() {
        // Le graphe n'a pas tourne (fenetre cachee, trame sautee) : rien n'est parti.
        c.emplacement.etat.store(EMPLACEMENT_LIBRE, Ordering::SeqCst);
        c.demande.remise.sauter();
    }
    if !partage.0.actif.load(Ordering::SeqCst) {
        etat.cible = None;
        etat.anneau = None;
        demande.0 = None;
        return;
    }
    let Some(d) = demande.0.take() else { return };
    let (Some(capture), Some(recopie)) = (capture, recopie) else {
        d.remise.sauter();
        return;
    };
    let Some((_, fenetre)) = fenetres.iter().find(|(e, _)| *e == d.fenetre) else {
        d.remise.sauter();
        return;
    };
    let (Some(_), Some(format)) = (fenetre.swap_chain_texture_view.as_ref(), fenetre.swap_chain_texture_view_format) else {
        d.remise.sauter();
        return;
    };
    let source = (fenetre.physical_width, fenetre.physical_height);
    if source.0 < 8 || source.1 < 2 {
        d.remise.sauter();
        return;
    }
    let blit = recopies.specialize(&pipeline_cache, &recopie, format);
    // Les deux pipelines doivent etre prets : une sortie redirigee sans recopie laisserait l'ecran vide.
    if pipeline_cache.get_render_pipeline(blit).is_none() || pipeline_cache.get_compute_pipeline(capture.calcul).is_none() {
        d.remise.sauter();
        return;
    }
    if etat.cible.as_ref().is_none_or(|c| c.taille != source || c.format != format) {
        let texture = appareil.create_texture(&TextureDescriptor {
            label: Some("capture du direct : image de la fenetre"),
            size: Extent3d { width: source.0, height: source.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let vue = texture.create_view(&default());
        etat.cible = Some(CibleDeCapture { taille: source, format, _texture: texture, vue });
    }
    let cible = crate::diffusion::dimensions_cibles(source.0, source.1, d.hauteur_cible);
    if etat.anneau.as_ref().is_none_or(|a| a.cible != cible) {
        let octets = taille_du_tampon(cible);
        let sortie = appareil.create_buffer(&BufferDescriptor { label: Some("capture du direct : I420"), size: octets, usage: BufferUsages::STORAGE | BufferUsages::COPY_SRC, mapped_at_creation: false });
        let uniforme = appareil.create_buffer(&BufferDescriptor { label: Some("capture du direct : parametres"), size: 32, usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST, mapped_at_creation: false });
        let emplacements = (0..ANNEAU)
            .map(|_| {
                let tampon = appareil.create_buffer(&BufferDescriptor { label: Some("capture du direct : relecture"), size: octets, usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST, mapped_at_creation: false });
                Arc::new(Emplacement { tampon, etat: AtomicU8::new(EMPLACEMENT_LIBRE) })
            })
            .collect();
        // Les lectures en cours gardent leur emplacement (Arc) jusqu'a leur liberation.
        etat.anneau = Some(Anneau { cible, sortie, uniforme, emplacements });
    }
    let Some(emplacement) = etat.anneau.as_ref().and_then(|a| a.emplacements.iter().find(|e| e.prendre()).cloned()) else {
        // Anneau plein : le fil de diffusion n'a pas encore rendu les trois tampons.
        d.remise.sauter();
        return;
    };
    let Some(fenetre_ref) = bevy::window::WindowRef::Entity(d.fenetre).normalize(None) else {
        emplacement.etat.store(EMPLACEMENT_LIBRE, Ordering::SeqCst);
        d.remise.sauter();
        return;
    };
    let cle = bevy::camera::NormalizedRenderTarget::Window(fenetre_ref);
    let Some(c) = etat.cible.as_ref() else { return };
    sorties.insert(cle.clone(), OutputColorAttachment::new(c.vue.clone(), format));
    let fenetre = d.fenetre;
    etat.en_cours = Some(CaptureEnCours { demande: d, cle, fenetre, emplacement, source, cible, blit });
}

/// Apres le graphe : recopie vers l'ecran, calcul I420, copie vers l'anneau, `map_async`.
#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
fn capturer(
    mut etat: ResMut<EtatDeCapture>,
    fenetres: Query<(MainEntity, &ExtractedWindow)>,
    sorties: Res<ViewTargetAttachments>,
    appareil: Res<RenderDevice>,
    file: Res<RenderQueue>,
    pipeline_cache: Res<PipelineCache>,
    capture: Option<Res<PipelineDeCapture>>,
    recopie: Option<Res<ScreenshotToScreenPipeline>>,
) {
    let Some(c) = etat.en_cours.take() else { return };
    let debut = Instant::now();
    let liberer = |c: CaptureEnCours| {
        c.emplacement.etat.store(EMPLACEMENT_LIBRE, Ordering::SeqCst);
        c.demande.remise.sauter();
    };
    let (Some(capture), Some(recopie), Some(cible), Some(anneau)) = (capture, recopie, etat.cible.as_ref(), etat.anneau.as_ref()) else {
        liberer(c);
        return;
    };
    let (Some(calcul), Some(blit)) = (pipeline_cache.get_compute_pipeline(capture.calcul), pipeline_cache.get_render_pipeline(c.blit)) else {
        liberer(c);
        return;
    };
    let Some(ecran) = fenetres.iter().find(|(e, _)| *e == c.fenetre).and_then(|(_, f)| f.swap_chain_texture_view.clone()) else {
        liberer(c);
        return;
    };
    // Notre sortie, ou celle d'un `Screenshot` (enregistrement) qui l'a remplacee pour cette trame.
    let Some(sortie) = sorties.get(&c.cle) else {
        liberer(c);
        return;
    };
    let la_notre = sortie.view.id() == cible.vue.id();
    let source = sortie.view.clone();
    let srgb = sortie.view_format.is_srgb();
    let mut encodeur = appareil.create_command_encoder(&CommandEncoderDescriptor { label: Some("capture du direct") });
    if la_notre {
        let groupe = appareil.create_bind_group("capture du direct : recopie", &pipeline_cache.get_bind_group_layout(&recopie.bind_group_layout), &BindGroupEntries::single(&cible.vue));
        let mut passe = encodeur.begin_render_pass(&RenderPassDescriptor {
            label: Some("capture du direct : recopie vers l'ecran"),
            color_attachments: &[Some(RenderPassColorAttachment { view: &ecran, depth_slice: None, resolve_target: None, ops: Operations { load: LoadOp::Clear(Default::default()), store: StoreOp::Store } })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        passe.set_pipeline(blit);
        passe.set_bind_group(0, &groupe, &[]);
        passe.draw(0..3, 0..1);
    }
    let mut parametres = [0u8; 32];
    for (i, v) in [c.source.0, c.source.1, c.cible.0, c.cible.1, u32::from(srgb), 0, 0, 0].into_iter().enumerate() {
        parametres[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    file.write_buffer(&anneau.uniforme, 0, &parametres);
    let groupe = appareil.create_bind_group(
        "capture du direct : calcul",
        &pipeline_cache.get_bind_group_layout(&capture.disposition),
        &BindGroupEntries::sequential((&source, anneau.sortie.as_entire_binding(), anneau.uniforme.as_entire_binding())),
    );
    {
        let mut passe = encodeur.begin_compute_pass(&ComputePassDescriptor { label: Some("capture du direct : I420"), timestamp_writes: None });
        passe.set_pipeline(calcul);
        passe.set_bind_group(0, &groupe, &[]);
        let (gx, gy) = groupes_de_travail(c.cible);
        passe.dispatch_workgroups(gx, gy, 1);
    }
    let octets = taille_du_tampon(c.cible);
    encodeur.copy_buffer_to_buffer(&anneau.sortie, 0, &c.emplacement.tampon, 0, octets);
    file.submit([encodeur.finish()]);
    let CaptureEnCours { demande, emplacement, cible, .. } = c;
    let pour_le_rappel = emplacement.clone();
    let Demande { numero, capturee, remise, .. } = demande;
    if let Ok(mut s) = remise.statut.lock() {
        s.mesure_capture.ajouter(debut.elapsed().as_secs_f64() * 1000.0);
        s.voie_capture = "GPU (calcul)".to_string();
    }
    emplacement.tampon.slice(..).map_async(MapMode::Read, move |resultat| {
        if resultat.is_err() {
            pour_le_rappel.etat.store(EMPLACEMENT_LIBRE, Ordering::SeqCst);
            remise.sauter();
            return;
        }
        // Le canal plein rend la trame : `LectureGpu` libere alors l'emplacement en se detruisant.
        let lecture = LectureGpu { emplacement: pour_le_rappel, largeur: cible.0, hauteur: cible.1 };
        remise.remettre(TrameDiffusion { numero, capturee, image: ImageCapturee::Gpu(lecture) });
    });
}

pub struct CaptureGpuPlugin;

impl Plugin for CaptureGpuPlugin {
    fn build(&self, app: &mut App) {
        let partage = CaptureGpu::default();
        app.insert_resource(partage.clone());
        let Some(rendu) = app.get_sub_app_mut(RenderApp) else {
            // Sans rendu (tests, serveur) : la voie de repli, jamais utilisee.
            partage.fixer_la_voie(VoieDeCapture::Repli);
            return;
        };
        rendu
            .insert_resource(partage)
            .init_resource::<DemandeExtraite>()
            .init_resource::<EtatDeCapture>()
            .add_systems(RenderStartup, initialiser)
            .add_systems(ExtractSchedule, extraire)
            .add_systems(Render, preparer.in_set(RenderSystems::PrepareViews).after(prepare_windows).before(prepare_view_attachments))
            .add_systems(RenderGraph, capturer.in_set(RenderGraphSystems::Finish));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image_de_test(largeur: u32, hauteur: u32) -> Vec<u8> {
        (0..largeur * hauteur).flat_map(|p| [(p * 7 % 251) as u8, (p / 3 % 253) as u8, (p * 13 % 241) as u8, 255]).collect()
    }

    /// La reference CPU donne les memes octets que l'ancien chemin (reduction `reduire_en_rgb`
    /// puis conversion d'openh264), a une unite pres (arrondis de la voie SIMD d'openh264).
    #[test]
    fn la_reference_i420_suit_openh264() {
        let (sw, sh) = (64u32, 36u32);
        let octets = image_de_test(sw, sh);
        for (bgra, cible) in [(true, (32u32, 18u32)), (false, (64, 36)), (true, (40, 24)), (false, (16, 8))] {
            let rgb = crate::diffusion::reduire_en_rgb(&octets, sw, sh, bgra, cible);
            let mut yuv = openh264::formats::YUVBuffer::new(cible.0 as usize, cible.1 as usize);
            yuv.read_rgb8(openh264::formats::RgbSliceU8::new(&rgb, (cible.0 as usize, cible.1 as usize)));
            use openh264::formats::YUVSource;
            let mut sortie = Vec::new();
            convertir_en_i420(&octets, sw, sh, bgra, cible, &mut sortie);
            let (y, u, v) = plans_i420(&sortie, cible.0, cible.1);
            for (nom, a, b) in [("Y", y, yuv.y()), ("U", u, yuv.u()), ("V", v, yuv.v())] {
                assert_eq!(a.len(), b.len(), "{nom} {cible:?}");
                let ecart = a.iter().zip(b).map(|(p, q)| (i16::from(*p) - i16::from(*q)).abs()).max().unwrap_or(0);
                assert!(ecart <= 1, "{nom} {cible:?} : ecart {ecart}");
            }
        }
    }

    #[test]
    fn disposition_des_tampons_i420() {
        assert_eq!(taille_i420(1280, 720), 1_382_400);
        assert_eq!(taille_i420(960, 540), 777_600);
        assert_eq!(taille_i420(1920, 1080), 3_110_400);
        // Largeur multiple de 8, hauteur paire : l'I420 tombe juste sur des mots de 4 octets.
        for cible in [(1280u32, 720u32), (960, 540), (1920, 1080), (8, 2), (1704, 958)] {
            assert_eq!(taille_du_tampon(cible) as usize, taille_i420(cible.0, cible.1), "{cible:?}");
            let plan = cible.0 * cible.1;
            assert_eq!(plan % 4, 0);
            assert_eq!((plan + plan / 4) % 4, 0, "debut de V aligne");
        }
        assert_eq!(groupes_de_travail((1280, 720)), (20, 45));
        assert_eq!(groupes_de_travail((960, 540)), (15, 34));
        let octets = vec![0u8; taille_i420(16, 4)];
        let (y, u, v) = plans_i420(&octets, 16, 4);
        assert_eq!((y.len(), u.len(), v.len()), (64, 16, 16));
    }

    /// Le reencodage sRGB du shader rend exactement les 256 niveaux lus par une vue sRGB.
    #[test]
    fn le_reencodage_srgb_est_exact() {
        for n in 0..=255u32 {
            let lineaire = srgb_vers_lineaire(n as f32 / 255.0);
            let retour = (lineaire_vers_srgb(lineaire).clamp(0.0, 1.0) * 255.0).round() as u32;
            assert_eq!(retour, n);
        }
    }

    #[test]
    fn voie_de_capture() {
        assert_eq!(choisir_la_voie(true, false), VoieDeCapture::Gpu);
        assert_eq!(choisir_la_voie(false, false), VoieDeCapture::Repli);
        assert_eq!(choisir_la_voie(true, true), VoieDeCapture::Repli);
        let c = CaptureGpu::default();
        assert_eq!(c.voie(), VoieDeCapture::Inconnue);
        c.fixer_la_voie(VoieDeCapture::Gpu);
        assert_eq!(c.voie(), VoieDeCapture::Gpu);
    }

    /// Le canal plein : la trame est jetee (comptee), le compteur d'attente revient a sa valeur.
    #[test]
    fn remise_sans_attente() {
        let (envoi, reception) = std::sync::mpsc::sync_channel::<TrameDiffusion>(1);
        let remise = Remise { envoi, en_attente: Arc::default(), statut: Arc::default() };
        let trame = |n| TrameDiffusion { numero: n, capturee: Instant::now(), image: ImageCapturee::Brute { largeur: 1, hauteur: 1, bgra: true, octets: vec![0; 4] } };
        assert!(remise.remettre(trame(0)));
        assert!(remise.sature(1));
        assert!(!remise.remettre(trame(1)));
        assert_eq!(remise.en_attente.load(Ordering::SeqCst), 1);
        assert_eq!(remise.statut.lock().unwrap().trames_jetees, 1);
        drop(reception);
        assert!(!remise.remettre(trame(2)));
        assert_eq!(remise.statut.lock().unwrap().trames_jetees, 2);
    }

    /// Execute `capture_i420.wesl` sur un vrai GPU sans fenetre (Vulkan, Metal, DX12 ; lavapipe
    /// convient) et compare l'I420 rendu a la reference CPU, octet pour octet a une unite pres :
    /// vue lineaire (RGBA et BGRA) et vue sRGB (reencodage du shader). Sans adaptateur : saute.
    #[test]
    fn le_shader_de_capture_suit_la_reference_cpu_sur_gpu() {
        use bevy::render::render_resource::{
            BindGroupDescriptor, BindGroupEntry, BindingResource, Origin3d, PipelineCompilationOptions, PollType, RawComputePipelineDescriptor, ShaderModuleDescriptor, ShaderSource,
            TexelCopyBufferLayout, TexelCopyTextureInfo, TextureAspect,
        };
        use bevy::render::settings::{Backends, WgpuSettings};
        let ressources = std::panic::catch_unwind(|| bevy::tasks::block_on(bevy::render::renderer::initialize_renderer(Backends::PRIMARY, None, &WgpuSettings::default())));
        let Ok(ressources) = ressources else {
            eprintln!("aucun adaptateur GPU : test saute");
            return;
        };
        let (appareil, file) = (ressources.0, ressources.1);
        eprintln!("adaptateur : {:?}", ressources.2.name);
        let wgpu = appareil.wgpu_device();
        let source = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/shaders/capture_i420.wesl")).unwrap();
        let module = appareil.create_and_validate_shader_module(ShaderModuleDescriptor { label: Some("capture_i420"), source: ShaderSource::Wgsl(source.into()) });
        let pipeline = wgpu.create_compute_pipeline(&RawComputePipelineDescriptor {
            label: Some("capture_i420"),
            layout: None,
            module: &module,
            entry_point: Some("principal"),
            compilation_options: PipelineCompilationOptions::default(),
            cache: None,
        });
        let cas = [
            ((61u32, 37u32), (40u32, 24u32), TextureFormat::Rgba8Unorm, false),
            ((64, 36), (32, 18), TextureFormat::Bgra8Unorm, true),
            ((50, 30), (24, 14), TextureFormat::Rgba8UnormSrgb, false),
            ((40, 22), (40, 22), TextureFormat::Bgra8UnormSrgb, true),
            ((20, 12), (48, 30), TextureFormat::Rgba8Unorm, false),
        ];
        for ((sw, sh), cible, format, bgra) in cas {
            let octets = image_de_test(sw, sh);
            let taille = Extent3d { width: sw, height: sh, depth_or_array_layers: 1 };
            let texture = wgpu.create_texture(&TextureDescriptor { label: None, size: taille, mip_level_count: 1, sample_count: 1, dimension: TextureDimension::D2, format, usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST, view_formats: &[] });
            file.write_texture(
                TexelCopyTextureInfo { texture: &texture, mip_level: 0, origin: Origin3d::ZERO, aspect: TextureAspect::All },
                &octets,
                TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * sw), rows_per_image: Some(sh) },
                taille,
            );
            let vue = texture.create_view(&Default::default());
            let octets_sortie = taille_du_tampon(cible);
            let sortie = wgpu.create_buffer(&BufferDescriptor { label: None, size: octets_sortie, usage: BufferUsages::STORAGE | BufferUsages::COPY_SRC, mapped_at_creation: false });
            let lecture = wgpu.create_buffer(&BufferDescriptor { label: None, size: octets_sortie, usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST, mapped_at_creation: false });
            let uniforme = wgpu.create_buffer(&BufferDescriptor { label: None, size: 32, usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST, mapped_at_creation: false });
            let mut parametres = Vec::new();
            for v in [sw, sh, cible.0, cible.1, u32::from(format.is_srgb()), 0, 0, 0] {
                parametres.extend_from_slice(&v.to_le_bytes());
            }
            file.write_buffer(&uniforme, 0, &parametres);
            let groupe = wgpu.create_bind_group(&BindGroupDescriptor {
                label: None,
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[
                    BindGroupEntry { binding: 0, resource: BindingResource::TextureView(&vue) },
                    BindGroupEntry { binding: 1, resource: sortie.as_entire_binding() },
                    BindGroupEntry { binding: 2, resource: uniforme.as_entire_binding() },
                ],
            });
            let mut encodeur = wgpu.create_command_encoder(&CommandEncoderDescriptor { label: None });
            {
                let mut passe = encodeur.begin_compute_pass(&ComputePassDescriptor { label: None, timestamp_writes: None });
                passe.set_pipeline(&pipeline);
                passe.set_bind_group(0, &groupe, &[]);
                let (gx, gy) = groupes_de_travail(cible);
                passe.dispatch_workgroups(gx, gy, 1);
            }
            encodeur.copy_buffer_to_buffer(&sortie, 0, &lecture, 0, octets_sortie);
            file.submit([encodeur.finish()]);
            lecture.slice(..).map_async(MapMode::Read, |r| r.expect("projection"));
            wgpu.poll(PollType::wait_indefinitely()).expect("attente du GPU");
            let gpu = lecture.slice(..).get_mapped_range().unwrap()[..taille_i420(cible.0, cible.1)].to_vec();
            lecture.unmap();
            let mut cpu = Vec::new();
            convertir_en_i420(&octets, sw, sh, bgra, cible, &mut cpu);
            assert_eq!(gpu.len(), cpu.len());
            let ecart = gpu.iter().zip(&cpu).map(|(a, b)| (i16::from(*a) - i16::from(*b)).abs()).max().unwrap_or(0);
            let differents = gpu.iter().zip(&cpu).filter(|(a, b)| a != b).count();
            eprintln!("{format:?} {sw}x{sh} -> {cible:?} : ecart max {ecart}, {differents} octets differents sur {}", cpu.len());
            assert!(ecart <= 1, "{format:?} {cible:?} : ecart {ecart}");
        }
    }

    /// `capture_i420.wesl` est du WGSL valide (naga), avec le point d'entree et la taille de groupe attendus.
    #[test]
    fn le_shader_de_capture_se_valide() {
        let source = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/shaders/capture_i420.wesl")).unwrap();
        let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty()).validate(&module).unwrap_or_else(|e| panic!("{e:?}"));
        let ep = module.entry_points.iter().find(|e| e.name == "principal").expect("principal");
        assert_eq!(ep.stage, naga::ShaderStage::Compute);
        assert_eq!(ep.workgroup_size, [8, 8, 1]);
    }
}
