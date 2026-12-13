//! TSK-991 etape 4 ter : deux joueurs sur deux cartes differentes (continent et autre continent,
//! continent et instance, deux instances), chacun jouant sur la sienne. Decision 6 du 2026-12-02 :
//! pas de laisse, « on pourrait ne pas etre au meme endroit en meme temps ».
//!
//! La carte du joueur 2 vit dans la meme scene Bevy que celle du joueur 1, a l'ecart
//! (`quest3d_multi::cartes`) : origine decalee de 100 000 unites (physique separee sans second monde
//! Avian), couche de rendu propre (chaque camera ne voit que sa carte). Les systemes du monde
//! (`stream_tiles_system`, `poser_les_etapes_differees_system`, `apply_object_updates_system`) ne
//! sont pas dupliques : une **passe de la carte 2** les rejoue une fois par image, ressources de la
//! carte 1 echangees avec celles de la carte 2 (origine, tuiles, file de placements, eau, file des
//! objets, continent, centre et rayon). Ce qui nait pendant la passe (racines de tuiles et de WMO
//! global, terrains, entites reseau) est etiquete `DeLaCarte2` et pose sur `COUCHE_CARTE_2` par des
//! observateurs ; `split_screen::propagate_render_layers_system` descend la couche dans les enfants
//! (maillages des scenes, eau, decors fusionnes).
//!
//! A un joueur (ou les deux sur la meme carte), rien de ce module n'agit : aucune passe, aucune
//! `PasseDeCarte`, la carte 1 se charge comme avant.

use std::collections::VecDeque;

use bevy::camera::visibility::RenderLayers;
use bevy::ecs::system::SystemId;
use bevy::prelude::*;
use quest3d_net::world::update_object::ObjectUpdate;

pub use quest3d_multi::cartes::{
    carte_2_voulue, couches_de_la_camera_2, couches_de_la_carte_2, origine_de_la_carte_2, passage, rayon_a_deux_cartes, DeLaCarte2, Passage,
};

use crate::ecran_partage::{CameraJoueur2, EcranPartage, EtatJoueur2};
use crate::net_entities::{PendingObjectUpdates, RemoteEntity};
use crate::sessions::{arbitrer, Possession, Sessions, StatutDeSession};
use crate::tiles::{CentreDuJoueur2, PasseDeCarte, PlacementSpawnQueue, RacineDeTuile, StreamedTiles, TerrainDeTuile, ViewDistance, WorldOrigin};

/// Plafond de la file des objets de la carte 2 (au-dela, les plus anciens tombent).
pub const FILE_MAX: usize = 16_384;

/// Indice de la session du joueur 2.
const SESSION_2: u8 = 1;

/// Les blocs (deja arbitres) que la session 2 recoit sur une autre carte que celle du joueur 1,
/// remplis par `sessions::session_secondaire_system`, appliques par la passe de la carte 2.
#[derive(Resource, Default)]
pub struct FileDeLaCarte2(pub VecDeque<ObjectUpdate>);

impl FileDeLaCarte2 {
    pub fn pousser(&mut self, update: ObjectUpdate) {
        if self.0.len() >= FILE_MAX {
            self.0.pop_front();
        }
        self.0.push_back(update);
    }
}

/// Les ressources du monde de la carte 2, echangees avec celles de la carte 1 pendant sa passe.
pub struct MondeDeLaCarte2 {
    pub carte: u32,
    /// Dossier des tuiles (`None` : carte sans donnees connues, le joueur 2 voit l'ecran d'attente).
    pub continent: Option<&'static str>,
    origine: WorldOrigin,
    streamed: StreamedTiles,
    file_de_placements: PlacementSpawnQueue,
    eau: crate::water::WaterVolumes,
    en_attente: PendingObjectUpdates,
}

impl MondeDeLaCarte2 {
    pub(crate) fn nouveau(carte: u32, continent: Option<&'static str>) -> Self {
        let (x, y) = origine_de_la_carte_2();
        Self {
            carte,
            continent,
            origine: WorldOrigin { x, y },
            streamed: StreamedTiles::de_la_carte_2(),
            file_de_placements: PlacementSpawnQueue::default(),
            eau: crate::water::WaterVolumes::default(),
            en_attente: PendingObjectUpdates::default(),
        }
    }

    /// Tuiles posees de la carte 2.
    pub fn tuiles_posees(&self) -> Vec<(i32, i32)> {
        self.streamed.tuiles_posees()
    }
}

/// La carte du joueur 2 quand elle differe de celle du joueur 1.
#[derive(Resource, Default)]
pub struct CarteDuJoueur2 {
    pub monde: Option<MondeDeLaCarte2>,
    /// Reunion : ce que voyait la session 2, a rejouer dans la scene du joueur 1 des que son origine
    /// est posee (`ServerLoginPos::applied`).
    rejeu: Option<Vec<ObjectUpdate>>,
}

impl CarteDuJoueur2 {
    /// La carte 2 est montee (meme sans donnees).
    pub fn carte(&self) -> Option<u32> {
        self.monde.as_ref().map(|m| m.carte)
    }

    /// La carte 2 est chargee : ses tuiles et ses objets vivent a cote de la carte 1.
    pub fn chargee(&self) -> bool {
        self.monde.as_ref().is_some_and(|m| m.continent.is_some())
    }

    /// L'origine de la scene du joueur 2 quand sa carte est chargee.
    pub fn origine(&self) -> Option<(f32, f32)> {
        self.monde.as_ref().filter(|m| m.continent.is_some()).map(|m| (m.origine.x, m.origine.y))
    }

    #[cfg(test)]
    pub fn rejeu_en_attente(&self) -> usize {
        self.rejeu.as_ref().map_or(0, Vec::len)
    }
}

/// Vrai pendant la passe de la carte 2 : les observateurs etiquettent ce qui nait.
#[derive(Resource, Default)]
pub struct PasseDeLaCarte2(pub bool);

/// Les systemes rejoues par la passe de la carte 2, et celui qui la demonte.
#[derive(Resource, Clone)]
pub struct SystemesDeLaCarte2 {
    pub passe: Vec<SystemId>,
    pub demontage: Option<SystemId>,
}

/// L'origine de la scene du joueur 2 : celle de sa carte si elle est chargee a part, sinon celle du
/// joueur 1 (meme carte).
pub fn origine_du_joueur_2(carte: Option<&CarteDuJoueur2>, origine_1: Option<&WorldOrigin>) -> Option<(f32, f32)> {
    carte.and_then(CarteDuJoueur2::origine).or_else(|| origine_1.map(|o| (o.x, o.y)))
}

fn etiqueter(entite: Entity, passe: &PasseDeLaCarte2, commands: &mut Commands) {
    if passe.0 {
        commands.entity(entite).try_insert((DeLaCarte2, couches_de_la_carte_2()));
    }
}

fn etiqueter_les_racines(ev: On<Add<RacineDeTuile>>, passe: Res<PasseDeLaCarte2>, mut commands: Commands) {
    etiqueter(ev.entity, &passe, &mut commands);
}

fn etiqueter_les_terrains(ev: On<Add<TerrainDeTuile>>, passe: Res<PasseDeLaCarte2>, mut commands: Commands) {
    etiqueter(ev.entity, &passe, &mut commands);
}

fn etiqueter_les_entites(ev: On<Add<RemoteEntity>>, passe: Res<PasseDeLaCarte2>, mut commands: Commands) {
    etiqueter(ev.entity, &passe, &mut commands);
}

/// Les observateurs qui etiquettent ce qui nait pendant la passe de la carte 2.
pub fn ajouter_les_observateurs(app: &mut App) {
    app.init_resource::<PasseDeLaCarte2>()
        .add_observer(etiqueter_les_racines)
        .add_observer(etiqueter_les_terrains)
        .add_observer(etiqueter_les_entites);
}

/// Le dossier de tuiles d'une carte : continent, sinon instance (tuiles ADT ou WMO global, lu dans
/// `Map.dbc` des MPQ montes).
fn continent_de(world: &World, carte: u32) -> Option<&'static str> {
    crate::net_movement::continent_dir_for_map_id(carte).or_else(|| {
        let mpq = world.get_resource::<crate::m2_loader::M2ModelCache>().and_then(|c| c.mpq_set.clone())?;
        crate::net_movement::dossier_d_instance_a_tuiles(&mpq, carte)
    })
}

fn echanger<R: Resource + Component<Mutability = bevy::ecs::component::Mutable>>(world: &mut World, valeur: &mut R) -> bool {
    match world.get_resource_mut::<R>() {
        Some(mut r) => {
            std::mem::swap(r.bypass_change_detection(), valeur);
            true
        }
        None => false,
    }
}

/// Rejoue `systemes` avec les ressources de la carte 2. Rend faux (rien n'est rejoue) s'il manque
/// une ressource du monde.
fn executer_la_passe(world: &mut World, monde: &mut MondeDeLaCarte2, passe: PasseDeCarte, systemes: &[SystemId]) -> bool {
    let presentes = world.contains_resource::<WorldOrigin>()
        && world.contains_resource::<StreamedTiles>()
        && world.contains_resource::<PlacementSpawnQueue>()
        && world.contains_resource::<crate::water::WaterVolumes>()
        && world.contains_resource::<PendingObjectUpdates>()
        && world.contains_resource::<crate::menu::SpawnConfig>();
    let Some(continent) = monde.continent.filter(|_| presentes) else { return false };
    echanger(world, &mut monde.origine);
    echanger(world, &mut monde.streamed);
    echanger(world, &mut monde.file_de_placements);
    echanger(world, &mut monde.eau);
    echanger(world, &mut monde.en_attente);
    let continent_1 = std::mem::replace(&mut world.resource_mut::<crate::menu::SpawnConfig>().bypass_change_detection().continent, continent);
    let passe_1 = world.remove_resource::<PasseDeCarte>();
    world.insert_resource(passe);
    let centre_1 = world.get_resource_mut::<CentreDuJoueur2>().map(|mut c| std::mem::take(&mut c.bypass_change_detection().0)).unwrap_or(None);
    world.insert_resource(PasseDeLaCarte2(true));
    for id in systemes {
        if let Err(e) = world.run_system(*id) {
            warn!("[carte 2] systeme de la passe en echec : {e}");
        }
    }
    world.insert_resource(PasseDeLaCarte2(false));
    if let Some(mut c) = world.get_resource_mut::<CentreDuJoueur2>() {
        c.bypass_change_detection().0 = centre_1;
    }
    world.remove_resource::<PasseDeCarte>();
    if let Some(p) = passe_1 {
        world.insert_resource(p);
    }
    world.resource_mut::<crate::menu::SpawnConfig>().bypass_change_detection().continent = continent_1;
    echanger(world, &mut monde.en_attente);
    echanger(world, &mut monde.eau);
    echanger(world, &mut monde.file_de_placements);
    echanger(world, &mut monde.streamed);
    echanger(world, &mut monde.origine);
    true
}

/// Le guid de la session 2 en jeu, et sa carte.
fn session_2(world: &World) -> (Option<u64>, Option<u32>) {
    let Some(s) = world.get_resource::<Sessions>().and_then(|s| s.secondaires.iter().find(|s| s.indice == SESSION_2)) else { return (None, None) };
    match s.statut {
        StatutDeSession::EnJeu { guid } => (Some(guid), s.carte),
        _ => (None, None),
    }
}

/// Pose dans la memoire de la session 2 la position de son avatar, pilote localement (le serveur ne
/// renvoie pas ses pas a sa propre session).
fn placer_l_avatar_dans_la_memoire(world: &mut World, guid: Option<u64>) {
    let (Some(guid), Some((x, y, z, o))) = (guid, world.get_resource::<EtatJoueur2>().and_then(|e| e.position_monde)) else { return };
    if let Some(mut sessions) = world.get_resource_mut::<Sessions>() {
        if let Some(s) = sessions.secondaires.iter_mut().find(|s| s.indice == SESSION_2) {
            s.memoire.placer(guid, x, y, z, o);
        }
    }
}

/// Ce que voit la session 2, arbitre a nouveau (ses entites viennent d'etre rendues), precede de la
/// sortie de ce qu'elle possedait dans l'autre espace de scene.
fn sortie_et_rejeu(world: &mut World) -> Vec<ObjectUpdate> {
    let blocs = world.get_resource::<Sessions>().and_then(|s| s.secondaires.iter().find(|s| s.indice == SESSION_2)).map(|s| s.memoire.rejouer()).unwrap_or_default();
    let Some(mut possession) = world.get_resource_mut::<Possession>() else { return Vec::new() };
    let mut sortie: Vec<ObjectUpdate> = possession.quitter_la_carte(SESSION_2, 0).into_iter().collect();
    sortie.extend(blocs.into_iter().filter_map(|u| arbitrer(SESSION_2, u, &mut possession)));
    sortie
}

fn monter(world: &mut World, carte: u32, separation: bool) {
    let continent = continent_de(world, carte);
    let mut monde = MondeDeLaCarte2::nouveau(carte, continent);
    if separation {
        let (guid, _) = session_2(world);
        placer_l_avatar_dans_la_memoire(world, guid);
        // Ce que la file portait est deja dans la memoire : rejoue une seule fois.
        if let Some(mut f) = world.get_resource_mut::<FileDeLaCarte2>() {
            f.0.clear();
        }
        monde.en_attente.0.extend(sortie_et_rejeu(world));
    }
    info!(
        "[carte 2] carte {carte} montee a cote de la carte du joueur 1 ({}), {} bloc(s) a rejouer",
        continent.unwrap_or("sans donnees : ecran d'attente"),
        monde.en_attente.0.len()
    );
    world.resource_mut::<CarteDuJoueur2>().monde = Some(monde);
}

/// Ce que deviennent les entites de la session 2 au demontage de la carte 2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Entites {
    /// La session 2 a change de carte : elle a deja rendu ce qu'elle voyait (`SMSG_NEW_WORLD`,
    /// `sessions.rs`) et ce qui arrive est deja de sa nouvelle carte : seules les tuiles partent.
    Laisser,
    /// Le joueur 1 a rejoint la carte du joueur 2 : sorties tout de suite, rejouees dans la scene du
    /// joueur 1 une fois son origine posee.
    Rejouer,
    /// Session fermee ou ecran partage arrete : sorties.
    Rendre,
}

fn demonter(world: &mut World, entites: Entites) {
    let Some(mut monde) = world.resource_mut::<CarteDuJoueur2>().monde.take() else { return };
    if let Some(id) = world.get_resource::<SystemesDeLaCarte2>().and_then(|s| s.demontage) {
        executer_la_passe(world, &mut monde, PasseDeCarte::default(), &[id]);
    }
    world.remove_resource::<PasseDeCarte>();
    let tuiles = monde.tuiles_posees().len();
    if entites != Entites::Laisser {
        if let Some(mut f) = world.get_resource_mut::<FileDeLaCarte2>() {
            f.0.clear();
        }
    }
    if entites == Entites::Rejouer {
        let (guid, _) = session_2(world);
        placer_l_avatar_dans_la_memoire(world, guid);
        // Les entites de la carte 2 sortent tout de suite ; leur retour attend l'origine du joueur 1.
        let mut blocs = sortie_et_rejeu(world);
        let sortie = (!blocs.is_empty() && matches!(blocs[0], ObjectUpdate::OutOfRange(_))).then(|| blocs.remove(0));
        if let (Some(s), Some(mut file)) = (sortie, world.get_resource_mut::<PendingObjectUpdates>()) {
            file.0.push_front(s);
        }
        world.resource_mut::<CarteDuJoueur2>().rejeu = Some(blocs);
    } else if entites == Entites::Rendre {
        if let Some(sortie) = world.get_resource_mut::<Possession>().and_then(|mut p| p.quitter_la_carte(SESSION_2, 0)) {
            if let Some(mut file) = world.get_resource_mut::<PendingObjectUpdates>() {
                file.0.push_front(sortie);
            }
        }
    }
    info!("[carte 2] carte {} demontee ({tuiles} tuile(s)), entites de la session 2 : {entites:?}", monde.carte);
}

/// TSK-991 etape 4 ter : monte, fait vivre et demonte la carte du joueur 2. Une fois par image, apres
/// les evenements des deux sessions et la passe de la carte 1.
pub fn carte_du_joueur_2_system(world: &mut World) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:carte_du_joueur_2");
    if !world.contains_resource::<CarteDuJoueur2>() {
        return;
    }
    let partage = world.get_resource::<EcranPartage>().is_some_and(|e| e.actif);
    let (guid_2, carte_session) = session_2(world);
    let carte_1 = crate::sessions::carte_principale(world.get_resource::<crate::net_shared::WorldStatusRes>());
    let voulue = carte_2_voulue(partage && guid_2.is_some(), carte_1, carte_session);
    let avant = world.resource::<CarteDuJoueur2>().carte();
    match passage(avant, voulue, carte_session, partage) {
        Passage::Aucun => {}
        Passage::Separation(c) => monter(world, c, true),
        Passage::Changement(c) => {
            demonter(world, Entites::Laisser);
            monter(world, c, false);
        }
        Passage::Reunion { rejouer: true } => demonter(world, Entites::Rejouer),
        // Le joueur 2 a rejoint la carte du joueur 1 (sa session a change de carte) : rien a rendre.
        Passage::Reunion { rejouer: false } if partage && carte_session.is_some() => demonter(world, Entites::Laisser),
        Passage::Reunion { rejouer: false } => demonter(world, Entites::Rendre),
    }

    // Reunion : ce que voyait la session 2 revient dans la scene du joueur 1 une fois son origine posee.
    let origine_posee = world.get_resource::<crate::net_movement::ServerLoginPos>().is_none_or(|l| l.applied || l.pos.is_none());
    if origine_posee && world.resource::<CarteDuJoueur2>().rejeu.is_some() {
        let blocs = world.resource_mut::<CarteDuJoueur2>().rejeu.take().unwrap_or_default();
        info!("[carte 2] {} bloc(s) de la session 2 rejoue(s) dans la scene du joueur 1", blocs.len());
        if let Some(mut file) = world.get_resource_mut::<PendingObjectUpdates>() {
            file.0.extend(blocs);
        }
    }

    let Some(mut monde) = world.resource_mut::<CarteDuJoueur2>().monde.take() else { return };
    let arrives: Vec<ObjectUpdate> = world.get_resource_mut::<FileDeLaCarte2>().map(|mut f| f.0.drain(..).collect()).unwrap_or_default();
    monde.en_attente.0.extend(arrives);
    // Carte 1 : rayon reduit tant que deux cartes sont chargees (`PasseDeCarte` sans centre).
    let rayon = world.get_resource::<ViewDistance>().map_or(2, |v| v.radius);
    let rayon_2 = rayon_a_deux_cartes(rayon);
    if monde.continent.is_some() {
        let voulu = PasseDeCarte { centre: None, rayon: Some(rayon_2) };
        if world.get_resource::<PasseDeCarte>() != Some(&voulu) {
            world.insert_resource(voulu);
        }
    }
    // Carte 2 : centre sur l'avatar du joueur 2 (sinon sa derniere position connue).
    let avatar = guid_2
        .and_then(|g| world.get_resource::<crate::net_entities::TrackedEntities>().and_then(|t| t.0.get(&g).copied()))
        .and_then(|e| world.get::<Transform>(e))
        .map(|t| t.translation);
    let connue = world.get_resource::<EtatJoueur2>().and_then(|e| e.position_monde).map(|(x, y, z, _)| crate::coords::to_scene(x, y, z, monde.origine.x, monde.origine.y));
    let passe = PasseDeCarte { centre: avatar.or(connue), rayon: Some(rayon_2) };
    let systemes = world.get_resource::<SystemesDeLaCarte2>().map(|s| s.passe.clone()).unwrap_or_default();
    // Sans centre, seuls les objets avancent (le streaming partirait de la camera du joueur 1).
    let systemes: Vec<SystemId> = if passe.centre.is_some() { systemes } else { systemes.into_iter().skip(2).collect() };
    // TSK-991 (essai du 2026-12-03, 6 i/s) : le cout de la passe, au journal toutes les 10 s.
    let debut = std::time::Instant::now();
    let rejouee = executer_la_passe(world, &mut monde, passe, &systemes);
    if let Some(mut m) = world.get_resource_mut::<crate::ecran_partage::MesureDuJoueur2>() {
        m.bypass_change_detection().0.passe_carte_2.ajouter(debut.elapsed());
    }
    if !rejouee {
        // Carte sans donnees : rien n'est montre, la memoire garde de quoi rejouer.
        monde.en_attente.0.clear();
    }
    world.resource_mut::<CarteDuJoueur2>().monde = Some(monde);
}

/// Enregistre les systemes de la passe (streaming, etapes differees, objets) et le demontage.
pub fn enregistrer_les_systemes(world: &mut World) {
    let passe = vec![
        world.register_system(crate::tiles::stream_tiles_system),
        world.register_system(crate::tiles::poser_les_etapes_differees_system),
        world.register_system(crate::net_entities::apply_object_updates_system),
    ];
    let demontage = Some(world.register_system(crate::tiles::tout_decharger_system));
    world.insert_resource(SystemesDeLaCarte2 { passe, demontage });
}

/// Les couches de la camera du joueur 2 : celles de la camera 1 sur la meme carte (recopiees comme
/// avant, l'eau comprise), la seule couche de la carte 2 quand elle est chargee a part.
#[allow(clippy::type_complexity)] // systeme Bevy (filtres de requetes)
pub fn couches_de_la_camera_2_system(
    mut commands: Commands,
    carte: Option<Res<CarteDuJoueur2>>,
    source: Query<Option<&RenderLayers>, (With<crate::split_screen::PrimaryCamera>, With<Camera3d>, Without<CameraJoueur2>)>,
    cibles: Query<(Entity, Option<&RenderLayers>), With<CameraJoueur2>>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:couches_de_la_camera_2");
    let Ok(source) = source.single() else { return };
    let voulu = couches_de_la_camera_2(carte.is_some_and(|c| c.chargee()), source);
    for (entite, actuel) in &cibles {
        match (&voulu, actuel) {
            (Some(v), Some(a)) if v == a => {}
            (Some(v), _) => {
                commands.entity(entite).try_insert(v.clone());
            }
            (None, Some(_)) => {
                commands.entity(entite).try_remove::<RenderLayers>();
            }
            (None, None) => {}
        }
    }
}

// TSK-991 decision 17 (2026-12-03) : la copie du ciel du joueur 1 autour de la camera 2 et l'extension
// des lumieres du monde a la couche 10 (etape 4 ter) sont remplacees par le ciel propre au joueur 2
// (`ciel_joueur_2`).

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net_entities::TrackedEntities;
    use crate::sessions::SessionSecondaire;
    use quest3d_net::world::update_object::{ObjectType, Position, UpdateFields};

    const GUID_2: u64 = 0x2;
    const PNJ: u64 = 0xF130_0000_0000_0007;

    fn creation(guid: u64, x: f32, y: f32) -> ObjectUpdate {
        ObjectUpdate::Create {
            guid,
            object_type: ObjectType::Unit,
            position: Some(Position { x, y, z: 10.0, orientation: 0.0, transport: None }),
            fields: UpdateFields::default(),
        }
    }

    /// Tuile posee par `faux_streaming` : la tuile sous le centre de la passe (ou de la camera 1),
    /// a la position de scene que lui donne l'origine courante, avec son terrain.
    fn faux_streaming(
        mut commands: Commands,
        origine: Res<WorldOrigin>,
        config: Res<crate::menu::SpawnConfig>,
        passe: Option<Res<PasseDeCarte>>,
        camera: Query<&Transform, With<crate::split_screen::PrimaryCamera>>,
        mut streamed: ResMut<StreamedTiles>,
    ) {
        let Some(centre) = passe.and_then(|p| p.centre).or_else(|| camera.iter().next().map(|t| t.translation)) else { return };
        let (wx, wy) = crate::coords::to_world(centre.x, centre.z, origine.x, origine.y);
        let tuile = crate::coords::world_to_tile(wx, wy);
        if streamed.contient(tuile) {
            return;
        }
        let (cx, cy) = crate::coords::tile_center_world(tuile.0, tuile.1);
        let racine = commands
            .spawn((RacineDeTuile, Transform::from_translation(crate::coords::to_scene(cx, cy, 0.0, origine.x, origine.y)), Name::new(config.continent)))
            .with_children(|p| {
                p.spawn((TerrainDeTuile { tuile, with_collider: true }, Transform::default()));
            })
            .id();
        streamed.marquer_posee(tuile, racine);
    }

    /// Application des objets reduite : creation a la position de scene de l'origine courante, sortie.
    fn faux_objets(mut commands: Commands, origine: Res<WorldOrigin>, mut file: ResMut<PendingObjectUpdates>, mut suivis: ResMut<TrackedEntities>) {
        while let Some(u) = file.0.pop_front() {
            match u {
                ObjectUpdate::Create { guid, position, .. } => {
                    let p = position.map(|p| crate::coords::to_scene(p.x, p.y, p.z, origine.x, origine.y)).unwrap_or_default();
                    if let Some(vieille) = suivis.0.remove(&guid) {
                        commands.entity(vieille).despawn();
                    }
                    let e = commands.spawn((RemoteEntity { guid, base_color: Color::WHITE, name_key: None }, Transform::from_translation(p))).id();
                    suivis.0.insert(guid, e);
                }
                ObjectUpdate::OutOfRange(guids) => {
                    for g in guids {
                        if let Some(e) = suivis.0.remove(&g) {
                            commands.entity(e).despawn();
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn faux_demontage(mut commands: Commands, mut streamed: ResMut<StreamedTiles>, mut eau: ResMut<crate::water::WaterVolumes>) {
        streamed.despawn_all(&mut commands, &mut eau);
    }

    /// Une `App` sans fenetre : joueur 1 en jeu sur `carte_1`, camera 1 a l'origine, session 2 en jeu.
    fn app(carte_1: u32, partage: bool) -> App {
        let mut app = App::new();
        app.insert_resource(EcranPartage { actif: partage })
            .insert_resource(crate::net_shared::WorldStatusRes(crate::net_shared::WorldStatus::InWorld { player_guid: 1, map_id: carte_1 }))
            .insert_resource(WorldOrigin { x: -8_900.0, y: -100.0 })
            .insert_resource(crate::menu::SpawnConfig { continent: "Azeroth", tile_x: 32, tile_y: 48, offset_x: 0.0, offset_z: 0.0 })
            .insert_resource(ViewDistance { radius: 3 })
            .init_resource::<StreamedTiles>()
            .init_resource::<PlacementSpawnQueue>()
            .init_resource::<crate::water::WaterVolumes>()
            .init_resource::<PendingObjectUpdates>()
            .init_resource::<TrackedEntities>()
            .init_resource::<Possession>()
            .init_resource::<EtatJoueur2>()
            .init_resource::<CentreDuJoueur2>()
            .init_resource::<FileDeLaCarte2>()
            .init_resource::<CarteDuJoueur2>();
        ajouter_les_observateurs(&mut app);
        let mut sessions = Sessions::default();
        let mut s = SessionSecondaire::nouvelle(1, "deux".into(), None, StatutDeSession::EnJeu { guid: GUID_2 }, None);
        s.carte = Some(carte_1);
        sessions.secondaires.push(s);
        app.insert_resource(sessions);
        let passe = vec![
            app.world_mut().register_system(faux_streaming),
            app.world_mut().register_system(|| {}),
            app.world_mut().register_system(faux_objets),
        ];
        let demontage = Some(app.world_mut().register_system(faux_demontage));
        app.insert_resource(SystemesDeLaCarte2 { passe, demontage });
        // Carte 1 : la passe ordinaire (les memes faux systemes, sans echange), puis la carte 2.
        app.add_systems(Update, (faux_streaming, faux_objets, carte_du_joueur_2_system, crate::split_screen::propagate_render_layers_system).chain());
        app.world_mut().spawn((Camera3d::default(), crate::split_screen::PrimaryCamera, Transform::default()));
        app
    }

    /// La session 2 recoit un bloc : memoire, puis file de la scene du joueur 1 ou de la carte 2
    /// (comme `sessions::session_secondaire_system`).
    fn recevoir(app: &mut App, u: ObjectUpdate) {
        let w = app.world_mut();
        let carte_1 = crate::sessions::carte_principale(w.get_resource::<crate::net_shared::WorldStatusRes>());
        let carte_2 = w.resource::<Sessions>().secondaires[0].carte;
        w.resource_mut::<Sessions>().secondaires[0].memoire.retenir(&u);
        let Some(u) = arbitrer(1, u, &mut w.resource_mut::<Possession>()) else { return };
        if crate::routage_joueur_2::meme_carte(carte_1, carte_2) {
            w.resource_mut::<PendingObjectUpdates>().0.push_back(u);
        } else {
            w.resource_mut::<FileDeLaCarte2>().pousser(u);
        }
    }

    /// La session 2 change de carte (`SMSG_NEW_WORLD`, comme `sessions::session_secondaire_system`).
    fn changer_de_carte(app: &mut App, carte: u32) {
        let w = app.world_mut();
        let mut sessions = w.resource_mut::<Sessions>();
        sessions.secondaires[0].carte = Some(carte);
        sessions.secondaires[0].memoire.vider();
        if let Some(sortie) = w.resource_mut::<Possession>().quitter_la_carte(1, 0) {
            w.resource_mut::<PendingObjectUpdates>().0.push_front(sortie);
        }
    }

    fn entite(app: &App, guid: u64) -> Option<Entity> {
        app.world().resource::<TrackedEntities>().0.get(&guid).copied()
    }

    fn racines(app: &mut App) -> Vec<(Vec3, bool, Option<RenderLayers>)> {
        let w = app.world_mut();
        let mut v: Vec<_> = w
            .query_filtered::<(&Transform, Has<DeLaCarte2>, Option<&RenderLayers>), With<RacineDeTuile>>()
            .iter(w)
            .map(|(t, c, l)| (t.translation, c, l.cloned()))
            .collect();
        v.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
        v
    }

    /// TSK-991 etape 4 ter : a un joueur (ou la session 2 sur la meme carte), aucune passe : une
    /// seule tuile, sans etiquette ni couche, aucune `PasseDeCarte`.
    #[test]
    fn sur_une_seule_carte_rien_ne_change() {
        for partage in [false, true] {
            let mut app = app(0, partage);
            app.update();
            app.update();
            let r = racines(&mut app);
            assert_eq!(r.len(), 1, "une seule carte chargee");
            assert!(!r[0].1 && r[0].2.is_none(), "ni etiquette ni couche : {r:?}");
            assert!(app.world().get_resource::<PasseDeCarte>().is_none(), "aucune passe : rayon et centre d'avant");
            assert!(app.world().resource::<CarteDuJoueur2>().monde.is_none());
        }
    }

    /// Deux continents : la carte 2 se monte, ses tuiles sont distinctes et loin (origine decalee),
    /// etiquetees et sur la couche de la carte 2 ; les entites de la session 2 y naissent ; la carte
    /// 1 garde les siennes, son origine et son continent ; puis la reunion rend tout a la carte 1.
    #[test]
    fn deux_continents_deux_mondes_puis_reunion() {
        let mut app = app(0, true);
        app.update();
        // Le joueur 2 part pour Kalimdor (carte 1) : sa session change de carte, ses creations arrivent.
        changer_de_carte(&mut app, 1);
        recevoir(&mut app, creation(GUID_2, 9_900.0, 2_500.0));
        recevoir(&mut app, creation(PNJ, 9_910.0, 2_505.0));
        app.update();
        app.update();
        {
            let carte = app.world().resource::<CarteDuJoueur2>();
            assert_eq!(carte.carte(), Some(1));
            assert!(carte.chargee());
            assert_eq!(carte.monde.as_ref().unwrap().continent, Some("Kalimdor"));
        }
        let r = racines(&mut app);
        assert_eq!(r.len(), 2, "deux mondes : {r:?}");
        let (carte_1, carte_2) = (&r[0], &r[1]);
        assert!(!carte_1.1 && carte_1.2.is_none(), "la tuile de la carte 1 reste sur la couche 0");
        assert!(carte_2.1 && carte_2.2 == Some(couches_de_la_carte_2()), "la tuile de la carte 2 est sur sa couche");
        assert!(carte_2.0.x - carte_1.0.x > 50_000.0, "physique separee par la distance : {r:?}");
        let tuiles_2 = app.world().resource::<CarteDuJoueur2>().monde.as_ref().unwrap().tuiles_posees();
        let tuiles_1 = app.world().resource::<StreamedTiles>().tuiles_posees();
        assert_eq!(tuiles_1, vec![crate::coords::world_to_tile(-8_900.0, -100.0)], "carte 1 : la tuile sous la camera du joueur 1");
        assert_ne!(tuiles_1, tuiles_2);
        assert_eq!(tuiles_2, vec![crate::coords::world_to_tile(9_900.0, 2_500.0)], "carte 2 : la tuile sous le joueur 2");
        // Entites : l'avatar 2 et le PNJ sur la carte 2, a leurs coordonnees de la carte 2.
        let (origine_x, origine_y) = origine_de_la_carte_2();
        for guid in [GUID_2, PNJ] {
            let e = entite(&app, guid).expect("entite creee");
            let w = app.world();
            assert!(w.get::<DeLaCarte2>(e).is_some());
            assert_eq!(w.get::<RenderLayers>(e), Some(&couches_de_la_carte_2()));
        }
        let avatar = app.world().get::<Transform>(entite(&app, GUID_2).unwrap()).unwrap().translation;
        assert!((avatar - crate::coords::to_scene(9_900.0, 2_500.0, 10.0, origine_x, origine_y)).length() < 0.05);
        // Les ressources de la carte 1 sont intactes apres la passe.
        assert_eq!(app.world().resource::<WorldOrigin>().x, -8_900.0);
        assert_eq!(app.world().resource::<crate::menu::SpawnConfig>().continent, "Azeroth");
        assert_eq!(app.world().resource::<PasseDeCarte>().rayon, Some(2), "rayon reduit de la carte 1 (3 -> 2)");
        assert!(app.world().resource::<CentreDuJoueur2>().0.is_none(), "la carte 1 ne se charge pas autour du joueur 2");
        // Le joueur 2 marche : sa position (cote client) est notee, puis le joueur 1 le rejoint sur Kalimdor.
        app.world_mut().resource_mut::<EtatJoueur2>().position_monde = Some((9_950.0, 2_520.0, 12.0, 0.0));
        app.world_mut().resource_mut::<crate::net_shared::WorldStatusRes>().0 = crate::net_shared::WorldStatus::InWorld { player_guid: 1, map_id: 1 };
        app.update();
        app.update();
        app.update();
        assert!(app.world().resource::<CarteDuJoueur2>().monde.is_none(), "carte 2 demontee");
        assert!(app.world().get_resource::<PasseDeCarte>().is_none(), "rayon d'avant pour la carte 1");
        assert!(racines(&mut app).iter().all(|r| !r.1), "plus aucune tuile de la carte 2");
        // Ce que voyait la session 2 est rejoue dans la scene du joueur 1 (origine 1, couche 0).
        let o1 = { let o = app.world().resource::<WorldOrigin>(); (o.x, o.y) };
        let e = entite(&app, GUID_2).expect("avatar rejoue");
        let w = app.world();
        assert!(w.get::<DeLaCarte2>(e).is_none() && w.get::<RenderLayers>(e).is_none());
        let avatar = w.get::<Transform>(e).unwrap().translation;
        assert!((avatar - crate::coords::to_scene(9_950.0, 2_520.0, 12.0, o1.0, o1.1)).length() < 0.05, "position du client : {avatar}");
        assert!(entite(&app, PNJ).is_some_and(|e| app.world().get::<DeLaCarte2>(e).is_none()));
    }

    /// Le joueur 1 quitte la carte ou les deux jouaient : ce que voit la session 2 (qui ne recoit
    /// rien de nouveau du serveur) passe sur la carte 2.
    #[test]
    fn le_joueur_1_part_et_le_joueur_2_garde_ce_qu_il_voit() {
        let mut app = app(0, true);
        recevoir(&mut app, creation(PNJ, -8_910.0, -110.0));
        app.update();
        let pnj = entite(&app, PNJ).expect("PNJ dans la scene commune");
        assert!(app.world().get::<DeLaCarte2>(pnj).is_none());
        // Le joueur 1 prend un bateau pour Kalimdor ; le joueur 2 reste a Hurlevent.
        app.world_mut().resource_mut::<crate::net_shared::WorldStatusRes>().0 = crate::net_shared::WorldStatus::InWorld { player_guid: 1, map_id: 1 };
        app.update();
        app.update();
        let carte = app.world().resource::<CarteDuJoueur2>();
        assert_eq!(carte.carte(), Some(0), "la carte 2 est l'ancienne carte commune");
        let pnj_2 = entite(&app, PNJ).expect("PNJ rejoue sur la carte 2");
        assert_ne!(pnj, pnj_2);
        assert!(app.world().get_entity(pnj).is_err(), "l'ancienne entite est sortie de la scene du joueur 1");
        assert!(app.world().get::<DeLaCarte2>(pnj_2).is_some());
        let (ox, oy) = origine_de_la_carte_2();
        let p = app.world().get::<Transform>(pnj_2).unwrap().translation;
        assert!((p - crate::coords::to_scene(-8_910.0, -110.0, 10.0, ox, oy)).length() < 0.05);
    }

    /// Le joueur 2 change de carte separee (continent -> instance -> autre continent) : la carte 2
    /// est remplacee ; une carte sans donnees connues montre l'ecran d'attente sans rien charger.
    #[test]
    fn la_carte_2_suit_les_changements_de_carte_du_joueur_2() {
        let mut app = app(0, true);
        changer_de_carte(&mut app, 1);
        recevoir(&mut app, creation(GUID_2, 9_900.0, 2_500.0));
        app.update();
        app.update();
        assert!(app.world().resource::<CarteDuJoueur2>().chargee());
        // Instance sans MPQ monte dans ce test : sans donnees, ecran d'attente.
        changer_de_carte(&mut app, 36);
        app.update();
        let carte = app.world().resource::<CarteDuJoueur2>();
        assert_eq!(carte.carte(), Some(36));
        assert!(!carte.chargee() && carte.origine().is_none());
        assert!(racines(&mut app).iter().all(|r| !r.1), "tuiles de Kalimdor retirees");
        assert!(app.world().get_resource::<PasseDeCarte>().is_none());
        // Outreterre : chargee a nouveau.
        changer_de_carte(&mut app, 530);
        recevoir(&mut app, creation(GUID_2, -1_000.0, 5_000.0));
        app.update();
        app.update();
        let carte = app.world().resource::<CarteDuJoueur2>();
        assert_eq!(carte.monde.as_ref().unwrap().continent, Some("wotlk/Expansion01"));
        assert!(racines(&mut app).iter().any(|r| r.1));
    }

    /// Fin de la session 2 (ou de l'ecran partage) : la carte 2 et ses entites disparaissent, rien
    /// n'est rejoue.
    #[test]
    fn la_fin_de_la_session_2_demonte_la_carte_2() {
        let mut app = app(0, true);
        changer_de_carte(&mut app, 1);
        recevoir(&mut app, creation(PNJ, 9_910.0, 2_505.0));
        app.update();
        app.update();
        assert!(entite(&app, PNJ).is_some());
        app.world_mut().resource_mut::<Sessions>().secondaires.clear();
        app.update();
        app.update();
        assert!(app.world().resource::<CarteDuJoueur2>().monde.is_none());
        assert!(entite(&app, PNJ).is_none(), "entites de la carte 2 sorties");
        assert!(racines(&mut app).iter().all(|r| !r.1));
        assert_eq!(app.world().resource::<CarteDuJoueur2>().rejeu_en_attente(), 0);
    }

    /// TSK-991 (essai du 2026-12-03 : joueur 1 a Durotar, joueur 2 a Dalaran, vue du joueur 2 bleu
    /// uni) : deux cartes chargees, la camera 2 (montee, suivant l'avatar 2, couches posees par les vrais
    /// systemes) a l'avatar 2 et la tuile de Dalaran dans son frustum ET sur une couche qu'elle voit ;
    /// elle ne voit ni la carte 1 (couche), ni ne se fait effacer par la camera 1 (ordre).
    #[test]
    fn tsk991_la_camera_2_voit_la_carte_2() {
        use bevy::camera::primitives::Sphere;
        let mut app = app(1, true);
        app.init_resource::<crate::ecran_partage::EntreesJoueur2>().init_resource::<Time>().init_resource::<crate::ecran_partage::MesureDuJoueur2>();
        app.add_systems(
            Update,
            (
                crate::sessions::etiqueter_les_avatars_secondaires_system,
                crate::ecran_partage::monter_la_camera_2_system,
                crate::ecran_partage::suivre_l_avatar_2_system,
                couches_de_la_camera_2_system,
            )
                .chain()
                .after(carte_du_joueur_2_system),
        );
        // Joueur 1 a Durotar (carte 1), joueur 2 a Dalaran (carte 571).
        changer_de_carte(&mut app, 571);
        recevoir(&mut app, creation(GUID_2, 5_804.0, 624.0));
        recevoir(&mut app, creation(PNJ, 5_806.0, 625.0));
        for _ in 0..4 {
            app.update();
        }
        assert_eq!(app.world().resource::<CarteDuJoueur2>().monde.as_ref().and_then(|m| m.continent), Some("wotlk/Northrend"));
        let w = app.world_mut();
        let (camera, transform, projection, couches) = w
            .query_filtered::<(&Camera, &Transform, &Projection, &RenderLayers), With<CameraJoueur2>>()
            .single(w)
            .expect("camera 2 montee, avec ses couches");
        let (ordre, transform, couches) = (camera.order, *transform, couches.clone());
        let frustum = projection.compute_frustum(&GlobalTransform::from(transform));
        let ordre_1 = w.query_filtered::<&Camera, (With<crate::split_screen::PrimaryCamera>, Without<CameraJoueur2>)>().single(w).unwrap().order;
        assert!(ordre > ordre_1, "la camera 2 passe apres la camera 1, qui efface la texture partagee");
        let avatar = entite(&app, GUID_2).unwrap();
        let w = app.world();
        assert!(w.get::<crate::sessions::AvatarSecondaire>(avatar).is_some());
        let position = w.get::<Transform>(avatar).unwrap().translation;
        assert!(position.x > 50_000.0, "avatar 2 sur la carte 2 (origine decalee) : {position}");
        assert!(frustum.intersects_sphere(&Sphere { center: position.into(), radius: 1.0 }, true), "avatar 2 dans le frustum de la camera 2");
        assert!(couches.intersects(w.get::<RenderLayers>(avatar).unwrap()), "avatar 2 sur une couche de la camera 2");
        let r = racines(&mut app);
        let (tuile_1, tuile_2) = (r.iter().find(|r| !r.1).unwrap(), r.iter().find(|r| r.1).unwrap());
        let demi_diagonale = crate::coords::ADT_TILE_YD * std::f32::consts::FRAC_1_SQRT_2 + 1.0;
        assert!(frustum.intersects_sphere(&Sphere { center: tuile_2.0.into(), radius: demi_diagonale }, true), "tuile de Dalaran dans le frustum");
        assert!(couches.intersects(tuile_2.2.as_ref().unwrap()), "tuile de Dalaran sur une couche de la camera 2");
        assert!(!couches.intersects(&tuile_1.2.clone().unwrap_or_default()), "la carte 1 n'est pas vue par la camera 2");
        assert!(couches.intersects(&quest3d_multi::ciel::couches_du_ciel(1)), "son ciel est vu");
        // Le cout de la passe de la carte 2 est mesure a chaque image (journal toutes les 10 s).
        assert!(app.world().resource::<crate::ecran_partage::MesureDuJoueur2>().0.passe_carte_2.fois >= 3);
    }

    #[test]
    fn l_origine_du_joueur_2_est_celle_de_sa_carte() {
        let o1 = WorldOrigin { x: 1.0, y: 2.0 };
        assert_eq!(origine_du_joueur_2(None, Some(&o1)), Some((1.0, 2.0)));
        let mut c = CarteDuJoueur2::default();
        assert_eq!(origine_du_joueur_2(Some(&c), Some(&o1)), Some((1.0, 2.0)));
        c.monde = Some(MondeDeLaCarte2::nouveau(1, Some("Kalimdor")));
        assert_eq!(origine_du_joueur_2(Some(&c), Some(&o1)), Some(origine_de_la_carte_2()));
        c.monde = Some(MondeDeLaCarte2::nouveau(36, None));
        assert_eq!(origine_du_joueur_2(Some(&c), Some(&o1)), Some((1.0, 2.0)), "carte sans donnees : rien a part");
    }
}
