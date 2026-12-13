//! TSK-1440 : ce que coute la fenetre `rendu:dessin:groupes_et_pipelines` (de la fin de
//! `PrepareResourcesFlush` au debut du graphe de rendu), 140 ms par image avec le pilote NVIDIA
//! 617.42 contre ~0 le 23/11 avec le 617.14.
//!
//! Mesures (actives avec le profil, `QUEST3D_PROFIL_SYSTEMES=1`, comme le reste de `profil_systemes`) :
//! - decoupe en temps : `rendu:dessin:groupes` (tout `PrepareBindGroups`), `rendu:groupes:fin:<systeme>`
//!   (instant ou un systeme connu de `PrepareBindGroups` a fini, compte depuis le debut de l'ensemble),
//!   `rendu:dessin:file_pipelines` (traitement de la file du `PipelineCache`), `rendu:dessin:avant_graphe`
//!   (de la fin de `PrepareBindGroups` a l'entree du graphe) et `rendu:dessin:debut_du_graphe`
//!   (systemes de `RenderGraphSystems::Begin`) ;
//! - objets GPU crees par image, d'apres les compteurs globaux d'identifiants de Bevy (chaque
//!   `BindGroup`, `Buffer`, `Texture`... recoit un identifiant d'un compteur atomique a sa creation) :
//!   par image entiere, pendant `PrepareBindGroups`, et de sa fin au debut du graphe ;
//! - etages (slabs) de materiaux bindless reconstruits par image, par type de materiau : un etage
//!   reconstruit recree un groupe de liaison qui porte jusqu'a 2048 textures ;
//! - etat du `PipelineCache` : pipelines au total, nouveaux (avec leur etiquette), en file, en
//!   creation, en erreur.
//!
//! Une ligne `[profil] TSK-1440 ...` est journalisee toutes les 5 s.
//!
//! Avec la feature Cargo `profil-systemes` (qui active `bevy/trace`), une couche `tracing` chronometre
//! en plus chaque systeme Bevy (span `system`) et journalise les 30 plus couteux toutes les 5 s.

use std::any::TypeId;
use std::collections::HashMap;
use std::num::NonZero;
use std::sync::Mutex;

use bevy::prelude::*;
use bevy::render::render_resource::{
    BindGroupId, BindGroupLayoutId, BufferId, CachedPipelineState, ComputePipelineId, PipelineCache, PipelineDescriptor, RenderPipelineId, SamplerId, TextureId,
    TextureViewId,
};
use quest3d_plateforme::time::{Duration, Instant};

use crate::profil_systemes;

/// Types d'objets GPU suivis (ordre des colonnes d'un `Releve`).
pub const NB_TYPES: usize = 8;
pub const NOMS_DES_OBJETS: [&str; NB_TYPES] =
    ["groupes de liaison", "tampons", "textures", "vues de texture", "echantillonneurs", "pipelines de rendu", "pipelines de calcul", "dispositions de groupes"];

/// Releve des compteurs globaux d'identifiants de Bevy. Un releve prend lui-meme un identifiant de
/// chaque type ; `crees_depuis` le retire.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Releve(pub [u32; NB_TYPES]);

pub fn relever() -> Releve {
    fn n(id: impl Into<NonZero<u32>>) -> u32 {
        id.into().get()
    }
    Releve([
        n(BindGroupId::new()),
        n(BufferId::new()),
        n(TextureId::new()),
        n(TextureViewId::new()),
        n(SamplerId::new()),
        n(RenderPipelineId::new()),
        n(ComputePipelineId::new()),
        n(BindGroupLayoutId::new()),
    ])
}

impl Releve {
    /// Objets crees entre le releve `avant` et celui-ci (sans l'identifiant pris par `avant`).
    pub fn crees_depuis(&self, avant: &Releve) -> [u32; NB_TYPES] {
        std::array::from_fn(|i| self.0[i].wrapping_sub(avant.0[i]).saturating_sub(1))
    }
}

/// Cumul d'objets crees sur une periode : somme et pire image.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cumul {
    pub images: u32,
    pub somme: [u64; NB_TYPES],
    pub pire: [u32; NB_TYPES],
}

impl Cumul {
    pub fn ajouter(&mut self, crees: [u32; NB_TYPES]) {
        self.images += 1;
        for (i, c) in crees.into_iter().enumerate() {
            self.somme[i] += u64::from(c);
            self.pire[i] = self.pire[i].max(c);
        }
    }

    pub fn moyenne(&self, i: usize) -> f64 {
        self.somme[i] as f64 / f64::from(self.images.max(1))
    }
}

/// Suit les groupes de liaison des etages de materiaux d'une image a l'autre : un etage dont le
/// groupe a change d'identifiant a ete reconstruit.
#[derive(Default)]
pub struct EtagesSuivis {
    precedents: HashMap<(TypeId, u32), Option<BindGroupId>>,
}

/// Bilan d'une image pour un type de materiau.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BilanDEtages {
    pub etages: u32,
    pub reconstruits: u32,
}

impl EtagesSuivis {
    /// Compare les groupes de liaison actuels (type, indice d'etage, groupe) a ceux de l'image
    /// precedente. Un etage nouveau dont le groupe existe compte comme reconstruit.
    pub fn comparer(&mut self, actuels: impl IntoIterator<Item = (TypeId, u32, Option<BindGroupId>)>) -> HashMap<TypeId, BilanDEtages> {
        let mut bilans: HashMap<TypeId, BilanDEtages> = HashMap::new();
        let mut vus = HashMap::new();
        for (ty, etage, groupe) in actuels {
            let b = bilans.entry(ty).or_default();
            b.etages += 1;
            let avant = self.precedents.get(&(ty, etage)).copied().flatten();
            if groupe.is_some() && groupe != avant {
                b.reconstruits += 1;
            }
            vus.insert((ty, etage), groupe);
        }
        self.precedents = vus;
        bilans
    }
}

/// Etat du `PipelineCache` a un instant.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EtatDesPipelines {
    pub total: usize,
    pub en_file: usize,
    pub en_creation: usize,
    pub prets: usize,
    pub en_erreur: usize,
}

/// Etat simplifie d'un pipeline (pour les tests sans GPU).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EtatDUnPipeline {
    EnFile,
    EnCreation,
    Pret,
    EnErreur,
}

impl From<&CachedPipelineState> for EtatDUnPipeline {
    fn from(e: &CachedPipelineState) -> Self {
        match e {
            CachedPipelineState::Queued => Self::EnFile,
            CachedPipelineState::Creating(_) => Self::EnCreation,
            CachedPipelineState::Ok(_) => Self::Pret,
            CachedPipelineState::Err(_) => Self::EnErreur,
        }
    }
}

pub fn etat_des_pipelines(etats: impl IntoIterator<Item = EtatDUnPipeline>) -> EtatDesPipelines {
    let mut e = EtatDesPipelines::default();
    for x in etats {
        e.total += 1;
        match x {
            EtatDUnPipeline::EnFile => e.en_file += 1,
            EtatDUnPipeline::EnCreation => e.en_creation += 1,
            EtatDUnPipeline::Pret => e.prets += 1,
            EtatDUnPipeline::EnErreur => e.en_erreur += 1,
        }
    }
    e
}

fn etiquette(d: &PipelineDescriptor) -> String {
    let (label, shader) = match d {
        PipelineDescriptor::RenderPipelineDescriptor(r) => (r.label.as_deref(), r.vertex.shader.path().map(|p| p.to_string())),
        PipelineDescriptor::ComputePipelineDescriptor(c) => (c.label.as_deref(), c.shader.path().map(|p| p.to_string())),
        PipelineDescriptor::MeshPipelineDescriptor(m) => (m.label.as_deref(), None),
    };
    match (label, shader) {
        (Some(l), _) => l.to_string(),
        (None, Some(s)) => format!("(sans etiquette) {s}"),
        (None, None) => "(sans etiquette)".to_string(),
    }
}

/// Etat partage des mesures du fil de rendu.
#[derive(Default)]
struct Etat {
    releve_image: Option<Releve>,
    releve_debut_groupes: Option<Releve>,
    releve_fin_groupes: Option<Releve>,
    t_debut_groupes: Option<Instant>,
    t_fin_groupes: Option<Instant>,
    t_avant_graphe: Option<Instant>,
    par_image: Cumul,
    pendant_les_groupes: Cumul,
    apres_les_groupes: Cumul,
    etages: EtagesSuivis,
    etages_par_type: HashMap<TypeId, (u32, u64)>,
    pipelines: EtatDesPipelines,
    pipelines_au_debut: Option<usize>,
    nouveaux_pipelines: HashMap<String, u32>,
    dernier_journal: Option<Instant>,
}

static ETAT: Mutex<Option<Etat>> = Mutex::new(None);

fn avec_l_etat<R>(f: impl FnOnce(&mut Etat) -> R) -> Option<R> {
    let mut g = ETAT.lock().ok()?;
    Some(f(g.get_or_insert_with(Etat::default)))
}

/// Debut d'image (`ExtractCommands`) : objets crees pendant l'image precedente ; journal toutes les 5 s.
pub fn debut_d_image_system() {
    if !profil_systemes::est_actif() {
        return;
    }
    let r = relever();
    let texte = avec_l_etat(|e| {
        if let Some(avant) = e.releve_image {
            e.par_image.ajouter(r.crees_depuis(&avant));
        }
        e.releve_image = Some(r);
        let debut = *e.dernier_journal.get_or_insert_with(Instant::now);
        if debut.elapsed() < Duration::from_secs(5) {
            return None;
        }
        e.dernier_journal = Some(Instant::now());
        let texte = journal(e);
        e.par_image = Cumul::default();
        e.pendant_les_groupes = Cumul::default();
        e.apres_les_groupes = Cumul::default();
        e.etages_par_type.clear();
        e.nouveaux_pipelines.clear();
        e.pipelines_au_debut = Some(e.pipelines.total);
        Some(texte)
    })
    .flatten();
    if let Some(t) = texte {
        info!("{t}");
    }
    #[cfg(feature = "profil-systemes")]
    if let Some(t) = couche::journal_des_systemes() {
        info!("{t}");
    }
}

fn nom_de_materiau(ty: TypeId) -> String {
    noms_des_materiaux().iter().find(|(t, _)| *t == ty).map(|(_, n)| n.to_string()).unwrap_or_else(|| format!("{ty:?}"))
}

fn noms_des_materiaux() -> Vec<(TypeId, &'static str)> {
    fn n<M: 'static>() -> (TypeId, &'static str) {
        let complet = std::any::type_name::<M>();
        (TypeId::of::<M>(), complet.rsplit("::").next().unwrap_or(complet))
    }
    vec![
        (TypeId::of::<StandardMaterial>(), "StandardMaterial"),
        n::<quest3d_monde::TerrainMaterial>(),
        n::<crate::water::WaterMaterial>(),
        n::<crate::sky::SkyMaterial>(),
        n::<crate::foliage::FoliageMaterial>(),
        n::<crate::foliage::MateriauFeuillageFusionne>(),
        n::<crate::light_fx::FlameMaterial>(),
        n::<crate::uv_animees::MateriauUvAnime>(),
    ]
}

fn journal(e: &Etat) -> String {
    let images = e.par_image.images.max(1);
    let objets = (0..NB_TYPES)
        .filter(|&i| e.par_image.somme[i] > 0)
        .map(|i| {
            format!(
                "{} {:.1}/image (max {}, dont {:.1} pendant PrepareBindGroups et {:.1} entre sa fin et le graphe)",
                NOMS_DES_OBJETS[i],
                e.par_image.moyenne(i),
                e.par_image.pire[i],
                e.pendant_les_groupes.moyenne(i),
                e.apres_les_groupes.moyenne(i)
            )
        })
        .collect::<Vec<_>>()
        .join(" | ");
    let mut etages: Vec<_> = e.etages_par_type.iter().map(|(t, (n, r))| (nom_de_materiau(*t), *n, *r)).collect();
    etages.sort_by_key(|(_, _, r)| std::cmp::Reverse(*r));
    let etages = etages
        .iter()
        .map(|(nom, n, r)| format!("{nom} {n} etage(s), {:.2} reconstruit(s)/image", *r as f64 / f64::from(images)))
        .collect::<Vec<_>>()
        .join(" | ");
    let p = &e.pipelines;
    let ajoutes = e.pipelines_au_debut.map(|d| p.total.saturating_sub(d)).unwrap_or(0);
    let mut nouveaux: Vec<_> = e.nouveaux_pipelines.iter().collect();
    nouveaux.sort_by_key(|(_, n)| std::cmp::Reverse(**n));
    let nouveaux = nouveaux.iter().take(12).map(|(l, n)| format!("{l} x{n}")).collect::<Vec<_>>().join(", ");
    format!(
        "[profil] TSK-1440 objets GPU crees ({} images) : {} ; etages de materiaux : {} ; PipelineCache : {} pipelines (+{} en 5 s), {} en file, {} en creation, {} prets, {} en erreur ; nouveaux : {}",
        e.par_image.images,
        if objets.is_empty() { "aucun".into() } else { objets },
        if etages.is_empty() { "aucun".into() } else { etages },
        p.total,
        ajoutes,
        p.en_file,
        p.en_creation,
        p.prets,
        p.en_erreur,
        if nouveaux.is_empty() { "aucun".into() } else { nouveaux }
    )
}

/// Debut de `PrepareBindGroups` (apres `PrepareResourcesFlush`).
pub fn debut_des_groupes_system() {
    if !profil_systemes::est_actif() {
        return;
    }
    let r = relever();
    avec_l_etat(|e| {
        e.t_debut_groupes = Some(Instant::now());
        e.releve_debut_groupes = Some(r);
    });
}

/// Instant de fin d'un systeme de `PrepareBindGroups`, compte depuis le debut de l'ensemble.
pub fn fin_de(nom: &'static str) -> impl FnMut() {
    move || {
        if !profil_systemes::est_actif() {
            return;
        }
        if let Some(Some(t)) = avec_l_etat(|e| e.t_debut_groupes) {
            profil_systemes::enregistrer(nom, t.elapsed());
        }
    }
}

/// Etages de materiaux reconstruits (apres `prepare_material_bind_groups`).
pub fn etages_de_materiaux_system(allocateurs: Option<Res<bevy::render::material_bind_groups::MaterialBindGroupAllocators>>) {
    if !profil_systemes::est_actif() {
        return;
    }
    let Some(allocateurs) = allocateurs else { return };
    let mut actuels = Vec::new();
    for (ty, allocateur) in allocateurs.iter() {
        // Bindless : `slab_count` etages ; sinon un groupe par materiau, parcouru jusqu'au premier trou.
        let n = allocateur.slab_count();
        let mut i = 0u32;
        loop {
            if n > 0 && i as usize >= n {
                break;
            }
            let Some(etage) = allocateur.get(bevy::render::material_bind_groups::MaterialBindGroupIndex(i)) else { break };
            actuels.push((*ty, i, etage.bind_group().map(|g| g.id())));
            i += 1;
        }
    }
    avec_l_etat(|e| {
        for (ty, b) in e.etages.comparer(actuels) {
            let c = e.etages_par_type.entry(ty).or_default();
            c.0 = b.etages;
            c.1 += u64::from(b.reconstruits);
        }
    });
}

/// Fin de `PrepareBindGroups` : duree de l'ensemble, objets crees pendant, puis traitement chronometre
/// de la file du `PipelineCache` (Bevy la retraite juste apres, sans travail restant) et son etat.
pub fn fin_des_groupes_system(mut cache: ResMut<PipelineCache>) {
    if !profil_systemes::est_actif() {
        return;
    }
    let r = relever();
    avec_l_etat(|e| {
        if let Some(t) = e.t_debut_groupes {
            profil_systemes::enregistrer("rendu:dessin:groupes", t.elapsed());
        }
        if let Some(avant) = e.releve_debut_groupes.take() {
            e.pendant_les_groupes.ajouter(r.crees_depuis(&avant));
        }
    });
    let avant = cache.pipelines().count();
    {
        let _c = profil_systemes::Chrono::demarrer("rendu:dessin:file_pipelines");
        cache.process_queue();
    }
    let etat = etat_des_pipelines(cache.pipelines().map(|p| EtatDUnPipeline::from(&p.state)));
    let nouveaux: Vec<String> = cache.pipelines().skip(avant).map(|p| etiquette(&p.descriptor)).collect();
    let r = relever();
    avec_l_etat(|e| {
        e.pipelines_au_debut.get_or_insert(avant);
        e.pipelines = etat;
        for n in nouveaux {
            *e.nouveaux_pipelines.entry(n).or_default() += 1;
        }
        e.releve_fin_groupes = Some(r);
        e.t_fin_groupes = Some(Instant::now());
    });
}

/// Dans `RenderGraph`, avant `RenderGraphSystems::Begin`.
pub fn avant_le_graphe_system() {
    if !profil_systemes::est_actif() {
        return;
    }
    avec_l_etat(|e| {
        if let Some(t) = e.t_fin_groupes.take() {
            profil_systemes::enregistrer("rendu:dessin:avant_graphe", t.elapsed());
        }
        e.t_avant_graphe = Some(Instant::now());
    });
}

/// Dans `RenderGraph`, apres `RenderGraphSystems::Begin` et avant `Render`.
pub fn apres_le_debut_du_graphe_system() {
    if !profil_systemes::est_actif() {
        return;
    }
    let r = relever();
    avec_l_etat(|e| {
        if let Some(t) = e.t_avant_graphe.take() {
            profil_systemes::enregistrer("rendu:dessin:debut_du_graphe", t.elapsed());
        }
        if let Some(avant) = e.releve_fin_groupes.take() {
            e.apres_les_groupes.ajouter(r.crees_depuis(&avant));
        }
    });
}

/// Pose les mesures dans le monde de rendu.
pub fn installer(rendu: &mut SubApp) {
    use bevy::render::renderer::{RenderGraph, RenderGraphSystems};
    use bevy::render::{Render, RenderSystems};
    use bevy::render::material_bind_groups::{prepare_material_bind_groups, write_material_bind_group_buffers};
    rendu.add_systems(Render, debut_d_image_system.in_set(RenderSystems::ExtractCommands));
    rendu.add_systems(
        Render,
        debut_des_groupes_system.in_set(RenderSystems::Prepare).after(RenderSystems::PrepareResourcesFlush).before(RenderSystems::PrepareBindGroups),
    );
    rendu.add_systems(
        Render,
        (
            fin_de("rendu:groupes:fin:materiaux").after(prepare_material_bind_groups),
            fin_de("rendu:groupes:fin:tampons_des_materiaux").after(write_material_bind_group_buffers),
            fin_de("rendu:groupes:fin:maillages").after(bevy::pbr::prepare_mesh_bind_groups),
            fin_de("rendu:groupes:fin:vues_des_maillages").after(bevy::pbr::prepare_mesh_view_bind_groups),
            fin_de("rendu:groupes:fin:interface").after(bevy::ui_render::prepare_uinodes),
            fin_de("rendu:groupes:fin:particules_hanabi").after(bevy_hanabi::EffectSystems::PrepareBindGroups),
            etages_de_materiaux_system.after(prepare_material_bind_groups),
        )
            .in_set(RenderSystems::PrepareBindGroups),
    );
    rendu.add_systems(Render, fin_des_groupes_system.after(RenderSystems::PrepareBindGroups).before(RenderSystems::Render));
    rendu.add_systems(
        RenderGraph,
        (
            avant_le_graphe_system.before(RenderGraphSystems::Begin),
            apres_le_debut_du_graphe_system.after(RenderGraphSystems::Begin).before(RenderGraphSystems::Render),
        ),
    );
}

/// Feature `profil-systemes` : chronometre chaque systeme Bevy d'apres ses spans `system` (`bevy/trace`).
#[cfg(feature = "profil-systemes")]
pub mod couche {
    use super::*;
    use bevy::log::tracing_subscriber::{layer::Context, registry::LookupSpan, Layer};
    use bevy::log::tracing::{field::Field, field::Visit, span::Attributes, span::Id, Subscriber};

    struct NomDeSysteme(String);
    struct Entree(Instant);

    #[derive(Default)]
    struct Visiteur(Option<String>);

    impl Visit for Visiteur {
        fn record_str(&mut self, field: &Field, value: &str) {
            if field.name() == "name" {
                self.0 = Some(value.to_string());
            }
        }
        fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
            if field.name() == "name" && self.0.is_none() {
                self.0 = Some(format!("{value:?}"));
            }
        }
    }

    /// Par systeme : appels, temps total, pire passage ; et debut de la periode.
    type Cumuls = (HashMap<String, (u32, Duration, Duration)>, Option<Instant>);
    static SYSTEMES: Mutex<Option<Cumuls>> = Mutex::new(None);

    pub struct CoucheDesSystemes;

    impl<S> Layer<S> for CoucheDesSystemes
    where
        S: Subscriber + for<'a> LookupSpan<'a>,
    {
        fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
            if attrs.metadata().name() != "system" {
                return;
            }
            let mut v = Visiteur::default();
            attrs.record(&mut v);
            if let (Some(nom), Some(span)) = (v.0, ctx.span(id)) {
                span.extensions_mut().insert(NomDeSysteme(nom));
            }
        }

        fn on_enter(&self, id: &Id, ctx: Context<'_, S>) {
            if !profil_systemes::est_actif() {
                return;
            }
            if let Some(span) = ctx.span(id) {
                let mut ext = span.extensions_mut();
                if ext.get_mut::<NomDeSysteme>().is_some() {
                    ext.replace(Entree(Instant::now()));
                }
            }
        }

        fn on_exit(&self, id: &Id, ctx: Context<'_, S>) {
            let Some(span) = ctx.span(id) else { return };
            let mut ext = span.extensions_mut();
            let Some(Entree(debut)) = ext.remove::<Entree>() else { return };
            let Some(NomDeSysteme(nom)) = ext.get_mut::<NomDeSysteme>() else { return };
            let d = debut.elapsed();
            if let Ok(mut s) = SYSTEMES.lock() {
                let (m, _) = s.get_or_insert_with(Default::default);
                let c = m.entry(nom.clone()).or_default();
                c.0 += 1;
                c.1 += d;
                c.2 = c.2.max(d);
            }
        }
    }

    /// Les 30 systemes les plus couteux des 5 dernieres secondes (temps total), puis remise a zero.
    pub fn journal_des_systemes() -> Option<String> {
        let mut s = SYSTEMES.lock().ok()?;
        let (m, depuis) = s.get_or_insert_with(Default::default);
        let debut = *depuis.get_or_insert_with(Instant::now);
        if debut.elapsed() < Duration::from_secs(5) {
            return None;
        }
        *depuis = Some(Instant::now());
        let mut v: Vec<_> = m.drain().collect();
        v.sort_by_key(|(_, c)| std::cmp::Reverse(c.1));
        let t = v
            .iter()
            .take(30)
            .map(|(n, (a, tot, pire))| format!("{n}: {a} appels, moy {:.2} ms, max {:.1} ms", tot.as_secs_f64() * 1000.0 / f64::from((*a).max(1)), pire.as_secs_f64() * 1000.0))
            .collect::<Vec<_>>()
            .join(" | ");
        Some(format!("[profil] systemes (bevy/trace, 5 s) : {t}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tsk1440_un_releve_ne_se_compte_pas_lui_meme() {
        // Echantillonneurs et pipelines de calcul : aucun autre test n'en cree (pas de GPU).
        let a = relever();
        let b = relever();
        let rien = b.crees_depuis(&a);
        assert_eq!((rien[4], rien[6]), (0, 0), "deux releves consecutifs sans creation : rien de cree");
        let _s = SamplerId::new();
        let _t = SamplerId::new();
        let _c = ComputePipelineId::new();
        let c = relever();
        let crees = c.crees_depuis(&b);
        assert_eq!((crees[4], crees[6]), (2, 1), "{crees:?}");
    }

    #[test]
    fn tsk1440_le_cumul_garde_moyenne_et_pire() {
        let mut c = Cumul::default();
        c.ajouter([4, 0, 0, 0, 0, 0, 0, 0]);
        c.ajouter([0, 0, 0, 0, 0, 0, 0, 2]);
        assert_eq!(c.images, 2);
        assert_eq!(c.moyenne(0), 2.0);
        assert_eq!(c.pire[0], 4);
        assert_eq!(c.pire[7], 2);
    }

    /// Critere du ticket : deux images identiques consecutives ne reconstruisent aucun etage.
    #[test]
    fn tsk1440_deux_images_identiques_ne_reconstruisent_aucun_etage() {
        let ty = TypeId::of::<StandardMaterial>();
        let (g0, g1) = (BindGroupId::new(), BindGroupId::new());
        let mut s = EtagesSuivis::default();
        let premiere = s.comparer([(ty, 0, Some(g0)), (ty, 1, Some(g1))]);
        assert_eq!(premiere[&ty], BilanDEtages { etages: 2, reconstruits: 2 }, "premiere image : deux groupes crees");
        let seconde = s.comparer([(ty, 0, Some(g0)), (ty, 1, Some(g1))]);
        assert_eq!(seconde[&ty], BilanDEtages { etages: 2, reconstruits: 0 });
        let g1b = BindGroupId::new();
        let troisieme = s.comparer([(ty, 0, Some(g0)), (ty, 1, Some(g1b)), (ty, 2, None)]);
        assert_eq!(troisieme[&ty], BilanDEtages { etages: 3, reconstruits: 1 }, "etage 1 reconstruit, etage 2 sans groupe");
    }

    #[test]
    fn tsk1440_l_etat_des_pipelines_se_compte() {
        use EtatDUnPipeline::*;
        let e = etat_des_pipelines([Pret, Pret, EnFile, EnCreation, EnErreur]);
        assert_eq!(e, EtatDesPipelines { total: 5, en_file: 1, en_creation: 1, prets: 2, en_erreur: 1 });
    }

    /// Les bornes ajoutees au monde de rendu s'ordonnent sans cycle dans `Render` et `RenderGraph`.
    #[test]
    fn tsk1440_les_bornes_s_ordonnent_sans_cycle() {
        use bevy::render::renderer::RenderGraph;
        use bevy::ecs::schedule::ScheduleLabel;
        use bevy::render::Render;
        let mut rendu = SubApp::new();
        rendu.add_schedule(Render::base_schedule());
        rendu.add_schedule(RenderGraph::base_schedule());
        installer(&mut rendu);
        let monde = rendu.world_mut();
        for etiquette in [Render.intern(), RenderGraph.intern()] {
            monde.schedule_scope(etiquette, |w, s| s.initialize(w).map_err(|e| format!("{e:?}"))).expect("ordre des bornes");
        }
    }

    #[test]
    fn tsk1440_le_journal_nomme_les_materiaux() {
        let mut e = Etat::default();
        e.par_image.ajouter([3, 0, 0, 0, 0, 0, 0, 0]);
        e.pendant_les_groupes.ajouter([2, 0, 0, 0, 0, 0, 0, 0]);
        e.etages_par_type.insert(TypeId::of::<StandardMaterial>(), (14, 3));
        e.nouveaux_pipelines.insert("pbr_opaque_mesh_pipeline".into(), 2);
        let t = journal(&e);
        assert!(t.contains("groupes de liaison 3.0/image (max 3, dont 2.0 pendant PrepareBindGroups"), "{t}");
        assert!(t.contains("StandardMaterial 14 etage(s), 3.00 reconstruit(s)/image"), "{t}");
        assert!(t.contains("pbr_opaque_mesh_pipeline x2"), "{t}");
    }
}
