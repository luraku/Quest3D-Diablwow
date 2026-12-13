//! Minicarte du FrameXML (TSK-541, TSK-572) : le cadre `Minimap` de
//! `Minimap.xml` affiche une image que l'hote compose avec les tuiles du
//! client (`Textures\Minimap\md5translate.trs`, comme WoWee
//! `rendering/minimap.cpp`), masquee en disque, la fleche du joueur orientee
//! au centre. Nord en haut : c'est le reglage par defaut du client
//! (`rotateMinimap` a 0).
//!
//! Le meme systeme tient la zone (`GetZoneText`, lue dans l'ADT et
//! `AreaTable.dbc`) et l'heure du serveur (`GetGameTime`) du Lua a jour.

use std::collections::HashMap;
use std::sync::Arc;

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use quest3d_gui::{GuiModelTargets, GuiState};
use quest3d_formats::dbc::DbcTable;
use quest3d_mpq::MpqSet;
use crate::coords::{to_world, world_to_tile, ADT_TILE_YD};

use crate::camera_follow::{Avatar, M2_YAW_OFF};
use crate::gui_host::{UiFamily, UiFamilyRegistry};
use crate::role_icons::{cle_de_pistage, decoder_role, RoleId, PISTAGES};
use bevy::ecs::system::SystemParam;

/// Cote de l'image composee, en pixels.
const COTE: usize = 256;
/// Diametre vu, en yards, par niveau de zoom exterieur (0 a 5) du client.
const DIAMETRES_YD: [f32; 6] = [466.667, 400.0, 333.333, 266.667, 200.0, 133.333];
/// Cote du cadre `Minimap` (`Minimap.xml`) et de la fleche du joueur
/// (`MinimapPing_OnLoad`), en unites d'interface.
const COTE_CADRE: f32 = 140.0;
const COTE_FLECHE: f32 = 40.0;
/// Cote d'un glyphe de donneur de quete, en unites d'interface.
const COTE_MARQUE: f32 = 16.0;

/// AreaTable.dbc 3.3.5a : 36 colonnes (mesure sur le client).
const CHAMPS_AREA: u32 = 36;
const AREA_PARENT: usize = 2;
const AREA_BIT: usize = 3;
const AREA_DRAPEAUX: usize = 4;
const AREA_NOM: usize = 11;
const AREA_MASQUE_FACTION: usize = 28;
const DRAPEAU_SANCTUAIRE: u32 = 0x800;
/// Demi-cote d'un MCNK (16 par tuile ADT), en yards.
const DEMI_MCNK: f32 = ADT_TILE_YD / 32.0;

struct Tuile {
    rgba: Vec<u8>,
    l: usize,
    h: usize,
}

impl Tuile {
    fn lire(mpq: &MpqSet, chemin: &str) -> Option<Self> {
        let octets = mpq.read(chemin)?;
        let (rgba, l, h) = quest3d_formats::blp::decode_blp(&octets).ok()?;
        Some(Self { rgba, l: l as usize, h: h as usize })
    }

    fn pixel(&self, u: f32, v: f32) -> [u8; 4] {
        let x = ((u * self.l as f32) as usize).min(self.l - 1);
        let y = ((v * self.h as f32) as usize).min(self.h - 1);
        let i = (y * self.l + x) * 4;
        [self.rgba[i], self.rgba[i + 1], self.rgba[i + 2], self.rgba[i + 3]]
    }
}

struct Zone {
    /// `AreaBit` : position du bit d'exploration dans `PLAYER_EXPLORED_ZONES`.
    bit: u32,
    nom: String,
    parent: u32,
    drapeaux: u32,
    masque: u32,
}

/// Tables et caches de la minicarte, charges une fois depuis les MPQ.
#[derive(Resource)]
#[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
pub struct DonneesDeMinicarte {
    mpq: Arc<MpqSet>,
    /// `azeroth\map32_48` (minuscules) -> chemin de la BLP.
    traduction: HashMap<String, String>,
    tuiles: HashMap<String, Option<Arc<Tuile>>>,
    fleche: Option<Tuile>,
    icones: Option<Tuile>,
    /// TSK-759 : icones de role lues dans `Interface\Icons` a la demande.
    icones_roles: HashMap<RoleId, Option<Arc<Tuile>>>,
    zones: HashMap<u32, Zone>,
    /// `WMOAreaTable.dbc` : (`WMOID`, `WMOGroupID`) -> `AreaTableID` (TSK-840).
    aires_wmo: HashMap<(u32, u32, u32), u32>,
    /// Zone de chaque MCNK d'une tuile ADT : (x, y mangos du centre, area).
    aires: HashMap<(String, i32, i32), Vec<(f32, f32, u32)>>,
    /// TSK-1140 : tuiles de minicarte des WMO (`md5translate`, `wmo\...\x_<groupe>_<a>_<b>`) :
    /// chemin du WMO sans `world\` ni `.wmo` (minuscules) -> groupe -> (a, b) -> cle de `traduction`.
    tuiles_wmo: HashMap<String, HashMap<usize, HashMap<(i32, i32), String>>>,
}

/// TSK-1140 : `wmo\northrend\dalaran\nd_dalaran_091_02_05` -> (`wmo\northrend\dalaran\nd_dalaran`, 91, 2, 5).
fn cle_de_tuile_wmo(cle: &str) -> Option<(&str, usize, i32, i32)> {
    if !cle.starts_with("wmo\\") {
        return None;
    }
    let mut p = cle.rsplitn(4, '_');
    let (b, a, g, base) = (p.next()?, p.next()?, p.next()?, p.next()?);
    if g.len() != 3 {
        return None;
    }
    Some((base, g.parse().ok()?, a.parse().ok()?, b.parse().ok()?))
}

/// TSK-1140 : un groupe WMO dans la minicarte : coin minimal de sa boite (pixels, 2 par unite),
/// bas de la boite et blocs de 256 px (wow.export `wmo-minimap.js`).
struct GroupeDeMinicarte {
    min_px: Vec2,
    /// TSK-1340 : coin maximal couvert par les blocs (exclu) : un pixel hors de la boite saute le groupe
    /// sans recherche dans `blocs` (Hurlevent : jusqu'a 92 groupes, 65 536 pixels, 10 fois par seconde).
    max_px: Vec2,
    blocs: HashMap<(i32, i32), Arc<Tuile>>,
}

impl GroupeDeMinicarte {
    fn nouveau(min_px: Vec2, blocs: HashMap<(i32, i32), Arc<Tuile>>) -> Self {
        let (bx, by) = blocs.keys().fold((0, 0), |(x, y), &(i, j)| (x.max(i + 1), y.max(j + 1)));
        GroupeDeMinicarte { min_px, max_px: min_px + Vec2::new(bx as f32, by as f32) * 256.0, blocs }
    }
}

/// TSK-1140 : la minicarte du WMO ou se trouve le joueur, posee sur le terrain. `inverse` : scene ->
/// repere du WMO (Z en haut). Groupes du plus bas au plus haut : le plus haut l'emporte.
struct Superposition {
    inverse: bevy::math::Affine3A,
    avatar: Vec3,
    groupes: Vec<GroupeDeMinicarte>,
}

impl Superposition {
    /// Couleur au point (`est`, `sud`) yards du joueur, s'il tombe sur une tuile non transparente.
    fn pixel(&self, est: f32, sud: f32) -> Option<[u8; 4]> {
        let l = self.inverse.transform_point3(self.avatar + Vec3::new(est, 0.0, sud));
        let (x, y) = (l.x * 2.0, l.y * 2.0);
        // Le plus haut groupe opaque l'emporte : on part du plus haut et on s'arrete au premier.
        for g in self.groupes.iter().rev() {
            if x < g.min_px.x || y < g.min_px.y || x >= g.max_px.x || y >= g.max_px.y {
                continue;
            }
            let (u, v) = (x - g.min_px.x, y - g.min_px.y);
            let (bx, by) = ((u / 256.0).floor(), (v / 256.0).floor());
            let Some(t) = g.blocs.get(&(bx as i32, by as i32)) else { continue };
            // Colonne vers +X ; le haut de l'image est le +Y du bloc.
            let p = t.pixel((u - bx * 256.0) / 256.0, 1.0 - (v - by * 256.0) / 256.0);
            if p[3] >= 8 {
                return Some(p);
            }
        }
        None
    }
}

impl DonneesDeMinicarte {
    /// Aire de `WMOAreaTable` pour (WMOID, nameSet, groupe), sinon la ligne du WMO entier (groupe -1).
    fn aire_du_batiment(&self, wmo: u32, name_set: u32, groupe: u32) -> Option<u32> {
        self.aires_wmo.get(&(wmo, name_set, groupe)).or_else(|| self.aires_wmo.get(&(wmo, name_set, u32::MAX))).copied()
    }

    pub fn load(mpq: Arc<MpqSet>) -> Self {
        let mut traduction = HashMap::new();
        match mpq.read(r"Textures\Minimap\md5translate.trs") {
            Some(o) => {
                for ligne in String::from_utf8_lossy(&o).lines() {
                    let Some((cle, fichier)) = ligne.trim_end().split_once('\t') else { continue };
                    if cle.starts_with("dir:") {
                        continue;
                    }
                    let cle = cle.trim_end_matches(".blp").to_ascii_lowercase();
                    traduction.insert(cle, format!(r"Textures\Minimap\{fichier}"));
                }
            }
            None => warn!("[minicarte] md5translate.trs absent : carte vide"),
        }
        let mut zones = HashMap::new();
        match mpq.read(r"DBFilesClient\AreaTable.dbc").and_then(|o| DbcTable::parse(&o).ok()) {
            Some(t) if t.field_count as u32 == CHAMPS_AREA => {
                for r in (0..t.record_count).filter_map(|i| t.get_row_by_index(i)) {
                    zones.insert(r.get_u32(0), Zone {
                        bit: r.get_u32(AREA_BIT),
                        nom: r.get_string(AREA_NOM).to_string(),
                        parent: r.get_u32(AREA_PARENT),
                        drapeaux: r.get_u32(AREA_DRAPEAUX),
                        masque: r.get_u32(AREA_MASQUE_FACTION),
                    });
                }
            }
            Some(t) => warn!("[minicarte] AreaTable.dbc : {} colonnes, {CHAMPS_AREA} attendues", t.field_count),
            None => warn!("[minicarte] AreaTable.dbc illisible"),
        }
        let mut aires_wmo = HashMap::new();
        match mpq.read(r"DBFilesClient\WMOAreaTable.dbc").and_then(|o| DbcTable::parse(&o).ok()) {
            // 3.3.5a : 0 ID, 1 WMOID, 2 NameSetID, 3 WMOGroupID, ..., 10 AreaTableID (mesure sur le client).
            Some(t) if t.field_count >= 12 => {
                for r in (0..t.record_count).filter_map(|i| t.get_row_by_index(i)) {
                    if r.get_u32(10) != 0 {
                        aires_wmo.entry((r.get_u32(1), r.get_u32(2), r.get_u32(3))).or_insert(r.get_u32(10));
                    }
                }
            }
            _ => warn!("[minicarte] WMOAreaTable.dbc illisible : pas d'aire de bâtiment"),
        }
        let fleche = Tuile::lire(&mpq, r"Interface\Minimap\MinimapArrow.blp");
        let icones = Tuile::lire(&mpq, r"Interface\Minimap\ObjectIcons.blp");
        info!("[minicarte] {} tuiles connues, {} zones, fleche {}", traduction.len(), zones.len(), fleche.is_some());
        #[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
        let mut tuiles_wmo: HashMap<String, HashMap<usize, HashMap<(i32, i32), String>>> = HashMap::new();
        for cle in traduction.keys() {
            if let Some((base, g, a, b)) = cle_de_tuile_wmo(cle) {
                tuiles_wmo.entry(base.to_string()).or_default().entry(g).or_default().insert((a, b), cle.clone());
            }
        }
        info!("[minicarte] {} WMO avec minicarte", tuiles_wmo.len());
        Self { mpq, traduction, tuiles: HashMap::new(), fleche, icones, icones_roles: HashMap::new(), zones, aires_wmo, aires: HashMap::new(), tuiles_wmo }
    }

    fn icone_de_role(&mut self, role: RoleId) -> Option<Arc<Tuile>> {
        let mpq = &self.mpq;
        self.icones_roles
            .entry(role)
            .or_insert_with(|| {
                let t = Tuile::lire(mpq, &format!("Interface\\Icons\\{}.blp", role.def().icone)).map(Arc::new);
                if t.is_none() {
                    warn!("[minicarte] icone de role {} introuvable, carre de couleur seul", role.def().icone);
                }
                t
            })
            .clone()
    }

    fn tuile_par_cle(&mut self, cle: &str) -> Option<Arc<Tuile>> {
        if let Some(t) = self.tuiles.get(cle) {
            return t.clone();
        }
        let t = self.traduction.get(cle).and_then(|c| Tuile::lire(&self.mpq, c)).map(Arc::new);
        self.tuiles.insert(cle.to_string(), t.clone());
        t
    }

    /// TSK-1140 : la minicarte du WMO dont un groupe contient le joueur (`point`, scene), s'il en a une :
    /// les groupes de ce WMO, sauf ceux qui commencent au-dessus du joueur, dans la vue (`rayon` yards).
    fn superposition<'a>(
        &mut self,
        point: Vec3,
        rayon: f32,
        groupes: impl Iterator<Item = (&'a GlobalTransform, &'a crate::wmo_loader::WmoGroupEntity)> + Clone,
    ) -> Option<Superposition> {
        let cle = |g: &crate::wmo_loader::WmoGroupEntity| {
            let m = g.modele.to_ascii_lowercase().replace('/', "\\");
            let m = m.strip_prefix("world\\").unwrap_or(&m).trim_end_matches(".wmo").to_string();
            m
        };
        // Le plus petit groupe contenant le joueur, parmi les WMO qui ont des tuiles.
        let (gt, base) = groupes
            .clone()
            .filter_map(|(gt, g)| {
                let base = cle(g);
                self.tuiles_wmo.contains_key(&base).then_some(())?;
                let local = gt.affine().inverse().transform_point3(point);
                let dedans = local.cmpge(g.bounding_box_min).all() && local.cmple(g.bounding_box_max).all();
                let t = g.bounding_box_max - g.bounding_box_min;
                dedans.then_some((t.x * t.y * t.z, *gt, base))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, gt, b)| (gt, b))?;
        let inverse = gt.affine().inverse();
        let local = inverse.transform_point3(point);
        let (centre, r) = (Vec2::new(local.x, local.y) * 2.0, rayon * 2.0 * std::f32::consts::SQRT_2);
        let mut retenus: Vec<(usize, Vec3, Vec3)> = groupes
            .filter(|(g_gt, g)| cle(g) == base && g_gt.translation().distance(gt.translation()) < 0.01)
            .map(|(_, g)| (g.group_index, g.bounding_box_min, g.bounding_box_max))
            .filter(|(_, mn, _)| mn.z <= local.z + 2.0)
            .filter(|(_, mn, mx)| {
                let (a, b) = (Vec2::new(mn.x, mn.y) * 2.0, Vec2::new(mx.x, mx.y) * 2.0 + Vec2::splat(256.0));
                centre.x + r >= a.x && centre.x - r <= b.x && centre.y + r >= a.y && centre.y - r <= b.y
            })
            .collect();
        retenus.sort_by(|a, b| a.1.z.total_cmp(&b.1.z));
        let mut sortie = Vec::new();
        for (index, mn, _) in retenus {
            let Some(blocs) = self.tuiles_wmo.get(&base).and_then(|t| t.get(&index)).cloned() else { continue };
            let blocs: HashMap<(i32, i32), Arc<Tuile>> = blocs.into_iter().filter_map(|(k, c)| Some((k, self.tuile_par_cle(&c)?))).collect();
            if !blocs.is_empty() {
                sortie.push(GroupeDeMinicarte::nouveau(Vec2::new(mn.x, mn.y) * 2.0, blocs));
            }
        }
        (!sortie.is_empty()).then_some(Superposition { inverse, avatar: point, groupes: sortie })
    }

    fn tuile(&mut self, continent: &str, x: i32, y: i32) -> Option<Arc<Tuile>> {
        // TSK-774 : `md5translate.trs` range les tuiles sous `expansion01\map..`, pas `wotlk/expansion01\map..`
        // (nom de dossier du bake) ; sans cette coupe la minicarte d'Outreterre/Norfendre restait noire.
        let continent = crate::adt_loader::nom_wdt_mpq(continent);
        let cle = format!(r"{continent}\map{x}_{y}").to_ascii_lowercase();
        if let Some(t) = self.tuiles.get(&cle) {
            return t.clone();
        }
        let t = self
            .traduction
            .get(&cle)
            .cloned()
            // TSK-1260 : client 4.4 sans md5translate : la minicarte de la tuile vient du `MAID` du WDT.
            .or_else(|| Some(format!("fdid:{}", self.mpq.fdid_de_minicarte(continent, x.try_into().ok()?, y.try_into().ok()?)?)))
            .and_then(|c| Tuile::lire(&self.mpq, &c))
            .map(Arc::new);
        self.tuiles.insert(cle, t.clone());
        t
    }

    /// Zone du MCNK sous le joueur.
    fn aire(&mut self, continent: &str, wx: f32, wy: f32) -> Option<u32> {
        let (tx, ty) = world_to_tile(wx, wy);
        let cle = (continent.to_string(), tx, ty);
        if !self.aires.contains_key(&cle) {
            let morceaux = crate::adt_loader::read_adt_bytes(&self.mpq, continent, ty as u32, tx as u32)
                .and_then(|o| quest3d_formats::adt::AdtTile::parse(&o).ok())
                // `position` : coin nord-ouest du MCNK, X puis Y mangos
                // (mesure sur la tuile de Comte-du-Nord) ; on garde le centre.
                .map(|t| t.chunks.iter().map(|c| (c.position[0] - DEMI_MCNK, c.position[1] - DEMI_MCNK, c.area_id)).collect())
                .unwrap_or_default();
            self.aires.insert(cle.clone(), morceaux);
        }
        self.aires[&cle]
            .iter()
            .min_by(|a, b| {
                let d = |c: &(f32, f32, u32)| (c.0 - wx).powi(2) + (c.1 - wy).powi(2);
                d(a).total_cmp(&d(b))
            })
            .map(|c| c.2)
    }

    /// TSK-761 : couches de detail des cartes, avec le bit d'exploration de chaque aire.
    fn overlays_du_monde(&self) -> Vec<quest3d_lua::state::OverlayLua> {
        crate::carte_du_monde::lire_overlays(&self.mpq, |aire| self.zones.get(&aire).map(|z| z.bit).unwrap_or(0))
    }

    /// TSK-755 : bornes des cartes du monde, nommees d'apres `AreaTable`.
    pub(crate) fn cartes_du_monde(&self) -> Vec<quest3d_lua::state::CarteLua> {
        crate::carte_du_monde::lire(&self.mpq, |aire| self.zones.get(&aire).map(|z| z.nom.clone()))
    }

    /// Zone et sous-zone d'une aire : la zone est l'ancetre sans parent.
    fn zone_lua(&self, aire: u32) -> quest3d_lua::state::ZoneLua {
        let Some(z) = self.zones.get(&aire) else { return Default::default() };
        let mut racine = z;
        let mut aire_racine = aire;
        for _ in 0..8 {
            match self.zones.get(&racine.parent) {
                Some(p) if racine.parent != 0 => {
                    aire_racine = racine.parent;
                    racine = p;
                }
                _ => break,
            }
        }
        let sous_zone = if std::ptr::eq(racine, z) { String::new() } else { z.nom.clone() };
        quest3d_lua::state::ZoneLua {
            aire_racine,
            zone: racine.nom.clone(),
            sous_zone,
            masque_faction: if z.masque != 0 { z.masque } else { racine.masque },
            sanctuaire: (z.drapeaux | racine.drapeaux) & DRAPEAU_SANCTUAIRE != 0,
        }
    }
}

/// Une marque sur la carte : decalage en yards (est, sud) et case de
/// `ObjectIcons.blp`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Marque {
    pub est: f32,
    pub sud: f32,
    pub case: usize,
    /// TSK-759 : icone de role (meme table que le monde 3D) a la place d'une case d'`ObjectIcons`.
    pub role: Option<RoleId>,
}

impl Marque {
    /// Cle de comparaison : deux marques de roles differents ne se confondent pas.
    fn cle(&self) -> usize {
        match self.role {
            Some(r) => 100 + RoleId::TOUS.iter().position(|x| *x == r).unwrap_or(0),
            None => self.case,
        }
    }
}

/// Plafond de marques de role sur la minicarte (les plus proches d'abord).
const PLAFOND_ROLES: usize = 64;

/// Case d'`ObjectIcons.blp` (8 x 2 cases de 32 px) pour un statut de donneur
/// de quete 3.3.5a (`QuestGiverStatus`). Seuls les `!` et `?` sont traces :
/// le client ne montre les autres PNJ qu'avec un pistage.
/// TSK-1130 : `TaxiNodes.dbc` (0 id, 1 carte, 2 x, 3 y, 5 nom, 22-23 montures Horde/Alliance) et `TaxiPath.dbc` (1 depart, 2 arrivee, 3 prix).
pub(crate) fn lire_les_vols(mpq: &MpqSet) -> (Vec<quest3d_lua::state::NoeudDeVol>, HashMap<(u32, u32), u32>) {
    let mut noeuds = Vec::new();
    if let Some(t) = mpq.read(r"DBFilesClient\TaxiNodes.dbc").and_then(|o| DbcTable::parse(&o).ok()) {
        for i in 0..t.record_count {
            let Some(r) = t.get_row_by_index(i) else { continue };
            noeuds.push(quest3d_lua::state::NoeudDeVol { id: r.get_u32(0), carte: r.get_u32(1), x: r.get_f32(2), y: r.get_f32(3), nom: r.get_string(5).to_string(), monture_horde: r.get_u32(22), monture_alliance: r.get_u32(23) });
        }
    }
    let mut prix = HashMap::new();
    if let Some(t) = mpq.read(r"DBFilesClient\TaxiPath.dbc").and_then(|o| DbcTable::parse(&o).ok()) {
        for i in 0..t.record_count {
            let Some(r) = t.get_row_by_index(i) else { continue };
            prix.insert((r.get_u32(1), r.get_u32(2)), r.get_u32(3));
        }
    }
    (noeuds, prix)
}

fn case_de_statut(statut: u8) -> Option<usize> {
    Some(match statut {
        8 => 9,       // disponible : ! jaune
        7 => 11,      // repetable : ! bleu
        9 | 10 => 10, // a rendre : ? jaune
        6 => 12,      // a rendre, repetable : ? bleu
        _ => return None,
    })
}

fn melanger(c: &mut [u8; 4], a: [u8; 4]) {
    let alpha = a[3] as u32;
    for k in 0..3 {
        c[k] = ((a[k] as u32 * alpha + c[k] as u32 * (255 - alpha)) / 255) as u8;
    }
}

/// Compose la carte vue du point (wx, wy), `rayon` yards autour, masquee en
/// disque. Nord en haut, la fleche tournee de `orientation` ; ou, si
/// `tourner` (`rotateMinimap`), la carte tournee et la fleche vers le haut.
#[allow(clippy::too_many_arguments)]
fn composer(
    d: &mut DonneesDeMinicarte,
    continent: &str,
    wx: f32,
    wy: f32,
    rayon: f32,
    orientation: f32,
    tourner: bool,
    marques: &[Marque],
    superposition: Option<&Superposition>,
) -> Vec<u8> {
    let mut sortie = vec![0u8; COTE * COTE * 4];
    // Colonnes de tuile vers l'est, lignes vers le sud.
    let (cx, cy) = (32.0 - wy / ADT_TILE_YD, 32.0 - wx / ADT_TILE_YD);
    let (tx0, ty0) = (cx.floor() as i32, cy.floor() as i32);
    let mut voisines: [[Option<Arc<Tuile>>; 3]; 3] = Default::default();
    for (j, ligne) in voisines.iter_mut().enumerate() {
        for (i, t) in ligne.iter_mut().enumerate() {
            *t = d.tuile(continent, tx0 + i as i32 - 1, ty0 + j as i32 - 1);
        }
    }
    let demi = COTE as f32 / 2.0;
    let yards_par_px = rayon / demi;
    let echelle = yards_par_px / ADT_TILE_YD;
    let demi_fleche = COTE_FLECHE / COTE_CADRE * demi;
    let demi_marque = COTE_MARQUE / COTE_CADRE * demi;
    let icones_roles: HashMap<RoleId, Option<Arc<Tuile>>> =
        marques.iter().filter_map(|m| m.role).map(|r| (r, d.icone_de_role(r))).collect();
    // Ecran -> monde : rotation de `carte` dans le sens trigonometrique a
    // l'ecran (y vers le bas) ; la fleche tourne du reste.
    let carte = if tourner { orientation } else { 0.0 };
    let (sin_c, cos_c) = carte.sin_cos();
    let (sin_f, cos_f) = (orientation - carte).sin_cos();
    // Monde -> ecran pour les marques.
    let marques: Vec<(f32, f32, usize, Option<RoleId>)> = marques
        .iter()
        .map(|m| {
            let (e, s) = (m.est / yards_par_px, m.sud / yards_par_px);
            (e * cos_c - s * sin_c, e * sin_c + s * cos_c, m.case, m.role)
        })
        .filter(|(x, y, _, _)| (x * x + y * y).sqrt() < demi - demi_marque / 2.0)
        .collect();
    for py in 0..COTE {
        for px in 0..COTE {
            let (dx, dy) = (px as f32 + 0.5 - demi, py as f32 + 0.5 - demi);
            let r = (dx * dx + dy * dy).sqrt();
            if r > demi {
                continue;
            }
            let (mx, my) = (dx * cos_c + dy * sin_c, -dx * sin_c + dy * cos_c);
            let (gx, gy) = (cx + mx * echelle, cy + my * echelle);
            let (i, j) = (gx.floor() as i32 - tx0 + 1, gy.floor() as i32 - ty0 + 1);
            let mut c = match voisines.get(j as usize).and_then(|l| l.get(i as usize)).and_then(|t| t.as_ref()) {
                Some(t) if (0..3).contains(&i) && (0..3).contains(&j) => t.pixel(gx.fract(), gy.fract()),
                _ => [0, 0, 0, 255],
            };
            // TSK-1140 : dans un WMO qui a sa minicarte (Dalaran), ses tuiles recouvrent le terrain.
            if let Some(w) = superposition.and_then(|s| s.pixel(mx * yards_par_px, my * yards_par_px)) {
                c = [w[0], w[1], w[2], 255];
            }
            for &(bx, by, case, role) in &marques {
                let (u, v) = ((dx - bx) / demi_marque, (dy - by) / demi_marque);
                if u.abs() >= 1.0 || v.abs() >= 1.0 {
                    continue;
                }
                match role {
                    // Role : carre de la couleur de la famille (comme dans le monde 3D), icone dedans.
                    Some(r) => {
                        let [cr, cg, cb] = r.def().famille.couleur();
                        melanger(&mut c, [cr, cg, cb, 255]);
                        if let Some(Some(icone)) = icones_roles.get(&r) {
                            if u.abs() < 0.8 && v.abs() < 0.8 {
                                melanger(&mut c, icone.pixel((u / 0.8 + 1.0) / 2.0, (v / 0.8 + 1.0) / 2.0));
                            }
                        }
                    }
                    None => {
                        if let Some(icones) = d.icones.as_ref() {
                            let (col, lig) = ((case % 8) as f32, (case / 8) as f32);
                            melanger(&mut c, icones.pixel((col + (u + 1.0) / 2.0) / 8.0, (lig + (v + 1.0) / 2.0) / 2.0));
                        }
                    }
                }
            }
            // Fleche : on echantillonne le point qui, tourne de l'orientation
            // (sens trigonometrique a l'ecran), tombe ici.
            if let Some(f) = d.fleche.as_ref() {
                let (ax, ay) = (dx * cos_f - dy * sin_f, dx * sin_f + dy * cos_f);
                if ax.abs() < demi_fleche && ay.abs() < demi_fleche {
                    melanger(&mut c, f.pixel((ax / demi_fleche + 1.0) / 2.0, (ay / demi_fleche + 1.0) / 2.0));
                }
            }
            // Bord adouci sur un pixel.
            c[3] = ((demi - r).clamp(0.0, 1.0) * 255.0) as u8;
            sortie[(py * COTE + px) * 4..][..4].copy_from_slice(&c);
        }
    }
    sortie
}

/// TSK-759 : ce qu'il faut pour tracer les PNJ et noeuds pistes.
#[derive(SystemParam)]
pub struct DonneesDePistage<'w, 's> {
    roles: Res<'w, crate::role_icons::RoleIconsOption>,
    fleches: Res<'w, crate::noeuds_recolte::FlechesRecolteOption>,
    etat_roles: Res<'w, crate::role_icons::RoleIconState>,
    gabarits: Res<'w, crate::noeuds_recolte::GabaritsObjets>,
    noms: Res<'w, crate::net_entities::NameCache>,
    competences: Res<'w, crate::skills::PlayerSkills>,
    pnj: Query<'w, 's, (&'static crate::net_entities::RemoteEntity, &'static crate::net_entities::NameplateStats, &'static Transform), Without<Avatar>>,
    objets: Query<'w, 's, (&'static crate::net_entities::RemoteEntity, &'static Transform), Without<Avatar>>,
    /// Groupes de bâtiments WMO chargés : l'aire d'une ville (Dalaran) vient de `WMOAreaTable`, pas du terrain.
    groupes_wmo: Query<'w, 's, (&'static GlobalTransform, &'static crate::wmo_loader::WmoGroupEntity)>,
}

/// Groupe WMO qui contient `point` (espace scène), le plus petit d'abord : (`WMOID`, `WMOGroupID`).
fn groupe_wmo_sous<'a>(
    point: Vec3,
    groupes: impl Iterator<Item = (&'a GlobalTransform, &'a crate::wmo_loader::WmoGroupEntity)>,
) -> Option<(u32, u32, u32)> {
    groupes
        .filter_map(|(gt, g)| {
            let local = gt.affine().inverse().transform_point3(point);
            let dedans = local.cmpge(g.bounding_box_min).all() && local.cmple(g.bounding_box_max).all();
            let t = g.bounding_box_max - g.bounding_box_min;
            dedans.then_some((t.x * t.y * t.z, g.wmo_id, g.name_set, g.wmo_group_id))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, w, n, g)| (w, n, g))
}

/// Marques de role des categories pistees, a portee, les plus proches d'abord, plafonnees.
/// `candidats` : (role, est, sud) en yards depuis le joueur.
fn marques_de_role(
    candidats: impl Iterator<Item = (RoleId, f32, f32)>,
    actifs: &std::collections::BTreeSet<String>,
    rayon: f32,
) -> Vec<Marque> {
    let mut v: Vec<Marque> = candidats
        .filter(|(r, e, s)| actifs.contains(cle_de_pistage(*r)) && e * e + s * s < rayon * rayon)
        .map(|(r, est, sud)| Marque { est, sud, case: 0, role: Some(r) })
        .collect();
    v.sort_by(|a, b| (a.est * a.est + a.sud * a.sud).total_cmp(&(b.est * b.est + b.sud * b.sud)));
    v.truncate(PLAFOND_ROLES);
    v
}

#[derive(Default)]
#[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
pub struct EtatMinicarte {
    image: Option<Handle<Image>>,
    vue: Option<(String, i32, i32, i32, i64, bool, Vec<(i32, i32, usize)>)>,
    /// TSK-912 : instant de la derniere composition, pour borner la cadence en deplacement.
    derniere_composition: Option<quest3d_plateforme::time::Instant>,
    aire: Option<u32>,
    heure: Option<(u32, u32)>,
    statuts_vus: Option<(usize, usize)>,
}

/// TSK-912 : recompositions de la minicarte par seconde au plus, en deplacement
/// (`QUEST3D_MINICARTE_HZ`, 10 par defaut).
fn cadence_minicarte_hz() -> f32 {
    static CACHE: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *CACHE.get_or_init(|| {
        quest3d_plateforme::env::var("QUEST3D_MINICARTE_HZ")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(10.0)
    })
}

/// Cote de l'image de la fleche du joueur sur la carte du monde.
const COTE_FLECHE_CARTE: usize = 64;

/// TSK-761 -- la fleche du joueur de la carte du monde, tournee a son orientation. Le client la
/// dessine comme un modele 3D ; ici, `MinimapArrow.blp` est echantillonnee tournee dans une
/// image que le widget `MinimapCarteFleche` affiche (meme canal que la minicarte).
pub fn fleche_de_carte_system(
    registry: Option<Res<UiFamilyRegistry>>,
    donnees: Option<Res<DonneesDeMinicarte>>,
    avatar_q: Query<&Transform, With<Avatar>>,
    mut images: ResMut<Assets<Image>>,
    mut targets: ResMut<GuiModelTargets>,
    mut gui_state: ResMut<GuiState>,
    mut derniere: Local<Option<(i32, Handle<Image>)>>,
) {
    if !registry.is_some_and(|r| r.is_lua(UiFamily::WorldMap)) {
        return;
    }
    let (Some(donnees), Ok(avatar)) = (donnees, avatar_q.single()) else { return };
    let Some(fleche) = donnees.fleche.as_ref() else { return };
    let orientation = (avatar.rotation.to_euler(EulerRot::YXZ).0 - M2_YAW_OFF).rem_euclid(std::f32::consts::TAU);
    let degres = (orientation.to_degrees() / 2.0) as i32;
    if derniere.as_ref().is_some_and(|(d, _)| *d == degres) {
        return;
    }
    let (sin, cos) = orientation.sin_cos();
    let demi = COTE_FLECHE_CARTE as f32 / 2.0;
    let mut rgba = vec![0u8; COTE_FLECHE_CARTE * COTE_FLECHE_CARTE * 4];
    for py in 0..COTE_FLECHE_CARTE {
        for px in 0..COTE_FLECHE_CARTE {
            let (dx, dy) = (px as f32 + 0.5 - demi, py as f32 + 0.5 - demi);
            // Meme sens que la minicarte : on cherche le point qui, tourne, tombe ici.
            let (ax, ay) = (dx * cos - dy * sin, dx * sin + dy * cos);
            if ax.abs() < demi && ay.abs() < demi {
                let c = fleche.pixel((ax / demi + 1.0) / 2.0, (ay / demi + 1.0) / 2.0);
                rgba[(py * COTE_FLECHE_CARTE + px) * 4..][..4].copy_from_slice(&c);
            }
        }
    }
    let premiere_fois = derniere.is_none();
    let handle = match derniere.take() {
        Some((_, h)) => h,
        None => {
            let taille = Extent3d { width: COTE_FLECHE_CARTE as u32, height: COTE_FLECHE_CARTE as u32, depth_or_array_layers: 1 };
            images.add(Image::new_fill(taille, TextureDimension::D2, &[0, 0, 0, 0], TextureFormat::Rgba8UnormSrgb, RenderAssetUsages::default()))
        }
    };
    if let Some(mut image) = images.get_mut(&handle) {
        image.data = Some(rgba);
    }
    if premiere_fois || targets.0.get("MinimapCarteFleche") != Some(&handle) {
        targets.0.insert("MinimapCarteFleche".to_string(), handle.clone());
        gui_state.dirty = true;
    }
    *derniere = Some((degres, handle));
}

/// TSK-761 -- `GetCursorPosition` : le curseur reel de la fenetre, en unites d'interface.
pub fn curseur_lua_system(
    windows: Query<&Window>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    moitie: crate::souris_du_joueur_1::MoitieDuJoueur1,
) {
    let (Ok(window), Some(runtime)) = (windows.single(), lua_runtime) else { return };
    // TSK-991 : en ecran partage, rapporte a la moitie du joueur 1 (rien depuis la moitie droite).
    let Some(p) = crate::souris_du_joueur_1::point_d_interface(window, &moitie) else { return };
    let Ok(engine) = runtime.0.read() else { return };
    engine.state.write().curseur = (p.x, p.y);
}

#[allow(clippy::too_many_arguments)] // TSK-1417 : systeme Bevy, un parametre par ressource ou requete
pub fn minicarte_lua_system(
    registry: Option<Res<UiFamilyRegistry>>,
    donnees: Option<ResMut<DonneesDeMinicarte>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    status: Res<crate::net_movement::WorldStatusRes>,
    origin: Res<crate::tiles::WorldOrigin>,
    avatar_q: Query<&Transform, With<Avatar>>,
    entites_q: Query<(&crate::net_entities::RemoteEntity, &Transform), Without<Avatar>>,
    statuts: Res<crate::net_entities::QuestgiverStatuses>,
    game_time: Option<Res<crate::sky::GameTimeState>>,
    windows: Query<&Window>,
    mut images: ResMut<Assets<Image>>,
    mut targets: ResMut<GuiModelTargets>,
    mut gui_state: ResMut<GuiState>,
    mut etat: Local<EtatMinicarte>,
    pistage: DonneesDePistage,
    stats: Res<crate::net_entities::PlayerStats>,
) {
    // TSK-1129 (vu en passant) : les noms d'aires servent aux messages de decouverte, qui peuvent
    // arriver avant que le monde soit pret (connexion en vol : « Discovered: 442 ») ; ils sont poses
    // des que la table et le moteur existent, sans attendre la minicarte.
    if let (Some(d), Some(r)) = (donnees.as_ref(), lua_runtime.as_ref()) {
        if let Ok(e) = r.0.read() {
            if e.state.read().noms_des_aires.is_empty() {
                e.state.write().noms_des_aires = d.zones.iter().map(|(&aire, z)| (aire, z.nom.clone())).collect();
            }
        }
    }
    if !registry.is_some_and(|r| r.is_lua(UiFamily::Minimap)) {
        return;
    }
    let _chrono = crate::profil_systemes::Chrono::demarrer("minicarte_lua_system");
    let (Some(mut donnees), Some(runtime)) = (donnees, lua_runtime) else { return };
    let Ok(engine) = runtime.0.read() else { return };
    let crate::net_movement::WorldStatus::InWorld { map_id, .. } = status.0 else { return };
    // TSK-1359 : une carte d'instance a tuiles (Gilneas, carte 654) a son propre dossier, comme pour le terrain
    // (TSK-1353) ; sans lui la minicarte restait vide.
    let Some(continent) =
        crate::net_movement::continent_dir_for_map_id(map_id).or_else(|| crate::net_movement::dossier_d_instance_a_tuiles(&donnees.mpq, map_id))
    else {
        return;
    };
    let Ok(avatar) = avatar_q.single() else { return };
    let (wx, wy) = to_world(avatar.translation.x, avatar.translation.z, origin.x, origin.y);
    let orientation = (avatar.rotation.to_euler(EulerRot::YXZ).0 - M2_YAW_OFF).rem_euclid(std::f32::consts::TAU);
    let zoom = engine
        .lua
        .globals()
        .get::<quest3d_lua::mlua::Table>("Minimap")
        .and_then(|m| m.get::<i64>("__zoom"))
        .unwrap_or(0)
        .clamp(0, 5) as usize;
    let mut a_reexporter = false;

    {
        let mut st = engine.state.write();
        if st.pistage.types.is_empty() {
            st.pistage.types = PISTAGES
                .iter()
                .map(|p| quest3d_lua::state::TypePistage {
                    cle: p.cle.to_string(),
                    nom: p.nom.to_string(),
                    nom_global: p.nom_global.map(str::to_string),
                    texture: p.texture.to_string(),
                })
                .collect();
        }
        st.orientation_joueur = orientation;
        st.position_joueur_monde = Some((wx, wy));
        st.map_id_joueur = map_id;
        if st.cartes.is_empty() {
            st.cartes = donnees.cartes_du_monde();
            st.overlays = donnees.overlays_du_monde();
            (st.noeuds_de_vol, st.prix_des_trajets) = lire_les_vols(&donnees.mpq);
        }
        st.zones_explorees = stats.zones_explorees.clone();
    }

    let tourner = engine
        .lua
        .load(r#"return GetCVar("rotateMinimap") == "1""#)
        .eval::<bool>()
        .unwrap_or(false);
    // Donneurs de quete a portee : un yard de scene vaut un yard de jeu.
    let rayon = DIAMETRES_YD[zoom] / 2.0;
    let marques: Vec<Marque> = entites_q
        .iter()
        .filter_map(|(e, t)| {
            let case = case_de_statut(*statuts.0.get(&e.guid)?)?;
            let (est, sud) = (t.translation.x - avatar.translation.x, t.translation.z - avatar.translation.z);
            (est * est + sud * sud < rayon * rayon).then_some(Marque { est, sud, case, role: None })
        })
        .collect();
    let mut marques = marques;
    // TSK-759 : PNJ et noeuds des categories pistees. La CVar `quest3dNpcRoleIcons` coupe les
    // PNJ, `quest3dGatherArrows` les noeuds, comme dans le monde 3D.
    let actifs = engine.state.read().pistage.actifs.clone();
    if !actifs.is_empty() {
        let decale = |t: &Transform| (t.translation.x - avatar.translation.x, t.translation.z - avatar.translation.z);
        if pistage.roles.0 {
            let candidats = pistage.pnj.iter().filter_map(|(r, stats, t)| {
                let res = match r.name_key {
                    Some(crate::net_entities::NameKey::Creature(e)) => pistage.etat_roles.par_entree.get(&e).copied(),
                    _ => None,
                };
                let role = decoder_role(stats.npc_flags?, res)?;
                let (est, sud) = decale(t);
                Some((role, est, sud))
            });
            marques.extend(marques_de_role(candidats, &actifs, rayon));
        }
        if pistage.fleches.0 {
            let candidats = pistage.objets.iter().filter_map(|(r, t)| {
                let entry = pistage.noms.gameobject_guid_to_entry.get(&r.guid)?;
                let exigence = pistage.gabarits.exigence(*entry)?;
                if crate::noeuds_recolte::evaluer(exigence, &pistage.competences.skills) == crate::noeuds_recolte::Etat::SansMetier {
                    return None;
                }
                let (est, sud) = decale(t);
                Some((crate::noeuds_recolte::role_du_noeud(exigence), est, sud))
            });
            marques.extend(marques_de_role(candidats, &actifs, rayon));
        }
    }

    // Menu de pistage : le Lua change l'etat, l'hote previent le client (icone du bouton).
    if std::mem::take(&mut engine.state.write().pistage.modifie) {
        let _ = engine.fire_event("MINIMAP_UPDATE_TRACKING", &[]);
        let _ = engine.lua.load("if MiniMapTracking_Update then MiniMapTracking_Update() end").exec();
        a_reexporter = true;
    }

    if etat.statuts_vus != Some((marques.len(), statuts.0.len())) {
        etat.statuts_vus = Some((marques.len(), statuts.0.len()));
        let mut connus: Vec<u8> = statuts.0.values().copied().collect();
        connus.sort_unstable();
        debug!("[minicarte] {} donneur(s) de quete marque(s) ; statuts connus : {connus:?}", marques.len());
    }

    // Carte : recomposee au demi-yard, aux 2 degres, au zoom ou aux
    // marques pres.
    let signature = marques.iter().map(|m| (m.est as i32, m.sud as i32, m.cle())).collect();
    let vue = (continent.to_string(), (wx * 2.0) as i32, (wy * 2.0) as i32, (orientation.to_degrees() / 2.0) as i32, zoom as i64, tourner, signature);
    // TSK-912 : en deplacement, le demi-yard est franchi presque a chaque trame ; la carte n'est
    // recomposee qu'a `cadence_minicarte_hz`, sauf changement de continent, de zoom ou de rotation.
    let structurel = etat.vue.as_ref().is_none_or(|v| v.0 != vue.0 || v.4 != vue.4 || v.5 != vue.5);
    let intervalle = quest3d_plateforme::time::Duration::from_secs_f32(1.0 / cadence_minicarte_hz());
    let cadence_ok = etat.derniere_composition.is_none_or(|t| t.elapsed() >= intervalle);
    if etat.vue.as_ref() != Some(&vue) && (structurel || cadence_ok) {
        etat.vue = Some(vue);
        etat.derniere_composition = Some(quest3d_plateforme::time::Instant::now());
        let superposition = {
            let _c = crate::profil_systemes::Chrono::demarrer("minicarte:superposition");
            donnees.superposition(avatar.translation, rayon, pistage.groupes_wmo.iter())
        };
        let _c = crate::profil_systemes::Chrono::demarrer("minicarte:composer");
        let rgba = composer(&mut donnees, continent, wx, wy, rayon, orientation, tourner, &marques, superposition.as_ref());
        drop(_c);
        let handle = etat.image.get_or_insert_with(|| {
            let taille = Extent3d { width: COTE as u32, height: COTE as u32, depth_or_array_layers: 1 };
            images.add(Image::new_fill(taille, TextureDimension::D2, &[0, 0, 0, 0], TextureFormat::Rgba8UnormSrgb, RenderAssetUsages::default()))
        });
        if let Some(mut image) = images.get_mut(&*handle) {
            image.data = Some(rgba);
        }
        if targets.0.get("Minimap") != Some(handle) {
            targets.0.insert("Minimap".to_string(), handle.clone());
            gui_state.dirty = true;
        }
    }

    // Zone : evenements du client au changement d'aire.
    // Un bâtiment WMO sous le joueur (Dalaran) l'emporte sur l'aire du terrain.
    let aire_wmo = groupe_wmo_sous(avatar.translation, pistage.groupes_wmo.iter())
        .and_then(|(w, n, g)| donnees.aire_du_batiment(w, n, g));
    let aire = aire_wmo.or_else(|| donnees.aire(continent, wx, wy));
    if aire != etat.aire {
        etat.aire = aire;
        let nouvelle = aire.map(|a| donnees.zone_lua(a)).unwrap_or_default();
        let ancienne = std::mem::replace(&mut engine.state.write().zone_courante, nouvelle.clone());
        info!("[minicarte] zone : {} / {}", nouvelle.zone, nouvelle.sous_zone);
        if ancienne.zone != nouvelle.zone {
            let _ = engine.fire_event("ZONE_CHANGED_NEW_AREA", &[]);
        } else if ancienne.sous_zone != nouvelle.sous_zone {
            let _ = engine.fire_event("ZONE_CHANGED", &[]);
        }
        let _ = engine.fire_event("MINIMAP_ZONE_CHANGED", &[]);
        a_reexporter = true;
    }

    // Heure : `TimeManagerClockButton` et `GameTimeFrame` se relisent a la
    // minute.
    if let Some(t) = game_time {
        let s = t.time_of_day_secs as u32;
        let heure = (s / 3600 % 24, s / 60 % 60);
        if etat.heure != Some(heure) {
            etat.heure = Some(heure);
            engine.state.write().heure_de_jeu = heure;
            let _ = engine.lua.load("if TimeManagerClockButton_Update then TimeManagerClockButton_Update() end if GameTimeFrame then GameTimeFrame_Update(GameTimeFrame) end").exec();
            a_reexporter = true;
        }
    }

    if a_reexporter {
        if let Ok(window) = windows.single() {
            let screen = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());
            let racines = UiFamily::Minimap.root_frames();
            let sub = crate::gui_host::build_widget_arena_from_lua(&engine.lua, &racines);
            crate::gui_host::merge_lua_sub_arena_into_gui_state(&mut gui_state, sub, &racines, screen);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn groupe(wmo_id: u32, id: u32, min: [f32; 3], max: [f32; 3]) -> crate::wmo_loader::WmoGroupEntity {
        crate::wmo_loader::WmoGroupEntity {
            group_index: 0,
            name: String::new(),
            is_indoor: false,
            is_outdoor: false,
            bounding_box_min: Vec3::from_array(min),
            bounding_box_max: Vec3::from_array(max),
            wmo_id,
            wmo_group_id: id,
            name_set: 0,
            modele: String::new(),
        }
    }

    #[test]
    fn tsk1140_cle_de_tuile_wmo() {
        assert_eq!(cle_de_tuile_wmo(r"wmo\northrend\dalaran\nd_dalaran_091_02_05"), Some((r"wmo\northrend\dalaran\nd_dalaran", 91, 2, 5)));
        assert_eq!(cle_de_tuile_wmo(r"wmo\pvp\buildings\dalaran\dalaran_sewer_arena_000_01_00"), Some((r"wmo\pvp\buildings\dalaran\dalaran_sewer_arena", 0, 1, 0)));
        assert_eq!(cle_de_tuile_wmo(r"northrend\map30_21"), None, "tuile de terrain");
    }

    /// Une tuile de 2x2 pixels : (0,0) rouge, (1,0) vert, (0,1) bleu, (1,1) transparent.
    fn tuile_test() -> Arc<Tuile> {
        let rgba = vec![255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 0, 0, 0, 0];
        Arc::new(Tuile { rgba, l: 2, h: 2 })
    }

    /// TSK-1140 : bloc (a, b) de 256 px (128 unites) depuis le coin du groupe, colonne vers +X local,
    /// haut de l'image vers +Y local ; un pixel transparent laisse voir le groupe du dessous, le groupe
    /// le plus haut l'emporte. Scene -> local : X = est, Y = -sud (nord), Z = haut.
    #[test]
    fn tsk1140_superposition_place_les_blocs_comme_wow_export() {
        let inverse = bevy::math::Affine3A::from_mat3(Mat3::from_cols(Vec3::X, Vec3::Z, -Vec3::Y));
        let blanc = Arc::new(Tuile { rgba: vec![0, 0, 0, 0, 0, 0, 0, 0, 255, 255, 255, 255, 0, 0, 0, 0], l: 2, h: 2 });
        let groupe = |t: Arc<Tuile>| GroupeDeMinicarte::nouveau(Vec2::ZERO, HashMap::from([((0, 0), t)]));
        let seul = Superposition { inverse, avatar: Vec3::ZERO, groupes: vec![groupe(tuile_test())] };
        // (est, sud) = (x local, -y local).
        assert_eq!(seul.pixel(32.0, -96.0), Some([255, 0, 0, 255]), "haut gauche");
        assert_eq!(seul.pixel(96.0, -96.0), Some([0, 255, 0, 255]), "haut droite");
        assert_eq!(seul.pixel(32.0, -32.0), Some([0, 0, 255, 255]), "bas gauche");
        assert_eq!(seul.pixel(96.0, -32.0), None, "transparent");
        assert_eq!(seul.pixel(200.0, -32.0), None, "bloc (1, 0) absent");
        assert_eq!(seul.pixel(-5.0, -32.0), None, "avant le coin du groupe");
        let deux = Superposition { inverse, avatar: Vec3::ZERO, groupes: vec![groupe(tuile_test()), groupe(blanc)] };
        assert_eq!(deux.pixel(32.0, -32.0), Some([255, 255, 255, 255]), "le groupe du dessus l'emporte");
        assert_eq!(deux.pixel(96.0, -96.0), Some([0, 255, 0, 255]), "transparent au-dessus : celui du dessous");
    }

    /// TSK-840 : le plus petit groupe contenant le point gagne ; hors de toute boîte, aucun bâtiment.
    #[test]
    fn le_plus_petit_groupe_wmo_sous_le_joueur_est_retenu() {
        let decale = GlobalTransform::from(Transform::from_xyz(100.0, 0.0, 0.0));
        let grand = groupe(5164, 1, [-50.0, -50.0, -50.0], [50.0, 50.0, 50.0]);
        let petit = groupe(5164, 2, [-5.0, -5.0, -5.0], [5.0, 5.0, 5.0]);
        let groupes = [(&decale, &grand), (&decale, &petit)];
        assert_eq!(groupe_wmo_sous(Vec3::new(102.0, 1.0, 0.0), groupes.iter().copied()), Some((5164, 0, 2)));
        assert_eq!(groupe_wmo_sous(Vec3::new(130.0, 1.0, 0.0), groupes.iter().copied()), Some((5164, 0, 1)));
        assert_eq!(groupe_wmo_sous(Vec3::new(0.0, 1.0, 0.0), groupes.iter().copied()), None);
    }

    /// Auberdine et Nighthaven partagent le WMO 1172 ; seul le `nameSet` 1 (Nighthaven) a sa ligne
    /// dans `WMOAreaTable` : ailleurs, l'aire du terrain.
    #[test]
    fn l_aire_d_un_batiment_depend_de_son_jeu_de_noms() {
        let Some(d) = donnees_du_client() else { return };
        assert_eq!(d.aire_du_batiment(1172, 1, 500), Some(2361), "Nighthaven");
        assert_eq!(d.aire_du_batiment(1172, 1, 12345), Some(2361), "groupe sans ligne : celle du WMO entier");
        assert_eq!(d.aire_du_batiment(1172, 0, 500), None, "Auberdine : l'aire du terrain");
    }

    #[cfg(feature = "cata")]
    /// TSK-1260 : client Cata 4.4 seul (sans md5translate), la tuile de minicarte d'Elwynn (Abbaye de
    /// Northshire, ADT 32_48) se lit par le `MAID` ; controle : image non vide, plus proche de la tuile 3.3.5
    /// de meme cle que de ses voisines (ordre x/y).
    #[test]
    fn tsk1260_la_minicarte_cata_vient_du_maid() {
        let Some(casc) = quest3d_donnees_cata::client_cata_de_test() else { return };
        let mpq = Arc::new(quest3d_donnees_cata::ouvrir(std::path::Path::new(&casc)).expect("CASC"));
        assert!(mpq.read(r"Textures\Minimap\md5translate.trs").is_none(), "4.4 : pas de md5translate");
        let mut d = DonneesDeMinicarte::load(mpq.clone());
        assert_eq!(mpq.fdid_de_minicarte("Azeroth", 32, 48), Some(204493));
        let t = d.tuile("Azeroth", 32, 48).expect("tuile de minicarte d'Elwynn");
        let nuls = (0..16).flat_map(|i| (0..16).map(move |j| (i, j))).filter(|&(i, j)| t.pixel(i as f32 / 16.0, j as f32 / 16.0)[..3] == [0, 0, 0]).count();
        println!("tuile 32_48 : {nuls}/256 echantillons noirs");
        assert!(nuls < 64, "tuile presque noire");
        assert!(d.tuile("Azeroth", 63, 63).is_none(), "hors carte");
        // Ordre (x, y) : la tuile 4.4 ressemble a la tuile 3.3.5 de meme cle plus qu'a celle des axes inverses.
        if let Ok(data) = std::env::var("QUEST3D_MPQ_CLIENT") {
            let mut w = DonneesDeMinicarte::load(Arc::new(MpqSet::open(&data, &[] as &[&str]).unwrap()));
            let ecart = |a: &Tuile, b: &Tuile| -> f32 {
                (0..32).flat_map(|i| (0..32).map(move |j| (i as f32 / 32.0, j as f32 / 32.0))).map(|(u, v)| (0..3).map(|k| (a.pixel(u, v)[k] as f32 - b.pixel(u, v)[k] as f32).abs()).sum::<f32>()).sum()
            };
            // 48_32 (axes inverses) est de l'ocean sans tuile : le temoin est une voisine reelle.
            let meme = ecart(&t, &w.tuile("Azeroth", 32, 48).expect("3.3.5 32_48"));
            let voisines: Vec<f32> = [(31, 48), (33, 48), (32, 47), (32, 49)].into_iter().filter_map(|(x, y)| w.tuile("Azeroth", x, y)).map(|v| ecart(&t, &v)).collect();
            println!("ecart a la tuile 3.3.5 32_48 : {meme:.0} ; aux voisines : {voisines:.0?}");
            assert!(!voisines.is_empty() && voisines.iter().all(|&v| meme < v));
        }
    }

    fn donnees_du_client() -> Option<DonneesDeMinicarte> {
        let dir = crate::world_source::resolve_mpq_client_dir()?;
        let sans: [std::path::PathBuf; 0] = [];
        Some(DonneesDeMinicarte::load(Arc::new(MpqSet::open(&dir, &sans).ok()?)))
    }

    /// TSK-1140 : Dalaran (client reel) : 71 numeros de groupe ont des tuiles ; dans le groupe qui en a
    /// le plus, la minicarte du WMO couvre une bonne part de la vue autour du joueur.
    #[test]
    fn tsk1140_dalaran_a_sa_minicarte_dans_le_client() {
        let Some(mut d) = donnees_du_client() else { return };
        let base = r"wmo\northrend\dalaran\nd_dalaran";
        assert_eq!(d.tuiles_wmo.get(base).map(|g| g.len()), Some(71), "groupes avec tuiles");
        let racine = d.mpq.read(r"World\wmo\Northrend\Dalaran\ND_Dalaran.wmo").and_then(|o| quest3d_formats::wmo::WmoRoot::parse(&o).ok()).expect("racine");
        let gt = GlobalTransform::from(Transform::from_rotation(crate::coords::zup_rotation()));
        let groupes: Vec<(GlobalTransform, crate::wmo_loader::WmoGroupEntity)> = racine
            .group_infos
            .iter()
            .enumerate()
            .map(|(i, g)| {
                let mut e = groupe(0, 0, g.bounding_box_min, g.bounding_box_max);
                e.group_index = i;
                e.modele = r"World\wmo\Northrend\Dalaran\ND_Dalaran.wmo".into();
                (gt, e)
            })
            .collect();
        // Le groupe valide qui a le plus de tuiles (le « 091 » de md5translate n'a pas de groupe : 91 groupes, 0 a 90,
        // comme wow.export qui l'ecarte).
        let (n, _) = d.tuiles_wmo[base].iter().filter(|(g, _)| **g < racine.group_infos.len()).max_by_key(|(_, t)| t.len()).map(|(g, t)| (*g, t.len())).unwrap();
        let g = &racine.group_infos[n];
        let centre = (Vec3::from_array(g.bounding_box_min) + Vec3::from_array(g.bounding_box_max)) / 2.0;
        let joueur = gt.transform_point(Vec3::new(centre.x, centre.y, g.bounding_box_min[2] + 1.0));
        let s = d.superposition(joueur, 100.0, groupes.iter().map(|(gt, g)| (gt, g))).expect("superposition dans Dalaran");
        let mut couverts = 0;
        for i in -10..=10 {
            for j in -10..=10 {
                couverts += usize::from(s.pixel(i as f32 * 10.0, j as f32 * 10.0).is_some());
            }
        }
        assert!(couverts > 441 / 10, "{couverts} points sur 441 couverts par la minicarte du WMO");
        if let Ok(png) = quest3d_plateforme::env::var("QUEST3D_TSK1140_PNG") {
            let rgba = composer(&mut d, "Northrend", 0.0, 0.0, 100.0, 0.0, false, &[], Some(&s));
            image::RgbaImage::from_raw(COTE as u32, COTE as u32, rgba).unwrap().save(png).unwrap();
        }
        // Hors de toute boite : rien.
        assert!(d.superposition(joueur + Vec3::new(5000.0, 0.0, 0.0), 100.0, groupes.iter().map(|(gt, g)| (gt, g))).is_none());
    }

    /// Comte-du-Nord (QATEST au login) : la tuile existe, la zone et la
    /// sous-zone sont celles du client, et la carte composee n'est pas vide.
    #[test]
    fn la_vallee_de_northshire_se_lit_dans_le_client() {
        let Some(mut d) = donnees_du_client() else { return };
        let (wx, wy) = (-8950.0, -132.5);
        let aire = d.aire("Azeroth", wx, wy).expect("aire lue dans l'ADT");
        let z = d.zone_lua(aire);
        assert_eq!((z.zone.as_str(), z.sous_zone.as_str(), z.masque_faction), ("Elwynn Forest", "Northshire Valley", 2));
        let rgba = composer(&mut d, "Azeroth", wx, wy, 200.0, 0.0, false, &[], None);
        let centre = (COTE / 2 * COTE + COTE / 4) * 4;
        assert_eq!(rgba[centre + 3], 255, "disque opaque");
        assert!(rgba[centre..centre + 3] != [0, 0, 0], "tuile de terrain lue");
        assert_eq!(rgba[3], 0, "coin hors du disque");
    }

    /// Un `!` 100 yards au nord : au-dessus du joueur carte fixe ; a droite
    /// quand la carte tourne et que le joueur regarde a l'ouest.
    #[test]
    fn le_glyphe_d_un_donneur_suit_la_carte() {
        let Some(mut d) = donnees_du_client() else { return };
        let (wx, wy) = (-8950.0, -132.5);
        let marque = [Marque { est: 0.0, sud: -100.0, case: case_de_statut(8).unwrap(), role: None }];
        let px = |rgba: &[u8], x: usize, y: usize| rgba[(y * COTE + x) * 4..][..3].to_vec();
        let (c, r) = (COTE / 2, COTE / 2 * 100 / 200);
        let sans = composer(&mut d, "Azeroth", wx, wy, 200.0, 0.0, false, &[], None);
        let avec = composer(&mut d, "Azeroth", wx, wy, 200.0, 0.0, false, &marque, None);
        assert_ne!(px(&sans, c, c - r), px(&avec, c, c - r), "nord fixe : glyphe au-dessus");
        let ouest = std::f32::consts::FRAC_PI_2;
        let sans = composer(&mut d, "Azeroth", wx, wy, 200.0, ouest, true, &[], None);
        let avec = composer(&mut d, "Azeroth", wx, wy, 200.0, ouest, true, &marque, None);
        assert_ne!(px(&sans, c + r, c), px(&avec, c + r, c), "carte tournee vers l'ouest : nord a droite");
        assert_eq!(px(&sans, c, c - r), px(&avec, c, c - r), "et plus au-dessus");
    }

    /// TSK-759 C03/C04 : seules les categories pistees sont tracees, a portee, les plus proches
    /// d'abord, plafonnees ; l'icone et la couleur sont celles de la table de TSK-758.
    #[test]
    fn les_marques_de_role_suivent_le_pistage() {
        use std::collections::BTreeSet;
        let tous = || {
            vec![
                (RoleId::Banquier, 10.0, 0.0),
                (RoleId::MarchandGeneral, 5.0, 0.0),
                (RoleId::ClasseMage, 0.0, 20.0),
                (RoleId::MetierMinage, 500.0, 0.0), // hors portee
                (RoleId::NoeudHerbes, 0.0, 3.0),
            ]
            .into_iter()
        };
        let aucun = BTreeSet::new();
        assert!(marques_de_role(tous(), &aucun, 100.0).is_empty(), "rien de pisté : rien de trace");
        let actifs: BTreeSet<String> = ["marchands", "classe", "metier", "herbes"].map(String::from).into();
        let m = marques_de_role(tous(), &actifs, 100.0);
        let roles: Vec<_> = m.iter().map(|x| x.role.unwrap()).collect();
        assert_eq!(roles, [RoleId::NoeudHerbes, RoleId::MarchandGeneral, RoleId::ClasseMage], "tri par proximite, banquier non pisté, minerai hors portee");
        // meme couleur que le monde 3D
        assert_eq!(roles[2].def().famille.couleur(), crate::role_icons::Famille::Classe.couleur());
        // plafond
        let beaucoup = (0..200).map(|i| (RoleId::MarchandGeneral, i as f32 * 0.1, 0.0));
        assert_eq!(marques_de_role(beaucoup, &actifs, 100.0).len(), PLAFOND_ROLES);
    }

    /// Une marque de role se voit sur la carte (meme famille de couleur, bord de carte clampe
    /// par le filtre de portee) et la carte tournee la deplace comme un `!`.
    #[test]
    fn une_marque_de_role_se_dessine_et_suit_la_carte() {
        let Some(mut d) = donnees_du_client() else { return };
        let (wx, wy) = (-8950.0, -132.5);
        let marque = [Marque { est: 0.0, sud: -100.0, case: 0, role: Some(RoleId::ClasseMage) }];
        let px = |rgba: &[u8], x: usize, y: usize| rgba[(y * COTE + x) * 4..][..3].to_vec();
        let (c, r) = (COTE / 2, COTE / 2 * 100 / 200);
        let sans = composer(&mut d, "Azeroth", wx, wy, 200.0, 0.0, false, &[], None);
        let avec = composer(&mut d, "Azeroth", wx, wy, 200.0, 0.0, false, &marque, None);
        // Pixel du liseré (au-delà de 0,8 du demi-côté de la marque), hors de l'icone.
        let bord = (c, c - r - 13);
        let [cr, cg, cb] = RoleId::ClasseMage.def().famille.couleur();
        assert_eq!(px(&avec, bord.0, bord.1), vec![cr, cg, cb], "carre bleu de la famille Classe");
        assert_ne!(px(&sans, bord.0, bord.1), px(&avec, bord.0, bord.1));
        let ouest = std::f32::consts::FRAC_PI_2;
        let tournee = composer(&mut d, "Azeroth", wx, wy, 200.0, ouest, true, &marque, None);
        let sans_t = composer(&mut d, "Azeroth", wx, wy, 200.0, ouest, true, &[], None);
        assert_ne!(px(&tournee, c + r, c), px(&sans_t, c + r, c), "carte tournee : la marque passe a droite");
    }
}
