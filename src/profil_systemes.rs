//! TSK-767 -- chronomètre optionnel des systèmes par trame. Actif seulement avec
//! `QUEST3D_PROFIL_SYSTEMES=1` ; sinon un `Chrono` ne mesure rien. Toutes les 5 s, une ligne
//! `[profil]` donne par système : appels, moyenne et pire cas en millisecondes.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use quest3d_plateforme::time::{Duration, Instant};

#[derive(Default)]
struct Cumul {
    appels: u32,
    total: Duration,
    pire: Duration,
}

struct Etat {
    cumuls: HashMap<&'static str, Cumul>,
    dernier_rapport: Instant,
    cycles_de_rapport: u8,
}

static ETAT: OnceLock<Mutex<Etat>> = OnceLock::new();

/// Le profil est-il demande (`QUEST3D_PROFIL_SYSTEMES=1`) ? Sert aux diagnostics periodiques.
pub fn est_actif() -> bool {
    actif()
}

/// TSK-962 : le panneau en jeu ou l'export par trame mesurent aussi, sans la variable d'environnement.
pub static MESURE_DEMANDEE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn actif() -> bool {
    static ACTIF: OnceLock<bool> = OnceLock::new();
    *ACTIF.get_or_init(|| quest3d_plateforme::env::var("QUEST3D_PROFIL_SYSTEMES").is_ok_and(|v| v == "1")) || MESURE_DEMANDEE.load(std::sync::atomic::Ordering::Relaxed)
}

/// TSK-962 : une ligne du dernier instantane (une seconde) : systeme, appels, moyenne, pire, total en ms.
#[derive(Debug, Clone, PartialEq)]
pub struct LigneDeProfil {
    pub nom: &'static str,
    pub appels: u32,
    pub moyenne_ms: f64,
    pub pire_ms: f64,
    pub total_ms: f64,
}

static INSTANTANE: OnceLock<Mutex<Vec<LigneDeProfil>>> = OnceLock::new();
static TRAME_COURANTE: OnceLock<Mutex<HashMap<&'static str, Duration>>> = OnceLock::new();

/// Le dernier instantane, trie par temps total decroissant.
pub fn instantane() -> Vec<LigneDeProfil> {
    INSTANTANE.get().and_then(|m| m.lock().ok()).map(|v| v.clone()).unwrap_or_default()
}

/// TSK-962 : les systemes de la trame en cours (vides par `export_par_trame_system`).
pub fn prendre_la_trame() -> HashMap<&'static str, Duration> {
    TRAME_COURANTE.get().and_then(|m| m.lock().ok()).map(|mut m| std::mem::take(&mut *m)).unwrap_or_default()
}

fn instantane_depuis(cumuls: &HashMap<&'static str, Cumul>) -> Vec<LigneDeProfil> {
    let mut lignes: Vec<LigneDeProfil> = cumuls
        .iter()
        .map(|(n, c)| LigneDeProfil {
            nom: n,
            appels: c.appels,
            moyenne_ms: c.total.as_secs_f64() * 1000.0 / c.appels.max(1) as f64,
            pire_ms: c.pire.as_secs_f64() * 1000.0,
            total_ms: c.total.as_secs_f64() * 1000.0,
        })
        .collect();
    lignes.sort_by(|a, b| b.total_ms.total_cmp(&a.total_ms));
    lignes
}

/// Mesure jusqu'à sa destruction (donc aussi sur un `return` anticipé).
pub struct Chrono(Option<(&'static str, Instant)>);

impl Chrono {
    pub fn demarrer(nom: &'static str) -> Self {
        Chrono(actif().then(|| (nom, Instant::now())))
    }

    /// TSK-1061 : chrono a nom construit (une famille, une racine). Les noms sont internes une
    /// seule fois ; rien n'est construit quand la mesure est coupee.
    pub fn demarrer_nomme(prefixe: &str, nom: &str) -> Self {
        if !actif() {
            return Chrono(None);
        }
        Chrono(Some((interner(prefixe, nom), Instant::now())))
    }
}

fn interner(prefixe: &str, nom: &str) -> &'static str {
    static NOMS: OnceLock<Mutex<HashMap<String, &'static str>>> = OnceLock::new();
    let cle = format!("{prefixe}{nom}");
    let Ok(mut noms) = NOMS.get_or_init(|| Mutex::new(HashMap::new())).lock() else { return "chrono_nomme" };
    if let Some(n) = noms.get(&cle) {
        return n;
    }
    let n: &'static str = Box::leak(cle.clone().into_boxed_str());
    noms.insert(cle, n);
    n
}

impl Drop for Chrono {
    fn drop(&mut self) {
        let Some((nom, debut)) = self.0 else { return };
        enregistrer(nom, debut.elapsed());
    }
}

/// TSK-1061 : bornes de la trame (monde principal, monde de rendu). Chaque borne note l'instant
/// et compte la duree depuis la borne precedente du meme monde.
#[derive(Clone, Copy)]
pub enum Borne {
    PrincipalDebut,
    PrincipalAvantTransformes,
    PrincipalApresVisibilite,
    PrincipalFin,
    RenduDebut,
    RenduApresClassement,
    RenduApresPreparation,
    RenduFin,
    PhysiqueDebut,
    PhysiqueFin,
    /// TSK-1133 : decoupe de `actifs_vues_files` (debut de CreateViews, de Specialize, de Queue).
    RenduAvantVues,
    RenduAvantSpecialisation,
    RenduAvantFiles,
    /// TSK-991 (2026-12-04) : decoupe de `rendu:dessin` dans le graphe de rendu (`RenderGraph`) : debut
    /// du graphe (`RenderGraphSystems::Begin`), fin de l'encodage des vues (apres `camera_driver`, avant
    /// `Submit`), fin de la soumission (`Finish`). La presentation se lit de `Finish` a `Cleanup`.
    RenduGrapheDebut,
    RenduGrapheEncode,
    RenduGrapheSoumis,
}

const NB_BORNES: usize = 16;

static BORNES: Mutex<[Option<Instant>; NB_BORNES]> = Mutex::new([None; NB_BORNES]);

pub fn borne(b: Borne) {
    if !actif() {
        return;
    }
    let maintenant = Instant::now();
    let Ok(mut bornes) = BORNES.lock() else { return };
    let i = b as usize;
    let depuis = |j: usize, bornes: &[Option<Instant>; NB_BORNES]| bornes[j].map(|t| maintenant.saturating_duration_since(t));
    let mesures: &[(&'static str, Option<Duration>)] = match b {
        Borne::PrincipalDebut | Borne::RenduDebut | Borne::PhysiqueDebut => &[],
        Borne::PhysiqueFin => &[("principal:physique", depuis(8, &bornes))],
        Borne::PrincipalAvantTransformes => &[("principal:first_a_update", depuis(0, &bornes))],
        Borne::PrincipalApresVisibilite => &[("principal:transformes_et_visibilite", depuis(1, &bornes))],
        Borne::PrincipalFin => &[("principal:fin_de_post_update", depuis(2, &bornes)), ("principal:total", depuis(0, &bornes))],
        Borne::RenduApresClassement => &[("rendu:actifs_vues_files", depuis(4, &bornes)), ("rendu:files", depuis(12, &bornes))],
        Borne::RenduAvantVues => &[("rendu:actifs", depuis(4, &bornes))],
        Borne::RenduAvantSpecialisation => &[("rendu:vues", depuis(10, &bornes))],
        Borne::RenduAvantFiles => &[("rendu:specialisation", depuis(11, &bornes))],
        Borne::RenduApresPreparation => &[("rendu:preparation", depuis(5, &bornes))],
        Borne::RenduGrapheDebut => &[("rendu:dessin:groupes_et_pipelines", depuis(6, &bornes))],
        Borne::RenduGrapheEncode => &[("rendu:dessin:encodage_des_vues", depuis(13, &bornes))],
        Borne::RenduGrapheSoumis => &[("rendu:dessin:soumission", depuis(14, &bornes))],
        Borne::RenduFin => &[("rendu:dessin", depuis(6, &bornes)), ("rendu:dessin:presentation", depuis(15, &bornes)), ("rendu:total", depuis(4, &bornes))],
    };
    let mesures: Vec<(&'static str, Duration)> = mesures.iter().filter_map(|(n, d)| d.map(|d| (*n, d))).collect();
    bornes[i] = Some(maintenant);
    drop(bornes);
    for (n, d) in mesures {
        enregistrer(n, d);
    }
}

/// TSK-991 (2026-12-04) : debut de l'encodage d'une vue 3D (premier systeme du `Core3d` de la camera).
static DEBUT_DE_VUE: Mutex<Option<Instant>> = Mutex::new(None);

pub fn debut_de_vue_3d() {
    if !actif() {
        return;
    }
    if let Ok(mut d) = DEBUT_DE_VUE.lock() {
        *d = Some(Instant::now());
    }
}

/// Le nom de la mesure d'encodage d'une vue 3D d'apres l'ordre de sa camera : 0 la camera 1, 3 la
/// camera du joueur 2 (`quest3d_multi::vues::ORDRE_CAMERA_2`).
pub fn nom_de_vue_3d(ordre: isize) -> &'static str {
    match ordre {
        0 => "rendu:encodage_vue_3d:camera_1",
        3 => "rendu:encodage_vue_3d:camera_2",
        _ => "rendu:encodage_vue_3d:autre",
    }
}

/// Fin de l'encodage d'une vue 3D (dernier systeme de son `Core3d`) : temps CPU passe a enregistrer
/// ses passes (prepasse, opaque, transparent, post-traitements), une mesure par camera.
pub fn fin_de_vue_3d(ordre: isize) {
    if !actif() {
        return;
    }
    let debut = DEBUT_DE_VUE.lock().ok().and_then(|mut d| d.take());
    if let Some(debut) = debut {
        enregistrer(nom_de_vue_3d(ordre), debut.elapsed());
    }
}

/// Ajoute une duree mesuree au cumul du systeme `nom` et a la trame courante.
pub fn enregistrer(nom: &'static str, duree: Duration) {
    {
        let etat = ETAT.get_or_init(|| Mutex::new(Etat { cumuls: HashMap::new(), dernier_rapport: Instant::now(), cycles_de_rapport: 0 }));
        let Ok(mut e) = etat.lock() else { return };
        let c = e.cumuls.entry(nom).or_default();
        c.appels += 1;
        c.total += duree;
        c.pire = c.pire.max(duree);
        if let Ok(mut t) = TRAME_COURANTE.get_or_init(|| Mutex::new(HashMap::new())).lock() {
            *t.entry(nom).or_default() += duree;
        }
        // TSK-962 : instantane chaque seconde pour le panneau ; journal toutes les 5 s comme avant.
        let ecoule = e.dernier_rapport.elapsed();
        if ecoule >= Duration::from_secs(1) {
            let lignes = instantane_depuis(&e.cumuls);
            if let Ok(mut i) = INSTANTANE.get_or_init(|| Mutex::new(Vec::new())).lock() {
                *i = lignes.clone();
            }
            let cycle = e.cycles_de_rapport;
            e.cycles_de_rapport = (cycle + 1) % 5;
            if cycle == 4 {
                let texte = lignes
                    .iter()
                    .map(|l| format!("{}: {} appels, moy {:.2} ms, max {:.1} ms", l.nom, l.appels, l.moyenne_ms, l.pire_ms))
                    .collect::<Vec<_>>()
                    .join(" | ");
                bevy::log::info!("[profil] {texte}");
            }
            e.cumuls.clear();
            e.dernier_rapport = Instant::now();
        }
    }
}

// ---------------------------------------------------------------------------------------------
// TSK-991 (2026-12-04) : appels de dessin par vue. Le fil de rendu passait 136 a 219 ms par image dans
// `rendu:dessin` (encodage des vues) en ecran partage ; ce releve dit ce que chaque camera dessine.
// ---------------------------------------------------------------------------------------------

/// Ce qu'une phase de rendu d'une vue contient a l'image : lots multi-dessines (un appel indirect
/// par lot), bacs groupables (un appel chacun), maillages non groupables et elements hors maillage
/// (un appel chacun).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ComptesDePhase {
    pub lots_multi: usize,
    pub bacs: usize,
    pub seuls: usize,
    pub hors_maillage: usize,
}

impl ComptesDePhase {
    /// Appels de dessin (borne basse : un lot multi-dessine compte un appel).
    pub fn appels(&self) -> usize {
        self.lots_multi + self.bacs + self.seuls + self.hors_maillage
    }

    pub fn de<BPI: bevy::render::render_phase::BinnedPhaseItem>(phase: &bevy::render::render_phase::BinnedRenderPhase<BPI>) -> Self {
        Self {
            lots_multi: phase.multidrawable_meshes.len(),
            bacs: phase.batchable_meshes.len(),
            seuls: phase.unbatchable_meshes.values().map(|u| u.entities.len()).sum(),
            hors_maillage: phase.non_mesh_items.values().map(|n| n.entities.len()).sum(),
        }
    }
}

/// Les appels d'une vue (camera) a l'image.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppelsDeVue {
    pub ordre: isize,
    pub opaque: ComptesDePhase,
    pub masque: ComptesDePhase,
    pub prepasse: ComptesDePhase,
    pub transparents: usize,
}

impl AppelsDeVue {
    pub fn total(&self) -> usize {
        self.opaque.appels() + self.masque.appels() + self.prepasse.appels() + self.transparents
    }

    /// Une ligne lisible (panneau, journal).
    pub fn ligne(&self) -> String {
        let p = |c: &ComptesDePhase| format!("{} (multi {}, bacs {}, seuls {}, autres {})", c.appels(), c.lots_multi, c.bacs, c.seuls, c.hors_maillage);
        format!(
            "vue d'ordre {} : {} appels ; opaques {} ; masques {} ; prepasse {} ; transparents {}",
            self.ordre,
            self.total(),
            p(&self.opaque),
            p(&self.masque),
            p(&self.prepasse),
            self.transparents
        )
    }
}

static APPELS_PAR_VUE: Mutex<Vec<AppelsDeVue>> = Mutex::new(Vec::new());

static PASSES_CPU: Mutex<Vec<crate::profileur::PasseGpu>> = Mutex::new(Vec::new());

/// Temps CPU d'encodage des passes par vue (pose par le panneau, lu par lui).
pub fn poser_les_passes_cpu(p: Vec<crate::profileur::PasseGpu>) {
    if let Ok(mut v) = PASSES_CPU.lock() {
        *v = p;
    }
}

pub fn passes_cpu() -> Vec<crate::profileur::PasseGpu> {
    PASSES_CPU.lock().map(|v| v.clone()).unwrap_or_default()
}

/// Le dernier releve des appels par vue (cameras 3D, par ordre croissant).
pub fn appels_par_vue() -> Vec<AppelsDeVue> {
    APPELS_PAR_VUE.lock().map(|v| v.clone()).unwrap_or_default()
}

/// Monde de rendu, apres le tri des phases : compte les appels de chaque vue 3D (seulement profil
/// actif). Toutes les 5 s, une ligne `[profil] appels` par vue au journal.
#[allow(clippy::type_complexity)] // systeme Bevy (ressources de phases)
pub fn compter_les_appels_par_vue_system(
    vues: bevy::prelude::Query<(&bevy::render::view::ExtractedView, &bevy::render::camera::ExtractedCamera)>,
    opaques: Option<bevy::prelude::Res<bevy::render::render_phase::ViewBinnedRenderPhases<bevy::core_pipeline::core_3d::Opaque3d>>>,
    masques: Option<bevy::prelude::Res<bevy::render::render_phase::ViewBinnedRenderPhases<bevy::core_pipeline::core_3d::AlphaMask3d>>>,
    prepasses: Option<bevy::prelude::Res<bevy::render::render_phase::ViewBinnedRenderPhases<bevy::core_pipeline::prepass::Opaque3dPrepass>>>,
    transparents: Option<bevy::prelude::Res<bevy::render::render_phase::ViewSortedRenderPhases<bevy::core_pipeline::core_3d::Transparent3d>>>,
    mut dernier_journal: bevy::prelude::Local<Option<Instant>>,
) {
    if !actif() {
        return;
    }
    let mut releve: Vec<AppelsDeVue> = vues
        .iter()
        .filter_map(|(vue, camera)| {
            let cle = vue.retained_view_entity;
            let opaque = opaques.as_ref().and_then(|p| p.0.get(&cle)).map(ComptesDePhase::de);
            let masque = masques.as_ref().and_then(|p| p.0.get(&cle)).map(ComptesDePhase::de);
            let transparents = transparents.as_ref().and_then(|p| p.0.get(&cle)).map(|p| p.items.len());
            // Une vue sans phase 3D (camera 2D, vue d'ombre) n'est pas une vue 3D.
            (opaque.is_some() || masque.is_some() || transparents.is_some()).then(|| AppelsDeVue {
                ordre: camera.order,
                opaque: opaque.unwrap_or_default(),
                masque: masque.unwrap_or_default(),
                prepasse: prepasses.as_ref().and_then(|p| p.0.get(&cle)).map(ComptesDePhase::de).unwrap_or_default(),
                transparents: transparents.unwrap_or(0),
            })
        })
        .collect();
    releve.sort_by_key(|v| v.ordre);
    let journal = dernier_journal.is_none_or(|t| t.elapsed() >= Duration::from_secs(5));
    if journal && !releve.is_empty() {
        *dernier_journal = Some(Instant::now());
        for v in &releve {
            bevy::log::info!("[profil] appels de dessin, {}", v.ligne());
        }
    }
    if let Ok(mut a) = APPELS_PAR_VUE.lock() {
        *a = releve;
    }
}

// ---------------------------------------------------------------------------------------------
// TSK-991 (2026-12-04) : actifs ajoutes ou modifies par seconde, par type. Un materiau ou un maillage
// modifie est re-extrait et re-prepare par le fil de rendu (`rendu:actifs`) ; un systeme qui ecrit
// un materiau a chaque image sans changement se voit ici.
// ---------------------------------------------------------------------------------------------

static ACTIFS: Mutex<Vec<(&'static str, u32, u32)>> = Mutex::new(Vec::new());

/// Compte un ajout ou une modification d'actif du type `nom`.
pub fn noter_un_actif(nom: &'static str, ajoute: bool) {
    let Ok(mut a) = ACTIFS.lock() else { return };
    let i = match a.iter().position(|(n, ..)| *n == nom) {
        Some(i) => i,
        None => {
            a.push((nom, 0, 0));
            a.len() - 1
        }
    };
    if ajoute {
        a[i].1 += 1;
    } else {
        a[i].2 += 1;
    }
}

/// Prend les comptes cumules (nom, ajoutes, modifies) et repart de zero.
pub fn prendre_les_actifs() -> Vec<(&'static str, u32, u32)> {
    ACTIFS.lock().map(|mut a| std::mem::take(&mut *a)).unwrap_or_default()
}

/// Lit les evenements d'un type d'actif (seulement profil actif).
/// Type d'actif absent de l'application (plugin non charge) : rien.
pub fn compter_les_actifs_system<A: bevy::asset::Asset>(
    evenements: Option<bevy::prelude::Res<bevy::prelude::Messages<bevy::asset::AssetEvent<A>>>>,
    mut curseur: bevy::prelude::Local<bevy::ecs::message::MessageCursor<bevy::asset::AssetEvent<A>>>,
) {
    let Some(evenements) = evenements else { return };
    if !actif() {
        curseur.clear(&evenements);
        return;
    }
    let nom = nom_court::<A>();
    for e in curseur.read(&evenements) {
        match e {
            bevy::asset::AssetEvent::Added { .. } => noter_un_actif(nom, true),
            bevy::asset::AssetEvent::Modified { .. } => noter_un_actif(nom, false),
            _ => {}
        }
    }
}

fn nom_court<A: 'static>() -> &'static str {
    let complet = std::any::type_name::<A>();
    let sans_generiques = complet.split('<').next().unwrap_or(complet);
    let court = sans_generiques.rsplit("::").next().unwrap_or(sans_generiques);
    if complet.contains('<') {
        // `ExtendedMaterial<StandardMaterial, X>` : garder l'extension pour distinguer.
        let ext = complet.rsplit("::").next().unwrap_or(complet).trim_end_matches('>');
        interner(court, &format!("<{ext}>"))
    } else {
        interner(court, "")
    }
}

/// Toutes les 5 s, une ligne `[profil] actifs` (ajoutes / modifies par seconde, par type).
pub fn journal_des_actifs_system(mut depuis: bevy::prelude::Local<Option<Instant>>) {
    if !actif() {
        return;
    }
    let debut = *depuis.get_or_insert_with(Instant::now);
    let ecoule = debut.elapsed();
    if ecoule < Duration::from_secs(5) {
        return;
    }
    *depuis = Some(Instant::now());
    let mut comptes = prendre_les_actifs();
    comptes.sort_by_key(|(_, a, m)| std::cmp::Reverse(a + m));
    let s = ecoule.as_secs_f32();
    let texte = comptes.iter().map(|(n, a, m)| format!("{n} +{:.0}/s ~{:.0}/s", *a as f32 / s, *m as f32 / s)).collect::<Vec<_>>().join(" | ");
    bevy::log::info!("[profil] actifs ajoutes (+) et modifies (~) par seconde : {}", if texte.is_empty() { "aucun".to_string() } else { texte });
}

#[derive(Default)]
pub struct SuiviTrame {
    durees_ms: Vec<f32>,
    depuis: Option<Instant>,
    debut_session: Option<Instant>,
    combat_precedent: u64,
    fichier: Option<quest3d_plateforme::fs::File>,
}

/// Série temporelle : une ligne CSV par seconde dans `<logs>/profil_trames.csv` avec le temps de
/// trame (moyenne, écart-type, p95, max), le nombre d'entités et des étiquettes de situation
/// (sort en cours, lignes de combat dans la seconde, cible, chargement de tuile, position).
/// Tracé : `python3 scripts/tracer_profil.py`. Toutes les 5 s, un résumé `[profil-trame]` au journal.
#[allow(clippy::too_many_arguments)]
#[allow(clippy::type_complexity)] // TSK-1417 : systeme Bevy (parametres et filtres de requetes)
pub fn suivi_de_trame_system(
    time: bevy::prelude::Res<bevy::prelude::Time<bevy::prelude::Real>>,
    entites: bevy::prelude::Query<bevy::prelude::Entity>,
    maillages: bevy::prelude::Query<(), bevy::prelude::With<bevy::prelude::Mesh3d>>,
    lumieres: bevy::prelude::Query<(), bevy::prelude::Or<(bevy::prelude::With<bevy::prelude::PointLight>, bevy::prelude::With<bevy::prelude::SpotLight>)>>,
    enfants: bevy::prelude::Query<(), bevy::prelude::With<bevy::prelude::ChildOf>>,
    visibles: bevy::prelude::Query<&bevy::prelude::InheritedVisibility>,
    lanceur: Option<bevy::prelude::Res<crate::spell_mechanics::PlayerCastingState>>,
    combat: Option<bevy::prelude::Res<crate::net_entities::CombatLog>>,
    cible: Option<bevy::prelude::Res<crate::combat_target::CurrentTarget>>,
    file_tuiles: Option<bevy::prelude::Res<crate::tiles::PlacementSpawnQueue>>,
    avatar: bevy::prelude::Query<&bevy::prelude::Transform, bevy::prelude::With<crate::camera_follow::Avatar>>,
    mut suivi: bevy::prelude::Local<SuiviTrame>,
) {
    use std::io::Write;
    if !actif() {
        return;
    }
    suivi.durees_ms.push(time.delta_secs() * 1000.0);
    let debut = *suivi.depuis.get_or_insert_with(Instant::now);
    if debut.elapsed() < Duration::from_secs(1) {
        return;
    }
    let t0 = *suivi.debut_session.get_or_insert(debut);
    let mut d = std::mem::take(&mut suivi.durees_ms);
    suivi.depuis = Some(Instant::now());
    d.sort_by(|a, b| a.total_cmp(b));
    let n = d.len().max(1);
    let moy = d.iter().sum::<f32>() / n as f32;
    let ecart = (d.iter().map(|v| (v - moy).powi(2)).sum::<f32>() / n as f32).sqrt();
    let p95 = d[(n * 95 / 100).min(n - 1)];
    let max = d[n - 1];
    let lancement = lanceur.as_ref().is_some_and(|l| l.is_casting) as u8;
    let pousse = combat.as_ref().map(|c| c.pushed).unwrap_or(0);
    let lignes_combat = pousse.saturating_sub(suivi.combat_precedent);
    suivi.combat_precedent = pousse;
    let a_cible = cible.as_ref().is_some_and(|c| c.0.is_some()) as u8;
    let chargement = file_tuiles.as_ref().is_some_and(|f| f.is_active()) as u8;
    let (x, z) = avatar.single().map(|t| (t.translation.x, t.translation.z)).unwrap_or((0.0, 0.0));
    let nb_entites = entites.iter().count();
    let (nb_maillages, nb_lumieres, nb_enfants) = (maillages.iter().count(), lumieres.iter().count(), enfants.iter().count());
    let nb_visibles = visibles.iter().filter(|v| v.get()).count();

    if suivi.fichier.is_none() {
        let chemin = crate::logging::logs_dir().join("profil_trames.csv");
        if let Ok(mut f) = quest3d_plateforme::fs::File::create(&chemin) {
            let _ = writeln!(f, "t_s,trames,fps,moy_ms,ecart_ms,p95_ms,max_ms,entites,maillages,lumieres,enfants,visibles,sort,lignes_combat,cible,chargement_tuiles,x,z");
            suivi.fichier = Some(f);
        }
    }
    let t = t0.elapsed().as_secs_f32();
    let fps = 1000.0 / moy.max(0.001);
    if let Some(f) = suivi.fichier.as_mut() {
        let _ = writeln!(
            f,
            "{t:.1},{},{fps:.1},{moy:.2},{ecart:.2},{p95:.2},{max:.1},{nb_entites},{nb_maillages},{nb_lumieres},{nb_enfants},{nb_visibles},{lancement},{lignes_combat},{a_cible},{chargement},{x:.0},{z:.0}",
            d.len()
        );
    }
    if (t as u32).is_multiple_of(5) {
        bevy::log::info!(
            "[profil-trame] {} trames/s, moy {moy:.1} ms, ecart {ecart:.1} ms, p95 {p95:.1} ms, max {max:.1} ms, entites {nb_entites}, sort {lancement}, combat {lignes_combat}, tuiles {chargement}",
            d.len()
        );
    }
}

// ---------------------------------------------------------------------------------------------
// TSK-962 : export par trame (`/profil start|stop`), marques (`/profil mark <texte>`).
// ---------------------------------------------------------------------------------------------

#[derive(Default)]
pub struct ExportParTrame {
    pub fichier: Option<quest3d_plateforme::fs::File>,
    pub chemin: Option<std::path::PathBuf>,
    pub debut: Option<Instant>,
    pub trames: u64,
}

static MARQUES: OnceLock<Mutex<Vec<String>>> = OnceLock::new();

/// Une marque reperable dans le CSV (et le journal), correlee avec la video et le replay.
pub fn marquer(texte: &str) {
    bevy::log::info!("[profil] marque : {texte}");
    if let Ok(mut m) = MARQUES.get_or_init(|| Mutex::new(Vec::new())).lock() {
        m.push(texte.to_string());
    }
}

fn prendre_les_marques() -> Vec<String> {
    MARQUES.get().and_then(|m| m.lock().ok()).map(|mut m| std::mem::take(&mut *m)).unwrap_or_default()
}

/// Ouvre `logs/profil_<horodatage>.csv` ; rend le chemin.
pub fn demarrer_l_export(export: &mut ExportParTrame) -> Option<std::path::PathBuf> {
    use std::io::Write;
    let horodatage = quest3d_plateforme::time::SystemTime::now().duration_since(quest3d_plateforme::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let chemin = crate::logging::logs_dir().join(format!("profil_{horodatage}.csv"));
    let mut f = quest3d_plateforme::fs::File::create(&chemin).ok()?;
    let _ = writeln!(f, "t_s,trame,dt_ms,entites,visibles,systemes_ms,marque");
    export.fichier = Some(f);
    export.chemin = Some(chemin.clone());
    export.debut = Some(Instant::now());
    export.trames = 0;
    MESURE_DEMANDEE.store(true, std::sync::atomic::Ordering::Relaxed);
    Some(chemin)
}

pub fn arreter_l_export(export: &mut ExportParTrame) -> Option<(std::path::PathBuf, u64)> {
    let chemin = export.chemin.take()?;
    export.fichier = None;
    export.debut = None;
    Some((chemin, export.trames))
}

/// Une ligne par trame tant que l'export est ouvert : temps de trame, entites, systemes mesures
/// (`nom=ms;...`), marques posees pendant la trame.
pub fn export_par_trame_system(
    time: bevy::prelude::Res<bevy::prelude::Time<bevy::prelude::Real>>,
    entites: bevy::prelude::Query<bevy::prelude::Entity>,
    visibles: bevy::prelude::Query<&bevy::prelude::ViewVisibility>,
    mut export: bevy::prelude::ResMut<ExportCourant>,
) {
    use std::io::Write;
    let marques = prendre_les_marques();
    let trame = prendre_la_trame();
    let Some(debut) = export.0.debut else { return };
    export.0.trames += 1;
    let trames = export.0.trames;
    let Some(f) = export.0.fichier.as_mut() else { return };
    let mut systemes: Vec<(&str, f64)> = trame.iter().map(|(n, d)| (*n, d.as_secs_f64() * 1000.0)).collect();
    systemes.sort_by(|a, b| b.1.total_cmp(&a.1));
    let systemes = systemes.iter().map(|(n, ms)| format!("{n}={ms:.2}")).collect::<Vec<_>>().join(";");
    let _ = writeln!(
        f,
        "{:.3},{},{:.2},{},{},{},{}",
        debut.elapsed().as_secs_f64(),
        trames,
        time.delta_secs_f64() * 1000.0,
        entites.iter().count(),
        visibles.iter().filter(|v| v.get()).count(),
        systemes,
        marques.join(" / ").replace(',', ";")
    );
}

#[derive(bevy::prelude::Resource, Default)]
pub struct ExportCourant(pub ExportParTrame);

#[cfg(test)]
mod tests_tsk962 {
    use super::*;

    #[test]
    fn instantane_trie_par_total() {
        let mut c = HashMap::new();
        c.insert("a", Cumul { appels: 2, total: Duration::from_millis(4), pire: Duration::from_millis(3) });
        c.insert("b", Cumul { appels: 1, total: Duration::from_millis(10), pire: Duration::from_millis(10) });
        let l = instantane_depuis(&c);
        assert_eq!((l[0].nom, l[0].total_ms, l[1].nom, l[1].moyenne_ms), ("b", 10.0, "a", 2.0));
    }

    /// TSK-991 : un materiau ecrit a chaque image se compte en modifications ; sans ecriture, rien.
    #[test]
    fn tsk991_les_actifs_modifies_se_comptent() {
        use bevy::prelude::*;
        MESURE_DEMANDEE.store(true, std::sync::atomic::Ordering::Relaxed);
        #[derive(Resource)]
        struct Poignee(Handle<StandardMaterial>, bool);
        fn ecrire(p: Res<Poignee>, mut m: ResMut<Assets<StandardMaterial>>) {
            if p.1 {
                if let Some(mut x) = m.get_mut(&p.0) {
                    x.perceptual_roughness = 0.5;
                }
            }
        }
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::asset::AssetPlugin::default()));
        app.init_asset::<StandardMaterial>();
        app.add_systems(Update, ecrire).add_systems(Last, compter_les_actifs_system::<StandardMaterial>);
        let h = app.world_mut().resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::default());
        app.insert_resource(Poignee(h, true));
        for _ in 0..4 {
            app.update();
        }
        let comptes = prendre_les_actifs();
        let sm = comptes.iter().find(|(n, ..)| *n == "StandardMaterial").copied();
        assert!(sm.is_some_and(|(_, a, m)| a == 1 && m >= 3), "{comptes:?}");
        app.world_mut().resource_mut::<Poignee>().1 = false;
        app.update();
        let _ = prendre_les_actifs();
        app.update();
        app.update();
        assert!(prendre_les_actifs().iter().all(|(n, _, m)| *n != "StandardMaterial" || *m == 0));
        MESURE_DEMANDEE.store(false, std::sync::atomic::Ordering::Relaxed);
    }

    #[test]
    fn marques_prises_une_fois() {
        marquer("test");
        assert_eq!(prendre_les_marques(), vec!["test".to_string()]);
        assert!(prendre_les_marques().is_empty());
    }
}
