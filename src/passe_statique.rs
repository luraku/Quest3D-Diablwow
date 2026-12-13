//! TSK-1060 etape 4 -- passe statique des decors. Chaque decor M2 pose (doodad de tuile ou de WMO)
//! etait une a quelques entites : Hurlevent en comptait ~400 000, et la visibilite, les transformes
//! et l'extraction du rendu suivaient ce nombre. Une fois un decor pose et stable, ses maillages
//! sont fusionnes avec ceux de son conteneur (tuile ou racine de WMO) qui partagent le meme
//! materiau, la meme couche de rendu et le meme statut d'ombre : un maillage par groupe, exprime
//! dans le repere du conteneur, enfant de ce conteneur (retire avec lui).
//!
//! Restent des entites a part : flammes (scintillement par instance), halos (tournes vers la
//! camera), feuillage (vent), decors animes (squelette). Les racines des decors gardent colliders
//! et sons ; seules les entites qui ne portaient qu'un maillage disparaissent.
//!
//! Commande par le CVar `quest3dStaticPass` (case du panneau Rendu, preregleur classique) ; le
//! changer vaut pour les decors poses ensuite.

use std::collections::HashMap;

use bevy::camera::visibility::RenderLayers;
use bevy::light::NotShadowCaster;
use bevy::mesh::{Indices, VertexAttributeValues};
use bevy::math::{Affine3A, Vec3A};
use bevy::prelude::*;

use crate::sons_des_doodads::ModeleDeDoodad;

/// Passe statique active (CVar `quest3dStaticPass`).
#[derive(Resource, Default, Clone, Copy, PartialEq, Eq, Debug)]
pub struct PasseStatique(pub bool);

/// Decor deja traite par la passe (fusionne ou garde a part).
#[derive(Component)]
pub struct DecorTraite;

/// Maillage fusionne d'un conteneur.
#[derive(Component)]
pub struct MaillageFusionne;

/// TSK-1325 : maillage de feuillage fusionne (vent par arbre, `foliage_fusion.wesl`).
#[derive(Component)]
pub struct FeuillageFusionne;

/// TSK-1325 : un tampon et un materiau fusionne partages par materiau de feuillage. Les maillages fusionnes qui
/// en relevent ont le meme materiau (comme les arbres separes : peu de lots de dessin) ; chacun lit ses donnees a
/// partir de l'indice porte par son `MeshTag`. Un maillage retire laisse un trou ; quand les trous depassent les
/// donnees vivantes, le tampon est recompacte et les `MeshTag` des maillages vivants mis a jour.
#[derive(Default)]
pub struct TamponDeFeuillage {
    pub tampon: Handle<bevy::render::storage::ShaderBuffer>,
    pub materiau: Handle<crate::foliage::MateriauFeuillageFusionne>,
    pub donnees: Vec<[f32; 4]>,
    /// Maillage fusionne vivant -> (debut, longueur) dans `donnees`.
    pub vivants: HashMap<Entity, (u32, u32)>,
    pub morts: usize,
}

impl TamponDeFeuillage {
    /// Ajoute le bloc d'un maillage, rend son debut (son `MeshTag`).
    pub fn ajouter(&mut self, e: Entity, bloc: &[Vec4]) -> u32 {
        let debut = self.donnees.len() as u32;
        self.donnees.extend(bloc.iter().map(|v| v.to_array()));
        self.vivants.insert(e, (debut, bloc.len() as u32));
        debut
    }

    pub fn retirer(&mut self, e: Entity) {
        if let Some((_, n)) = self.vivants.remove(&e) {
            self.morts += n as usize;
        }
    }

    /// Recompacte si les trous depassent les donnees vivantes ; rend les nouveaux debuts a poser.
    pub fn compacter_si_besoin(&mut self) -> Vec<(Entity, u32)> {
        if self.morts < 4096 || self.morts < self.donnees.len() / 2 {
            return Vec::new();
        }
        let mut vivants: Vec<(Entity, (u32, u32))> = self.vivants.iter().map(|(e, r)| (*e, *r)).collect();
        vivants.sort_by_key(|(_, (d, _))| *d);
        let mut nouvelles = Vec::with_capacity(self.donnees.len() - self.morts);
        let mut debuts = Vec::with_capacity(vivants.len());
        for (e, (d, n)) in vivants {
            let debut = nouvelles.len() as u32;
            nouvelles.extend_from_slice(&self.donnees[d as usize..(d + n) as usize]);
            self.vivants.insert(e, (debut, n));
            debuts.push((e, debut));
        }
        self.donnees = nouvelles;
        self.morts = 0;
        debuts
    }
}

/// TSK-1325 : capacite d'une page de tampon (enregistrements de 16 octets : 4 Mo). Un lot n'est ajoute qu'a la page
/// courante, seule renvoyee au GPU ; une page pleine n'est plus touchee (avant : tout le tampon d'un materiau etait
/// renvoye a chaque lot, des dizaines de Mo, d'ou des a-coups d'une seconde pendant le chargement).
pub const CAPACITE_D_UNE_PAGE: usize = 256 * 1024;

/// TSK-1325 : les tampons de feuillage fusionne, par materiau de feuillage, en pages.
#[derive(Resource, Default)]
pub struct TamponsDeFeuillage {
    pub par_materiau: HashMap<AssetId<crate::foliage::FoliageMaterial>, Vec<TamponDeFeuillage>>,
    /// Maillage fusionne -> (materiau de feuillage, page), pour le retrait.
    pub materiau_de: HashMap<Entity, (AssetId<crate::foliage::FoliageMaterial>, usize)>,
}

impl TamponsDeFeuillage {
    /// La page ou ranger un bloc de `n` enregistrements : la derniere si elle a la place (ou si elle est vide),
    /// sinon une nouvelle (`creer`). Rend son indice.
    pub fn page_pour(&mut self, id: AssetId<crate::foliage::FoliageMaterial>, n: usize, creer: impl FnOnce() -> TamponDeFeuillage) -> usize {
        let pages = self.par_materiau.entry(id).or_default();
        match pages.last() {
            Some(p) if p.donnees.is_empty() || p.donnees.len() + n <= CAPACITE_D_UNE_PAGE => pages.len() - 1,
            _ => {
                pages.push(creer());
                pages.len() - 1
            }
        }
    }
}

/// TSK-1325 : un maillage de feuillage fusionne retire (tuile dechargee) libere sa place dans sa page.
pub fn liberer_le_feuillage_fusionne_system(
    mut retires: RemovedComponents<FeuillageFusionne>,
    mut tampons: ResMut<TamponsDeFeuillage>,
    mut buffers: ResMut<Assets<bevy::render::storage::ShaderBuffer>>,
    mut commands: Commands,
) {
    let mut touches = std::collections::HashSet::new();
    for e in retires.read() {
        if let Some((id, page)) = tampons.materiau_de.remove(&e) {
            if let Some(t) = tampons.par_materiau.get_mut(&id).and_then(|p| p.get_mut(page)) {
                t.retirer(e);
                touches.insert((id, page));
            }
        }
    }
    for (id, page) in touches {
        let Some(t) = tampons.par_materiau.get_mut(&id).and_then(|p| p.get_mut(page)) else { continue };
        let debuts = t.compacter_si_besoin();
        if debuts.is_empty() {
            continue;
        }
        for (e, debut) in debuts {
            if let Ok(mut c) = commands.get_entity(e) {
                c.insert(bevy::mesh::MeshTag::new(debut));
            }
        }
        if let Some(mut b) = buffers.get_mut(&t.tampon) {
            *b = bevy::render::storage::ShaderBuffer::new(t.donnees.clone(), bevy::asset::RenderAssetUsages::RENDER_WORLD);
        }
    }
}

/// TSK-1325 : le feuillage reste separe par defaut : sa fusion (exacte, vent de chaque arbre conserve) a ete
/// mesuree sans gain a Hurlevent (28,9 contre 32,2 i/s : les grands maillages fusionnes se dessinent entiers dans
/// chaque passe, et le materiau a tampon perd le partage « bindless »). `QUEST3D_FEUILLAGE_FUSIONNE=1` l'active.
pub fn feuillage_separe() -> bool {
    static S: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| !quest3d_plateforme::env::var("QUEST3D_FEUILLAGE_FUSIONNE").is_ok_and(|v| v == "1"));
    *S
}

/// Age minimal d'un decor avant fusion : ses enfants (parties, halos, flammes) sont poses.
const AGE_AVANT_FUSION: f32 = 2.0;
/// Sommets collectes au plus par lot (le reste attend le lot suivant).
const SOMMETS_PAR_IMAGE: usize = 400_000;

/// Cle d'un groupe : conteneur, materiau, couches, ombre, attributs (UV1 present).
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Cle {
    conteneur: Entity,
    materiau: AssetId<StandardMaterial>,
    couches: Vec<usize>,
    ombre: bool,
    uv1: bool,
}

/// Sommets accumules d'un groupe.
#[derive(Default)]
pub struct Accumulateur {
    pub positions: Vec<[f32; 3]>,
    pub normales: Vec<[f32; 3]>,
    pub uv0: Vec<[f32; 2]>,
    pub uv1: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
    /// TSK-1325 (feuillage) : par sommet, position locale dans son arbre et indice de l'arbre.
    pub arbre_par_sommet: Vec<[f32; 4]>,
    /// TSK-1325 (feuillage) : par arbre, (colonne X, position x) et (colonne Y, position y), en monde.
    pub arbres: Vec<Vec4>,
}

/// Sommets d'un maillage source, extraits une fois (le calcul de la fusion se fait hors du fil
/// principal, sans acces aux `Assets`).
pub struct Source {
    positions: Vec<[f32; 3]>,
    normales: Vec<[f32; 3]>,
    uv0: Vec<[f32; 2]>,
    uv1: Option<Vec<[f32; 2]>>,
    indices: Vec<u32>,
}

impl Source {
    /// `None` si le maillage n'a pas la forme attendue (liste de triangles, positions, normales,
    /// UV0, UV1 facultatif).
    pub fn depuis(maillage: &Mesh) -> Option<Self> {
        let (Some(VertexAttributeValues::Float32x3(p)), Some(VertexAttributeValues::Float32x3(n)), Some(VertexAttributeValues::Float32x2(t))) = (
            maillage.attribute(Mesh::ATTRIBUTE_POSITION),
            maillage.attribute(Mesh::ATTRIBUTE_NORMAL),
            maillage.attribute(Mesh::ATTRIBUTE_UV_0),
        ) else {
            return None;
        };
        let uv1 = match maillage.attribute(Mesh::ATTRIBUTE_UV_1) {
            Some(VertexAttributeValues::Float32x2(t1)) => Some(t1.clone()),
            None => None,
            _ => return None,
        };
        if n.len() != p.len() || t.len() != p.len() || uv1.as_ref().is_some_and(|u| u.len() != p.len())
            || maillage.primitive_topology() != bevy::mesh::PrimitiveTopology::TriangleList
        {
            return None;
        }
        let indices = match maillage.indices() {
            Some(Indices::U32(ix)) => ix.clone(),
            Some(Indices::U16(ix)) => ix.iter().map(|&i| i as u32).collect(),
            None => (0..p.len() as u32).collect(),
        };
        Some(Self { positions: p.clone(), normales: n.clone(), uv0: t.clone(), uv1, indices })
    }

    pub fn a_uv1(&self) -> bool {
        self.uv1.is_some()
    }

    pub fn sommets(&self) -> usize {
        self.positions.len()
    }
}

impl Accumulateur {
    /// Ajoute `maillage` transforme par `vers_conteneur`. Faux si sa forme ne convient pas ou si
    /// la presence d'UV1 differe de `uv1`.
    #[allow(dead_code)] // TSK-1417 : servi seulement par les tests
    pub fn ajouter(&mut self, maillage: &Mesh, vers_conteneur: Affine3A, uv1: bool) -> bool {
        match Source::depuis(maillage) {
            Some(src) if src.a_uv1() == uv1 => {
                self.ajouter_source(&src, vers_conteneur);
                true
            }
            _ => false,
        }
    }

    /// Ajoute une instance d'une source (meme presence d'UV1 que le groupe).
    pub fn ajouter_source(&mut self, src: &Source, vers_conteneur: Affine3A) {
        let base = self.positions.len() as u32;
        let normale = vers_conteneur.matrix3.inverse().transpose();
        // Une echelle negative (miroir) retourne les triangles : on remet l'ordre des sommets.
        let miroir = vers_conteneur.matrix3.determinant() < 0.0;
        self.positions.extend(src.positions.iter().map(|v| vers_conteneur.transform_point3(Vec3::from(*v)).to_array()));
        self.normales.extend(src.normales.iter().map(|v| (normale * Vec3A::from(Vec3::from(*v))).normalize_or_zero().to_array()));
        self.uv0.extend_from_slice(&src.uv0);
        if let Some(t1) = &src.uv1 {
            self.uv1.extend_from_slice(t1);
        }
        for tri in src.indices.as_chunks::<3>().0.iter() {
            let (a, b, c) = (base + tri[0], base + tri[1], base + tri[2]);
            self.indices.extend(if miroir { [a, c, b] } else { [a, b, c] });
        }
    }

    /// TSK-1325 : ajoute un arbre (feuillage) : ses sommets comme `ajouter_source`, plus, par sommet, sa position
    /// locale et l'indice de l'arbre, et, pour l'arbre, son orientation-echelle et sa position en monde
    /// (`monde_de_l_arbre`), ce dont le vent de `foliage_fusion.wesl` a besoin.
    pub fn ajouter_arbre(&mut self, src: &Source, vers_conteneur: Affine3A, monde_de_l_arbre: Affine3A) {
        let indice = (self.arbres.len() / 2) as f32;
        let t = monde_de_l_arbre.translation;
        self.arbres.push(Vec3::from(monde_de_l_arbre.matrix3.x_axis).extend(t.x));
        self.arbres.push(Vec3::from(monde_de_l_arbre.matrix3.y_axis).extend(t.y));
        self.arbre_par_sommet.extend(src.positions.iter().map(|p| [p[0], p[1], p[2], indice]));
        self.ajouter_source(src, vers_conteneur);
    }

    pub fn en_maillage(self) -> Mesh {
        let mut m = Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, bevy::asset::RenderAssetUsages::default());
        m.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.positions);
        m.insert_attribute(Mesh::ATTRIBUTE_NORMAL, self.normales);
        m.insert_attribute(Mesh::ATTRIBUTE_UV_0, self.uv0);
        if !self.uv1.is_empty() {
            m.insert_attribute(Mesh::ATTRIBUTE_UV_1, self.uv1);
        }
        m.insert_indices(Indices::U32(self.indices));
        m
    }

    /// TSK-1325 : le maillage de feuillage fusionne et son tampon : d'abord un vecteur par sommet (position locale
    /// dans son arbre, et en w l'indice dans ce tampon du premier vecteur de son arbre), puis deux vecteurs par arbre
    /// (colonne X, position x ; colonne Y, position y). Le shader lit le sommet par son numero dans le maillage
    /// (`vertex.index - first_vertex_index`), dans la passe principale comme dans les passes de profondeur et d'ombre.
    pub fn en_feuillage(mut self) -> (Mesh, Vec<Vec4>) {
        let n = self.arbre_par_sommet.len() as f32;
        let mut tampon: Vec<Vec4> = std::mem::take(&mut self.arbre_par_sommet)
            .into_iter()
            .map(|[x, y, z, arbre]| Vec4::new(x, y, z, n + 2.0 * arbre))
            .collect();
        tampon.append(&mut self.arbres);
        (self.en_maillage(), tampon)
    }
}

/// Un decor exclu de la fusion garde ses entites (flammes, halos, feuillage, decor anime).
fn exclu(
    e: Entity,
    flammes: &Query<(), With<crate::light_fx::FlamePart>>,
    halos: &Query<(), With<crate::panneaux_m2::PanneauM2>>,
    peaux: &Query<(), With<bevy::mesh::skinning::SkinnedMesh>>,
) -> bool {
    flammes.contains(e) || halos.contains(e) || peaux.contains(e)
}

/// TSK-1325 : cle d'un groupe de feuillage (materiau de feuillage au lieu du materiau standard).
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct CleFeuillage {
    conteneur: Entity,
    materiau: AssetId<crate::foliage::FoliageMaterial>,
    couches: Vec<usize>,
    ombre: bool,
    uv1: bool,
}

/// Groupes calcules : decors (materiau standard) et feuillage (materiau de feuillage, table d'arbres).
type ResultatDuLot = (Vec<(Cle, Handle<StandardMaterial>, Mesh)>, Vec<(CleFeuillage, Handle<crate::foliage::FoliageMaterial>, Mesh, Vec<Vec4>)>);

/// Un lot de fusion en cours de calcul hors du fil principal.
pub struct LotEnCours {
    tache: bevy::tasks::Task<ResultatDuLot>,
    /// (entite, garder) : la racine garde son entite et perd son maillage, une partie disparait.
    a_retirer: Vec<(Entity, bool)>,
    sommets: usize,
}

/// Fusionne les decors poses depuis au moins `AGE_AVANT_FUSION` secondes. Le fil principal ne
/// fait que collecter (sources extraites une fois par maillage, transformation de chaque instance) ;
/// les sommets fusionnes se calculent sur le pool asynchrone, puis le lot s'applique s'il est
/// toujours valable (conteneur present).
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn passe_statique_system(
    mut commands: Commands,
    passe: Res<PasseStatique>,
    time: Res<Time>,
    mut vus: Local<HashMap<Entity, f32>>,
    mut en_cours: Local<Option<LotEnCours>>,
    mut sources: Local<HashMap<AssetId<Mesh>, Option<std::sync::Arc<Source>>>>,
    decors: Query<(Entity, &ChildOf, Option<&Children>), (With<ModeleDeDoodad>, Without<DecorTraite>)>,
    feuillage: Query<(), With<crate::foliage::Foliage>>,
    porteurs: Query<(&Mesh3d, &MeshMaterial3d<StandardMaterial>, &GlobalTransform, Option<&RenderLayers>, Has<NotShadowCaster>, Option<&Children>)>,
    globaux: Query<&GlobalTransform>,
    flammes: Query<(), With<crate::light_fx::FlamePart>>,
    halos: Query<(), With<crate::panneaux_m2::PanneauM2>>,
    peaux: Query<(), With<bevy::mesh::skinning::SkinnedMesh>>,
    porteurs_feuillage: Query<(&Mesh3d, &MeshMaterial3d<crate::foliage::FoliageMaterial>, &GlobalTransform, Option<&RenderLayers>, Has<NotShadowCaster>, Option<&Children>)>,
    (mut maillages, mut feuillages_fusionnes, mut tampons, feuillages, mut registre): (
        ResMut<Assets<Mesh>>,
        ResMut<Assets<crate::foliage::MateriauFeuillageFusionne>>,
        ResMut<Assets<bevy::render::storage::ShaderBuffer>>,
        Res<Assets<crate::foliage::FoliageMaterial>>,
        ResMut<TamponsDeFeuillage>,
    ),
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("passe_statique");
    // 1. Un lot en vol : l'appliquer s'il est fini, sinon attendre.
    if let Some(lot) = en_cours.as_mut() {
        let Some((groupes, groupes_feuillage)) = bevy::tasks::block_on(bevy::tasks::futures_lite::future::poll_once(&mut lot.tache)) else { return };
        let lot = en_cours.take().expect("lot en cours");
        let mut fusionnes = 0;
        // TSK-1325 : feuillage fusionne : un materiau et un tampon partages par materiau de feuillage, le debut
        // des donnees du maillage dans son `MeshTag`.
        let mut tampons_modifies = std::collections::HashSet::new();
        for (cle, feuillage, maillage, bloc) in groupes_feuillage {
            if globaux.get(cle.conteneur).is_err() {
                continue;
            }
            let id = feuillage.id();
            let page = registre.page_pour(id, bloc.len(), || {
                let base = feuillages.get(&feuillage).map(|f| f.base.clone()).unwrap_or_default();
                let tampon = tampons.add(bevy::render::storage::ShaderBuffer::new(vec![[0.0f32; 4]], bevy::asset::RenderAssetUsages::RENDER_WORLD));
                let materiau = feuillages_fusionnes.add(crate::foliage::MateriauFeuillageFusionne {
                    base,
                    extension: crate::foliage::FeuillageFusionneExtension { arbres: tampon.clone() },
                });
                TamponDeFeuillage { tampon, materiau, ..Default::default() }
            });
            let t = &mut registre.par_materiau.get_mut(&id).expect("page creee")[page];
            let mut e = commands.spawn((
                Mesh3d(maillages.add(maillage)),
                MeshMaterial3d(t.materiau.clone()),
                Transform::IDENTITY,
                Visibility::default(),
                RenderLayers::from_layers(&cle.couches),
                MaillageFusionne,
                FeuillageFusionne,
                ChildOf(cle.conteneur),
            ));
            if !cle.ombre {
                e.insert(NotShadowCaster);
            }
            let entite = e.id();
            let debut = t.ajouter(entite, &bloc);
            e.insert(bevy::mesh::MeshTag::new(debut));
            registre.materiau_de.insert(entite, (id, page));
            tampons_modifies.insert((id, page));
            fusionnes += 1;
        }
        for (id, page) in tampons_modifies {
            let Some(t) = registre.par_materiau.get(&id).and_then(|p| p.get(page)) else { continue };
            if let Some(mut b) = tampons.get_mut(&t.tampon) {
                *b = bevy::render::storage::ShaderBuffer::new(t.donnees.clone(), bevy::asset::RenderAssetUsages::RENDER_WORLD);
            }
        }
        for (cle, materiau, maillage) in groupes {
            if globaux.get(cle.conteneur).is_err() {
                continue; // tuile ou WMO retire pendant le calcul
            }
            let mut e = commands.spawn((
                Mesh3d(maillages.add(maillage)),
                MeshMaterial3d(materiau),
                Transform::IDENTITY,
                Visibility::default(),
                RenderLayers::from_layers(&cle.couches),
                MaillageFusionne,
                ChildOf(cle.conteneur),
            ));
            if !cle.ombre {
                e.insert(NotShadowCaster);
            }
            fusionnes += 1;
        }
        for (e, garder) in lot.a_retirer {
            let Ok(mut cmd) = commands.get_entity(e) else { continue };
            if garder {
                cmd.remove::<(Mesh3d, MeshMaterial3d<StandardMaterial>, MeshMaterial3d<crate::foliage::FoliageMaterial>)>();
            } else {
                cmd.try_despawn();
            }
        }
        debug!("[passe-statique] {fusionnes} maillages fusionnes ({} sommets)", lot.sommets);
        return;
    }
    if !passe.0 {
        return;
    }

    // 2. Collecte d'un nouveau lot.
    if sources.len() > 8192 {
        sources.clear();
    }
    let maintenant = time.elapsed_secs();
    let mut travail: HashMap<Cle, (Handle<StandardMaterial>, Vec<(std::sync::Arc<Source>, Affine3A)>)> = HashMap::new();
    let mut travail_feuillage: HashMap<CleFeuillage, (Handle<crate::foliage::FoliageMaterial>, Vec<(std::sync::Arc<Source>, Affine3A, Affine3A)>)> = HashMap::new();
    let mut a_retirer: Vec<(Entity, bool)> = Vec::new();
    let mut sommets = 0usize;
    vus.retain(|e, _| decors.contains(*e));
    for (racine, parent, enfants) in &decors {
        let vu = *vus.entry(racine).or_insert(maintenant);
        if maintenant - vu < AGE_AVANT_FUSION || sommets >= SOMMETS_PAR_IMAGE {
            continue;
        }
        commands.entity(racine).insert(DecorTraite);
        vus.remove(&racine);
        let est_feuillage = feuillage.contains(racine);
        if est_feuillage && feuillage_separe() {
            continue;
        }
        let conteneur = parent.parent();
        let Ok(repere) = globaux.get(conteneur) else { continue };
        let inverse = repere.affine().inverse();
        // TSK-1325 : feuillage, regroupe par materiau de feuillage, avec les donnees de chaque arbre pour le vent.
        if est_feuillage {
            let candidats = std::iter::once(racine).chain(enfants.into_iter().flat_map(|c| c.iter()));
            for e in candidats {
                if exclu(e, &flammes, &halos, &peaux) {
                    continue;
                }
                let Ok((mesh, mat, global, couches, sans_ombre, ses_enfants)) = porteurs_feuillage.get(e) else { continue };
                let src = sources
                    .entry(mesh.0.id())
                    .or_insert_with(|| maillages.get(&mesh.0).and_then(Source::depuis).map(std::sync::Arc::new))
                    .clone();
                let Some(src) = src else { continue };
                let cle = CleFeuillage {
                    conteneur,
                    materiau: mat.0.id(),
                    couches: couches.map(|c| c.iter().collect()).unwrap_or_else(|| vec![0]),
                    ombre: !sans_ombre,
                    uv1: src.a_uv1(),
                };
                sommets += src.sommets();
                travail_feuillage.entry(cle).or_insert_with(|| (mat.0.clone(), Vec::new())).1.push((src, inverse * global.affine(), global.affine()));
                a_retirer.push((e, e == racine || ses_enfants.is_some_and(|c| !c.is_empty())));
            }
            continue;
        }
        // La racine et ses enfants directs portant un maillage (les parties).
        let candidats = std::iter::once(racine).chain(enfants.into_iter().flat_map(|c| c.iter()));
        for e in candidats {
            if exclu(e, &flammes, &halos, &peaux) {
                continue;
            }
            let Ok((mesh, mat, global, couches, sans_ombre, ses_enfants)) = porteurs.get(e) else { continue };
            let src = sources
                .entry(mesh.0.id())
                .or_insert_with(|| maillages.get(&mesh.0).and_then(Source::depuis).map(std::sync::Arc::new))
                .clone();
            let Some(src) = src else { continue };
            let cle = Cle {
                conteneur,
                materiau: mat.0.id(),
                couches: couches.map(|c| c.iter().collect()).unwrap_or_else(|| vec![0]),
                ombre: !sans_ombre,
                uv1: src.a_uv1(),
            };
            sommets += src.sommets();
            travail.entry(cle).or_insert_with(|| (mat.0.clone(), Vec::new())).1.push((src, inverse * global.affine()));
            // Une partie sans enfants disparait ; la racine perd seulement son maillage.
            a_retirer.push((e, e == racine || ses_enfants.is_some_and(|c| !c.is_empty())));
        }
    }
    if travail.is_empty() && travail_feuillage.is_empty() {
        return;
    }
    // 3. Calcul hors du fil principal.
    let tache = bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
        let decors = travail
            .into_iter()
            .filter_map(|(cle, (materiau, instances))| {
                let mut acc = Accumulateur::default();
                for (src, vers) in &instances {
                    acc.ajouter_source(src, *vers);
                }
                (!acc.indices.is_empty()).then(|| (cle, materiau, acc.en_maillage()))
            })
            .collect();
        let feuillage = travail_feuillage
            .into_iter()
            .filter_map(|(cle, (materiau, instances))| {
                let mut acc = Accumulateur::default();
                for (src, vers, monde) in &instances {
                    acc.ajouter_arbre(src, *vers, *monde);
                }
                if acc.indices.is_empty() {
                    return None;
                }
                let (maillage, arbres) = acc.en_feuillage();
                Some((cle, materiau, maillage, arbres))
            })
            .collect();
        (decors, feuillage)
    });
    *en_cours = Some(LotEnCours { tache, a_retirer, sommets });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn triangle() -> Mesh {
        let mut m = Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, bevy::asset::RenderAssetUsages::default());
        m.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
        m.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; 3]);
        m.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0, 0.0]; 3]);
        m.insert_indices(Indices::U32(vec![0, 1, 2]));
        m
    }

    /// Deux instances d'un meme maillage, l'une deplacee et agrandie, l'autre en miroir : sommets
    /// dans le repere du conteneur, indices decales, ordre des triangles retourne pour le miroir.
    #[test]
    fn deux_instances_fusionnees_dans_le_repere_du_conteneur() {
        let mut acc = Accumulateur::default();
        let deplace = Affine3A::from_scale_rotation_translation(Vec3::splat(2.0), Quat::IDENTITY, Vec3::new(10.0, 0.0, 0.0));
        assert!(acc.ajouter(&triangle(), deplace, false));
        let miroir = Affine3A::from_scale(Vec3::new(-1.0, 1.0, 1.0));
        assert!(acc.ajouter(&triangle(), miroir, false));
        assert_eq!(acc.positions[1], [12.0, 0.0, 0.0]);
        assert_eq!(acc.positions[4], [-1.0, 0.0, 0.0]);
        assert_eq!(acc.indices, vec![0, 1, 2, 3, 5, 4]);
        assert_eq!(acc.normales[0], [0.0, 0.0, 1.0]);
        // Un maillage avec UV1 ne rejoint pas un groupe qui n'en a pas.
        let mut avec_uv1 = triangle();
        avec_uv1.insert_attribute(Mesh::ATTRIBUTE_UV_1, vec![[0.0, 0.0]; 3]);
        assert!(!acc.ajouter(&avec_uv1, Affine3A::IDENTITY, false));
        assert_eq!(acc.en_maillage().count_vertices(), 6);
    }

    /// TSK-1325 : deux arbres (orientations, echelles, positions differentes) fusionnes dans un conteneur tourne :
    /// position fusionnee + vent calcule depuis la tangente et la table d'arbres (comme `foliage_fusion.wesl`) =
    /// position de chaque arbre seul avec son vent (`foliage_wind.wesl` : arbre * (local + vent)).
    #[test]
    fn le_feuillage_fusionne_garde_le_vent_de_chaque_arbre() {
        use crate::foliage::vent_local;
        let mut arbre = Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, bevy::asset::RenderAssetUsages::default());
        let locaux = vec![[0.0, 0.0, 0.0], [1.5, -0.5, 8.0], [-1.0, 2.0, 18.0], [0.3, 0.4, 25.0]];
        arbre.insert_attribute(Mesh::ATTRIBUTE_POSITION, locaux.clone());
        arbre.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; 4]);
        arbre.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0, 0.0]; 4]);
        arbre.insert_indices(Indices::U32(vec![0, 1, 2, 1, 3, 2]));
        let src = Source::depuis(&arbre).expect("source");
        let conteneur = Affine3A::from_scale_rotation_translation(Vec3::ONE, Quat::from_rotation_y(0.7), Vec3::new(500.0, 30.0, -800.0));
        let arbres = [
            Affine3A::from_scale_rotation_translation(Vec3::splat(1.3), Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2) * Quat::from_rotation_z(0.4), Vec3::new(520.0, 32.0, -790.0)),
            Affine3A::from_scale_rotation_translation(Vec3::splat(0.8), Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2) * Quat::from_rotation_z(2.1), Vec3::new(470.0, 29.0, -812.0)),
        ];
        let mut acc = Accumulateur::default();
        for m in &arbres {
            acc.ajouter_arbre(&src, conteneur.inverse() * *m, *m);
        }
        let (maillage, tampon) = acc.en_feuillage();
        let Some(VertexAttributeValues::Float32x3(positions)) = maillage.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!("positions") };
        assert!(maillage.attribute(Mesh::ATTRIBUTE_TANGENT).is_none(), "pas de tangente : les passes d'ombre ne la lisent pas");
        assert_eq!((positions.len(), tampon.len()), (8, 8 + 4));
        for t in [0.0f32, 1.3, 7.9, 42.0] {
            for (k, p) in positions.iter().enumerate() {
                // Comme le shader : sommet lu par son numero, arbre par l'indice porte en w, vent porte en monde.
                let sommet = tampon[k];
                let a = sommet.w as usize;
                let (col_x, col_y) = (tampon[a], tampon[a + 1]);
                let d = vent_local(sommet.truncate(), Vec2::new(col_x.w, col_y.w), t);
                let fusionne = conteneur.transform_point3(Vec3::from(*p)) + col_x.truncate() * d.x + col_y.truncate() * d.y;
                // Comme avant : l'arbre seul, vent ajoute en local avant le passage en monde.
                let m = arbres[k / 4];
                let local_attendu = Vec3::from(locaux[k % 4]);
                let reference = Vec2::new(m.translation.x, m.translation.y);
                let d0 = vent_local(local_attendu, reference, t);
                let seul = m.transform_point3(local_attendu + Vec3::new(d0.x, d0.y, 0.0));
                assert!(fusionne.distance(seul) < 1e-3, "t={t}, sommet {k} : fusionne {fusionne} contre seul {seul}");
            }
        }
        // Un arbre bouge vraiment avec le vent (la verification n'est pas triviale).
        assert!(vent_local(Vec3::new(0.0, 0.0, 25.0), Vec2::ZERO, 1.3).length() > 0.1);
    }

    /// TSK-1325 : pages : un bloc va dans la derniere page s'il y tient, sinon dans une nouvelle ; une page vide
    /// accepte un bloc plus grand que sa capacite.
    #[test]
    fn les_pages_de_feuillage_ne_debordent_pas() {
        let mut r = TamponsDeFeuillage::default();
        let id = AssetId::<crate::foliage::FoliageMaterial>::default();
        let remplir = |r: &mut TamponsDeFeuillage, n: usize| {
            let p = r.page_pour(id, n, TamponDeFeuillage::default);
            let e = Entity::from_raw_u32(1 + r.materiau_de.len() as u32).unwrap();
            r.par_materiau.get_mut(&id).unwrap()[p].ajouter(e, &vec![Vec4::ZERO; n]);
            r.materiau_de.insert(e, (id, p));
            p
        };
        assert_eq!(remplir(&mut r, 200_000), 0);
        assert_eq!(remplir(&mut r, 50_000), 0, "tient dans la page 0");
        assert_eq!(remplir(&mut r, 20_000), 1, "deborderait : page 1");
        assert_eq!(remplir(&mut r, 1_000_000), 2, "plus grand qu'une page : page neuve a lui seul");
        assert_eq!(remplir(&mut r, 10), 3);
        assert!(r.par_materiau[&id].iter().take(2).all(|p| p.donnees.len() <= CAPACITE_D_UNE_PAGE));
    }

    /// TSK-1325 : tampon partage : blocs ajoutes bout a bout, retrait, recompactage quand les trous depassent les
    /// donnees vivantes (debuts rendus pour les `MeshTag`, donnees des vivants intactes).
    #[test]
    fn le_tampon_de_feuillage_se_recompacte() {
        let mut t = TamponDeFeuillage::default();
        let (a, b) = (Entity::from_raw_u32(1).unwrap(), Entity::from_raw_u32(2).unwrap());
        let bloc_a = vec![Vec4::splat(1.0); 5000];
        let bloc_b = vec![Vec4::splat(2.0); 3000];
        assert_eq!(t.ajouter(a, &bloc_a), 0);
        assert_eq!(t.ajouter(b, &bloc_b), 5000);
        assert!(t.compacter_si_besoin().is_empty(), "rien de mort");
        t.retirer(a);
        let debuts = t.compacter_si_besoin();
        assert_eq!(debuts, vec![(b, 0)]);
        assert_eq!(t.donnees.len(), 3000);
        assert!(t.donnees.iter().all(|v| *v == [2.0; 4]));
        assert_eq!(t.vivants.get(&b), Some(&(0, 3000)));
    }
}
