//! TSK-683 -- API de la Carte du Monde (`WorldMapFrame`).
//!
//! Expose l'ensemble des fonctions globales WoW 3.3.5a nécessaires au bon
//! fonctionnement de la carte du monde en plein écran et en mode fenêtré réduit.

use std::sync::Arc;
use parking_lot::RwLock;
use mlua::prelude::*;
use crate::state::LuaGameState;

pub static CONTINENTS: [&str; 4] = [
    "Kalimdor",
    "Eastern Kingdoms",
    "Outland",
    "Northrend",
];

pub static ZONES_KALIMDOR: [(&str, &str, u32); 24] = [
    ("Ashenvale", "Ashenvale", 331),
    ("Azshara", "Azshara", 16),
    ("Darkshore", "Darkshore", 148),
    ("Darnassus", "Darnassus", 1657),
    ("Desolace", "Desolace", 405),
    ("Durotar", "Durotar", 14),
    ("Dustwallow Marsh", "Dustwallow", 15),
    ("Felwood", "Felwood", 361),
    ("Feralas", "Feralas", 357),
    ("Moonglade", "Moonglade", 493),
    ("Mulgore", "Mulgore", 215),
    ("Orgrimmar", "Orgrimmar", 1637),
    ("Silithus", "Silithus", 1377),
    ("Stonetalon Mountains", "StonetalonMountains", 406),
    ("Tanaris", "Tanaris", 440),
    ("Teldrassil", "Teldrassil", 141),
    ("The Barrens", "Barrens", 17),
    ("Thousand Needles", "ThousandNeedles", 400),
    ("Thunder Bluff", "ThunderBluff", 1638),
    ("Un'Goro Crater", "UngoroCrater", 490),
    ("Winterspring", "Winterspring", 618),
    ("Bloodmyst Isle", "BloodmystIsle", 3525),
    ("Azuremyst Isle", "AzuremystIsle", 3524),
    ("The Exodar", "TheExodar", 3557),
];

pub static ZONES_EASTERN_KINGDOMS: [(&str, &str, u32); 28] = [
    ("Alterac Mountains", "Alterac", 36),
    ("Arathi Highlands", "Arathi", 45),
    ("Badlands", "Badlands", 3),
    ("Blasted Lands", "BlastedLands", 4),
    ("Burning Steppes", "BurningSteppes", 46),
    ("Deadwind Pass", "DeadwindPass", 41),
    ("Dun Morogh", "DunMorogh", 1),
    ("Duskwood", "Duskwood", 10),
    ("Eastern Plaguelands", "EasternPlaguelands", 139),
    ("Elwynn Forest", "Elwynn", 12),
    ("Hillsbrad Foothills", "HillsbradFoothills", 267),
    ("Ironforge", "Ironforge", 1537),
    ("Loch Modan", "LochModan", 38),
    ("Redridge Mountains", "Redridge", 44),
    ("Searing Gorge", "SearingGorge", 51),
    ("Silverpine Forest", "Silverpine", 130),
    ("Stormwind City", "Stormwind", 1519),
    ("Stranglethorn Vale", "Stranglethorn", 33),
    ("Swamp of Sorrows", "SwampOfSorrows", 8),
    ("The Hinterlands", "Hinterlands", 47),
    ("Tirisfal Glades", "Tirisfal", 85),
    ("Undercity", "Undercity", 1497),
    ("Western Plaguelands", "WesternPlaguelands", 28),
    ("Westfall", "Westfall", 40),
    ("Wetlands", "Wetlands", 11),
    ("Ghostlands", "Ghostlands", 3433),
    ("Eversong Woods", "EversongWoods", 3430),
    ("Silvermoon City", "SilvermoonCity", 3487),
];

pub static ZONES_OUTLAND: [(&str, &str, u32); 8] = [
    ("Blade's Edge Mountains", "BladesEdgeMountains", 3522),
    ("Hellfire Peninsula", "Hellfire", 3483),
    ("Nagrand", "Nagrand", 3518),
    ("Netherstorm", "Netherstorm", 3523),
    ("Shadowmoon Valley", "ShadowmoonValley", 3520),
    ("Shattrath City", "ShattrathCity", 3703),
    ("Terokkar Forest", "TerokkarForest", 3519),
    ("Zangarmarsh", "Zangarmarsh", 3521),
];

pub static ZONES_NORTHREND: [(&str, &str, u32); 12] = [
    ("Borean Tundra", "BoreanTundra", 3537),
    ("Crystalsong Forest", "CrystalsongForest", 2817),
    ("Dalaran", "Dalaran", 4395),
    ("Dragonblight", "Dragonblight", 65),
    ("Grizzly Hills", "GrizzlyHills", 394),
    ("Howling Fjord", "HowlingFjord", 495),
    ("Hrothgar's Landing", "HrothgarsLanding", 4742),
    ("Icecrown", "IcecrownGlacier", 210),
    ("Sholazar Basin", "SholazarBasin", 3711),
    ("The Storm Peaks", "StormPeaks", 67),
    ("Wintergrasp", "LakeWintergrasp", 4197),
    ("Zul'Drak", "ZulDrak", 66),
];

fn get_zones_for_continent(c: u32) -> &'static [(&'static str, &'static str, u32)] {
    match c {
        1 => &ZONES_KALIMDOR,
        2 => &ZONES_EASTERN_KINGDOMS,
        3 => &ZONES_OUTLAND,
        4 => &ZONES_NORTHREND,
        _ => &[],
    }
}

/// `Map.dbc` de chaque continent, dans l'ordre de `GetMapContinents()`.
const CARTES_DES_CONTINENTS: [u32; 4] = [1, 0, 530, 571];

fn continent_de_la_carte(map_id: u32) -> Option<u32> {
    CARTES_DES_CONTINENTS.iter().position(|m| *m == map_id).map(|i| i as u32 + 1)
}

/// Une zone d'un continent : nom d'affichage, nom de fichier des tuiles, aire.
type ZoneDeCarte = (String, String, u32);

/// Zones du continent `c`, triees par nom comme dans le client. Tant que
/// `WorldMapArea.dbc` n'est pas lu, retombe sur les tables statiques.
fn zones_du_continent(s: &LuaGameState, c: u32) -> Vec<ZoneDeCarte> {
    if s.cartes.is_empty() {
        return get_zones_for_continent(c)
            .iter()
            .map(|(n, f, a)| (n.to_string(), f.to_string(), *a))
            .collect();
    }
    let Some(map_id) = c.checked_sub(1).and_then(|i| CARTES_DES_CONTINENTS.get(i as usize)) else {
        return Vec::new();
    };
    let mut zones: Vec<ZoneDeCarte> = s
        .cartes
        .iter()
        .filter(|m| m.map_id == *map_id && m.aire != 0)
        .map(|m| (m.nom.clone(), m.fichier.clone(), m.aire))
        .collect();
    zones.sort_by_key(|z| z.0.to_lowercase());
    zones
}

/// Ligne `WorldMapArea` de la carte affichee (zone, ou continent si zone 0).
fn carte_affichee(s: &LuaGameState) -> Option<&crate::state::CarteLua> {
    let map_id = *CARTES_DES_CONTINENTS.get(s.map_continent.checked_sub(1)? as usize)?;
    let aire = if s.map_zone > 0 {
        zones_du_continent(s, s.map_continent).get(s.map_zone as usize - 1)?.2
    } else {
        0
    };
    s.cartes.iter().find(|m| m.map_id == map_id && m.aire == aire)
}

/// Position normalisee (0..1) d'un point monde sur la carte affichee ; `None`
/// hors de cette carte, comme le client qui rend alors (0, 0).
pub fn position_sur_la_carte(s: &LuaGameState) -> Option<(f32, f32)> {
    let (wx, wy) = s.position_joueur_monde?;
    point_sur_la_carte(s, s.map_id_joueur, wx, wy)
}

/// TSK-951 : position normalisee d'un point monde `(wx, wy)` de la carte `map_id` sur la carte
/// affichee ; `None` hors de celle-ci.
pub fn point_sur_la_carte(s: &LuaGameState, map_id: u32, wx: f32, wy: f32) -> Option<(f32, f32)> {
    let carte = carte_affichee(s)?;
    if carte.map_id != map_id {
        return None;
    }
    let (l, h) = (carte.gauche - carte.droite, carte.haut - carte.bas);
    if l <= 0.0 || h <= 0.0 {
        return None;
    }
    let (x, y) = ((carte.gauche - wy) / l, (carte.haut - wx) / h);
    ((0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y)).then_some((x, y))
}


/// Une zone sous un point de la carte du continent, avec le rectangle qu'elle y occupe.
struct ZoneSurvolee {
    nom: String,
    fichier: String,
    indice: u32,
    x0: f32,
    y0: f32,
    l: f32,
    h: f32,
}

/// Taille de la carte du client, en pixels de texture (4 x 3 tuiles de 256, 1002 x 668 utiles).
const LARGEUR_CARTE_PX: f32 = 1002.0;
const HAUTEUR_CARTE_PX: f32 = 668.0;

/// Zone du continent affiche sous le point normalise (x, y), la plus petite d'abord : les
/// rectangles de `WorldMapArea.dbc` se recouvrent (une capitale tient dans sa region).
/// Rien hors de la vue d'un continent : le client n'y survole que des sous-zones, que le DBC
/// ne donne pas.
fn zone_sous_le_point(s: &LuaGameState, x: f32, y: f32) -> Option<ZoneSurvolee> {
    if s.map_zone != 0 {
        return None;
    }
    let continent = carte_affichee(s)?;
    let (l, h) = (continent.gauche - continent.droite, continent.haut - continent.bas);
    if l <= 0.0 || h <= 0.0 {
        return None;
    }
    let liste = zones_du_continent(s, s.map_continent);
    let mut meilleure: Option<(f32, ZoneSurvolee)> = None;
    for carte in s.cartes.iter().filter(|c| c.map_id == continent.map_id && c.aire != 0) {
        let (x0, x1) = ((continent.gauche - carte.gauche) / l, (continent.gauche - carte.droite) / l);
        let (y0, y1) = ((continent.haut - carte.haut) / h, (continent.haut - carte.bas) / h);
        if !(x0..=x1).contains(&x) || !(y0..=y1).contains(&y) {
            continue;
        }
        let Some(indice) = liste.iter().position(|z| z.2 == carte.aire) else { continue };
        let surface = (x1 - x0) * (y1 - y0);
        if meilleure.as_ref().is_none_or(|(m, _)| surface < *m) {
            meilleure = Some((
                surface,
                ZoneSurvolee {
                    nom: carte.nom.clone(),
                    fichier: carte.fichier.clone(),
                    indice: indice as u32 + 1,
                    x0,
                    y0,
                    l: x1 - x0,
                    h: y1 - y0,
                },
            ));
        }
    }
    meilleure.map(|(_, z)| z)
}

/// Couches de detail de la carte affichee que le joueur a explorees.
fn couches_visibles(s: &LuaGameState) -> Vec<&crate::state::OverlayLua> {
    let Some(carte) = carte_affichee(s) else { return Vec::new() };
    let exploree = |bit: u32| {
        s.zones_explorees
            .get((bit / 32) as usize)
            .is_some_and(|m| m & (1 << (bit % 32)) != 0)
    };
    s.overlays
        .iter()
        .filter(|o| o.carte_id == carte.id)
        .filter(|o| o.bits.iter().all(|b| *b == 0) || o.bits.iter().any(|b| *b != 0 && exploree(*b)))
        .collect()
}

/// Puissance de deux englobante : les images de surbrillance du client sont rognees ainsi.
fn puissance_de_deux(px: f32) -> f32 {
    (px.max(1.0).ceil() as u32).next_power_of_two() as f32
}

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let globals = lua.globals();

    // GetMapContinents() -> vararg of strings
    globals.set(
        "GetMapContinents",
        lua.create_function(|lua, ()| {
            let mut vals = Vec::with_capacity(CONTINENTS.len());
            for name in CONTINENTS.iter() {
                vals.push(LuaValue::String(lua.create_string(name)?));
            }
            Ok(mlua::MultiValue::from_vec(vals))
        })?,
    )?;

    // GetMapZones(continentIndex) -> vararg of strings
    let st = state.clone();
    globals.set(
        "GetMapZones",
        lua.create_function(move |lua, continent: u32| {
            let zones = zones_du_continent(&st.read(), continent);
            let mut vals = Vec::with_capacity(zones.len());
            for (display_name, _, _) in zones.iter() {
                vals.push(LuaValue::String(lua.create_string(display_name)?));
            }
            Ok(mlua::MultiValue::from_vec(vals))
        })?,
    )?;

    // GetCurrentMapContinent() -> int (1..4 ou -1 / 0)
    let st = state.clone();
    globals.set(
        "GetCurrentMapContinent",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok(s.map_continent)
        })?,
    )?;

    // GetCurrentMapZone() -> int (0..N)
    let st = state.clone();
    globals.set(
        "GetCurrentMapZone",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok(s.map_zone)
        })?,
    )?;

    // GetCurrentMapAreaID() -> int
    let st = state.clone();
    globals.set(
        "GetCurrentMapAreaID",
        lua.create_function(move |_, ()| {
            let s = st.read();
            let c = s.map_continent;
            let z = s.map_zone;
            let zones = zones_du_continent(&s, c);
            if z > 0 && (z as usize) <= zones.len() {
                Ok(zones[z as usize - 1].2)
            } else {
                Ok(s.map_area_id)
            }
        })?,
    )?;

    // SetMapZoom(continent, zone)
    let st = state.clone();
    globals.set(
        "SetMapZoom",
        lua.create_function(move |lua, (c, z): (i32, Option<i32>)| {
            {
                let mut s = st.write();
                // -1 (`WORLDMAP_COSMIC_ID`) : vue du cosmos, que ce client replie sur le monde (0).
                s.map_continent = c.max(0) as u32;
                s.map_zone = z.unwrap_or(0).max(0) as u32;
            }
            let _ = lua.load("if WorldMapFrame_UpdateMap then WorldMapFrame_UpdateMap() end").exec();
            Ok(())
        })?,
    )?;

    // SetMapByID(areaID)
    let st = state.clone();
    globals.set(
        "SetMapByID",
        lua.create_function(move |lua, area_id: u32| {
            {
                let mut s = st.write();
                // Recherche dans les listes de continents
                'outer: for c in 1..=4 {
                    let zones = zones_du_continent(&s, c);
                    for (zi, (_, _, aid)) in zones.iter().enumerate() {
                        if *aid == area_id {
                            s.map_continent = c;
                            s.map_zone = (zi + 1) as u32;
                            s.map_area_id = area_id;
                            break 'outer;
                        }
                    }
                }
            }
            let _ = lua.load("if WorldMapFrame_UpdateMap then WorldMapFrame_UpdateMap() end").exec();
            Ok(())
        })?,
    )?;

    // SetMapToCurrentZone()
    let st = state.clone();
    globals.set(
        "SetMapToCurrentZone",
        lua.create_function(move |lua, ()| {
            {
                let mut s = st.write();
                // Zone racine du joueur (AreaTable) ; sans elle, son continent ;
                // a defaut Kalimdor, comme avant la lecture du DBC.
                let aire = s.zone_courante.aire_racine;
                let continent_joueur = continent_de_la_carte(s.map_id_joueur);
                let mut trouve = None;
                if aire != 0 {
                    for c in 1..=4 {
                        if let Some(zi) = zones_du_continent(&s, c).iter().position(|z| z.2 == aire) {
                            trouve = Some((c, zi as u32 + 1, aire));
                            break;
                        }
                    }
                }
                if trouve.is_none() {
                    let nom = s.zone_courante.zone.to_lowercase();
                    if !nom.is_empty() {
                        for c in 1..=4 {
                            if let Some(zi) = zones_du_continent(&s, c).iter().position(|z| z.0.to_lowercase() == nom) {
                                trouve = Some((c, zi as u32 + 1, zones_du_continent(&s, c)[zi].2));
                                break;
                            }
                        }
                    }
                }
                let (c, z, a) = trouve.unwrap_or((continent_joueur.unwrap_or(1), 0, 0));
                s.map_continent = c;
                s.map_zone = z;
                s.map_area_id = a;
            }
            let _ = lua.load("if WorldMapFrame_UpdateMap then WorldMapFrame_UpdateMap() end").exec();
            Ok(())
        })?,
    )?;

    // GetMapInfo() -> mapFileName, textureHeight, isMicroDungeon, microDungeonMapName
    let st = state.clone();
    globals.set(
        "GetMapInfo",
        lua.create_function(move |_, ()| {
            let s = st.read();
            let c = s.map_continent;
            let z = s.map_zone;
            if z > 0 {
                let zones = zones_du_continent(&s, c);
                if (z as usize) <= zones.len() {
                    let file_name = zones[z as usize - 1].1.clone();
                    return Ok((Some(file_name), Some(668.0f32)));
                }
            }
            match c {
                1 => Ok((Some("Kalimdor".to_string()), Some(668.0f32))),
                2 => Ok((Some("Azeroth".to_string()), Some(668.0f32))), // Eastern Kingdoms
                3 => Ok((Some("Expansion01".to_string()), Some(668.0f32))), // Outland
                4 => Ok((Some("Northrend".to_string()), Some(668.0f32))),
                _ => Ok((Some("World".to_string()), Some(668.0f32))),
            }
        })?,
    )?;

    // GetPlayerMapPosition(unit) -> x, y (0.0 .. 1.0)
    let st = state.clone();
    globals.set(
        "GetPlayerMapPosition",
        lua.create_function(move |_, unit: String| {
            if unit != "player" {
                return Ok((0.0f32, 0.0f32));
            }
            let s = st.read();
            let (x, y) = position_sur_la_carte(&s).unwrap_or((0.0, 0.0));
            Ok((x, y))
        })?,
    )?;

    // IsZoomOutAvailable() -> bool
    let st = state.clone();
    globals.set(
        "IsZoomOutAvailable",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok(s.map_zone > 0 || s.map_continent > 0)
        })?,
    )?;

    // ZoomOut()
    let st = state.clone();
    globals.set(
        "ZoomOut",
        lua.create_function(move |lua, ()| {
            {
                let mut s = st.write();
                if s.map_zone > 0 {
                    s.map_zone = 0;
                } else if s.map_continent > 0 {
                    s.map_continent = 0;
                }
            }
            let _ = lua.load("if WorldMapFrame_UpdateMap then WorldMapFrame_UpdateMap() end").exec();
            Ok(())
        })?,
    )?;

    // UpdateMapHighlight(x, y) -> nom, fichier, texX, texY, largeur, hauteur, gauche, haut
    // (tout en fractions de la carte) pour la zone survolee, rien sinon.
    let st = state.clone();
    globals.set(
        "UpdateMapHighlight",
        lua.create_function(move |lua, (x, y): (f32, f32)| {
            let s = st.read();
            let z = zone_sous_le_point(&s, x, y);
            // L'hote reexporte la carte quand la zone survolee change.
            let _ = lua.globals().set("Quest3D_CarteSurvol", z.as_ref().map(|z| z.nom.clone()).unwrap_or_default());
            let Some(z) = z else {
                return Ok(mlua::MultiValue::new());
            };
            let (lpx, hpx) = (z.l * LARGEUR_CARTE_PX, z.h * HAUTEUR_CARTE_PX);
            let valeurs = vec![
                LuaValue::String(lua.create_string(&z.nom)?),
                LuaValue::String(lua.create_string(&z.fichier)?),
                LuaValue::Number((lpx / puissance_de_deux(lpx)) as f64),
                LuaValue::Number((hpx / puissance_de_deux(hpx)) as f64),
                LuaValue::Number(z.l as f64),
                LuaValue::Number(z.h as f64),
                LuaValue::Number(z.x0 as f64),
                LuaValue::Number(z.y0 as f64),
            ];
            Ok(mlua::MultiValue::from_vec(valeurs))
        })?,
    )?;

    // ProcessMapClick(x, y) : un clic sur une zone, depuis un continent, y entre.
    let st = state.clone();
    globals.set(
        "ProcessMapClick",
        lua.create_function(move |lua, (x, y): (f32, f32)| {
            let cible = zone_sous_le_point(&st.read(), x, y);
            if let Some(z) = cible {
                st.write().map_zone = z.indice;
                let _ = lua.load("if WorldMapFrame_UpdateMap then WorldMapFrame_UpdateMap() end").exec();
            }
            Ok(())
        })?,
    )?;

    // ToggleWorldMapPanel() & ToggleWorldMap()
    let toggle_map = lua.create_function(|lua, ()| {
        let _ = lua
            .load(
                "if ToggleFrame and WorldMapFrame then
                     ToggleFrame(WorldMapFrame)
                 elseif WorldMapFrame then
                     if WorldMapFrame:IsShown() then
                         WorldMapFrame:Hide()
                     else
                         WorldMapFrame:Show()
                     end
                 end",
            )
            .exec();
        Ok(())
    })?;
    globals.set("ToggleWorldMapPanel", toggle_map.clone())?;
    globals.set("ToggleWorldMap", toggle_map)?;

    // Fonctions utilitaires diverses requises par WorldMapFrame.lua
    globals.set("GetNumDungeonMapLevels", lua.create_function(|_, ()| Ok(0u32))?)?;
    globals.set("GetCurrentMapDungeonLevel", lua.create_function(|_, ()| Ok(0u32))?)?;
    globals.set("SetDungeonMapLevel", lua.create_function(|_, _: u32| Ok(()))?)?;
    globals.set("DungeonUsesTerrainMap", lua.create_function(|_, ()| Ok(false))?)?;
    // Brouillard : une couche de detail ne se montre que si le joueur a explore l'une de ses aires
    // (bit de `PLAYER_EXPLORED_ZONES`) ; sans aire declaree elle est toujours visible.
    let st = state.clone();
    globals.set("GetNumMapOverlays", lua.create_function(move |_, ()| Ok(couches_visibles(&st.read()).len() as u32))?)?;
    let st = state.clone();
    globals.set(
        "GetMapOverlayInfo",
        lua.create_function(move |lua, i: usize| {
            let s = st.read();
            let (Some(o), Some(carte)) = (i.checked_sub(1).and_then(|k| couches_visibles(&s).get(k).copied()), carte_affichee(&s)) else {
                return Ok(mlua::MultiValue::new());
            };
            let chemin = format!("Interface\\WorldMap\\{}\\{}", carte.fichier, o.texture);
            Ok(mlua::MultiValue::from_vec(vec![
                LuaValue::String(lua.create_string(&chemin)?),
                LuaValue::Integer(o.largeur as mlua::Integer),
                LuaValue::Integer(o.hauteur as mlua::Integer),
                LuaValue::Integer(o.dx as mlua::Integer),
                LuaValue::Integer(o.dy as mlua::Integer),
                LuaValue::Integer(0),
                LuaValue::Integer(0),
            ]))
        })?,
    )?;
    // TSK-995 suite : le point d'interet de dialogue (`SMSG_GOSSIP_POI`) est le seul repere de la
    // carte ; il n'apparait que si la carte affichee est celle du joueur et contient le point.
    let st = state.clone();
    globals.set("GetNumMapLandmarks", lua.create_function(move |_, ()| {
        let s = st.read();
        Ok(u32::from(s.poi_de_dialogue.as_ref().is_some_and(|p| point_sur_la_carte(&s, s.map_id_joueur, p.0, p.1).is_some())))
    })?)?;
    let st = state.clone();
    globals.set("GetMapLandmarkInfo", lua.create_function(move |lua, index: u32| {
        let s = st.read();
        let Some(p) = s.poi_de_dialogue.as_ref().filter(|_| index == 1) else { return Ok(LuaMultiValue::new()) };
        let Some((x, y)) = point_sur_la_carte(&s, s.map_id_joueur, p.0, p.1) else { return Ok(LuaMultiValue::new()) };
        Ok(LuaMultiValue::from_vec(vec![
            LuaValue::String(lua.create_string(&p.3)?),
            LuaValue::String(lua.create_string("")?),
            LuaValue::Integer((p.2) as mlua::Integer),
            LuaValue::Number(f64::from(x)),
            LuaValue::Number(f64::from(y)),
            LuaValue::Integer(0),
            LuaValue::Boolean(false),
        ]))
    })?)?;
    globals.set("GetBattlefieldPosition", lua.create_function(|_, _: u32| Ok((0.0f32, 0.0f32, LuaValue::Nil)))?)?;
    globals.set("GetBattlefieldFlagPosition", lua.create_function(|_, _: u32| Ok((0.0f32, 0.0f32, LuaValue::Nil)))?)?;
    globals.set("GetBattlefieldVehicleInfo", lua.create_function(|_, _: u32| Ok(LuaValue::Nil))?)?;
    globals.set("GetNumBattlefieldPositions", lua.create_function(|_, ()| Ok(0u32))?)?;
    globals.set("GetNumBattlefieldFlagPositions", lua.create_function(|_, ()| Ok(0u32))?)?;
    globals.set("GetNumBattlefieldVehicles", lua.create_function(|_, ()| Ok(0u32))?)?;
    // TSK-942 : position du cadavre telle que le serveur la donne
    // (`SMSG_CORPSE_MAP_POSITION_QUERY_RESPONSE` ; AzerothCore envoie des zeros), (0, 0) avant.
    let st = state.clone();
    globals.set(
        "GetCorpseMapPosition",
        lua.create_function(move |_, ()| {
            let (x, y) = st.read().position_du_cadavre.unwrap_or((0.0, 0.0));
            Ok((x, y))
        })?,
    )?;
    // TSK-995 : `SMSG_DEATH_RELEASE_LOC` (coordonnees du monde ; la carte les projette elle-meme).
    let st = state.clone();
    globals.set("GetDeathReleasePosition", lua.create_function(move |_, ()| Ok(st.read().lieu_de_liberation.unwrap_or((0.0, 0.0))))?)?;
    globals.set("HasDebugZoneMap", lua.create_function(|_, ()| Ok(false))?)?;
    globals.set("GetDebugZoneMap", lua.create_function(|_, ()| Ok(false))?)?;
    globals.set("ToggleMapFramerate", lua.create_function(|_, ()| Ok(()))?)?;
    globals.set("QuestMapUpdateAllQuests", lua.create_function(|_, ()| Ok(0u32))?)?;
    globals.set("QuestPOIUpdateIcons", lua.create_function(|_, ()| Ok(()))?)?;
    globals.set("QuestPOIGetQuestIDByVisibleIndex", lua.create_function(|_, _: u32| Ok((LuaValue::Nil, LuaValue::Nil)))?)?;
    // TSK-951 : `QuestPOIGetIconInfo(quete)` -> terminee, x, y, objectif ; le point de rendu
    // (objectif -1) quand la quete est terminee, sinon le premier objectif ; centre des points.
    let st = state.clone();
    globals.set(
        "QuestPOIGetIconInfo",
        lua.create_function(move |_, quete: u32| {
            let s = st.read();
            let Some(pois) = s.pois_de_quete.get(&quete) else { return Ok(LuaMultiValue::new()) };
            let terminee = s.journal.iter().any(|q| q.quest_id == quete && q.terminee);
            let choisi = pois.iter().find(|p| (p.0 < 0) == terminee).or_else(|| pois.first());
            let Some((objectif, carte, _, points)) = choisi else { return Ok(LuaMultiValue::new()) };
            if points.is_empty() {
                return Ok(LuaMultiValue::new());
            }
            let n = points.len() as f32;
            let (cx, cy) = points.iter().fold((0.0, 0.0), |(ax, ay), (x, y)| (ax + x / n, ay + y / n));
            let Some((x, y)) = point_sur_la_carte(&s, *carte, cx, cy) else { return Ok(LuaMultiValue::new()) };
            Ok(LuaMultiValue::from_vec(vec![LuaValue::Boolean(terminee), LuaValue::Number(f64::from(x)), LuaValue::Number(f64::from(y)), LuaValue::Integer((*objectif) as mlua::Integer)]))
        })?,
    )?;
    globals.set("GetNumMapDebugObjects", lua.create_function(|_, ()| Ok(0u32))?)?;
    globals.set("GetMapDebugObjectInfo", lua.create_function(|_, _: u32| Ok(LuaValue::Nil))?)?;
    globals.set("InitWorldMapPing", lua.create_function(|_, _: LuaValue| Ok(()))?)?;
    globals.set("ClickLandmark", lua.create_function(|_, _: LuaValue| Ok(()))?)?;
    globals.set("WorldMapBlobFrame_CalculateHitTranslations", lua.create_function(|_, ()| Ok(()))?)?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_world_map_api_continents_and_zones() {
        let lua = Lua::new();
        let state = Arc::new(RwLock::new(LuaGameState::default()));
        register(&lua, state.clone()).expect("enregistrement api world_map");

        // Continents
        let continents: Vec<String> = lua
            .load("return { GetMapContinents() }")
            .eval()
            .expect("GetMapContinents");
        assert_eq!(continents.len(), 4);
        assert_eq!(continents[0], "Kalimdor");
        assert_eq!(continents[1], "Eastern Kingdoms");

        // Zones de Kalimdor
        let zones: Vec<String> = lua
            .load("return { GetMapZones(1) }")
            .eval()
            .expect("GetMapZones(1)");
        assert!(!zones.is_empty());
        assert!(zones.contains(&"Teldrassil".to_string()));

        // Zoom et sélection
        lua.load("SetMapZoom(1, 16)").exec().expect("SetMapZoom");
        let (c, z): (u32, u32) = lua
            .load("return GetCurrentMapContinent(), GetCurrentMapZone()")
            .eval()
            .expect("lecture continent et zone");
        assert_eq!(c, 1);
        assert_eq!(z, 16);

        // GetMapInfo pour Teldrassil
        let (name, _): (String, f32) = lua
            .load("return GetMapInfo()")
            .eval()
            .expect("GetMapInfo");
        assert_eq!(name, "Teldrassil");

        // Zoom arrière
        let can_zoom: bool = lua.load("return IsZoomOutAvailable()").eval().expect("IsZoomOutAvailable");
        assert!(can_zoom);
        lua.load("ZoomOut()").exec().expect("ZoomOut");
        let z2: u32 = lua.load("return GetCurrentMapZone()").eval().expect("GetCurrentMapZone apres zoom out");
        assert_eq!(z2, 0);
    }

    fn cartes_de_test() -> Vec<crate::state::CarteLua> {
        let c = |map_id, aire, fichier: &str, g, d, h, b| crate::state::CarteLua {
            id: aire, map_id, aire, fichier: fichier.into(), nom: fichier.into(), gauche: g, droite: d, haut: h, bas: b,
        };
        vec![
            c(1, 0, "Kalimdor", 17066.6, -19733.21, 12799.9, -11733.3),
            c(1, 141, "Teldrassil", 3814.5833, -1277.0833, 11831.25, 8437.5),
            c(571, 0, "Northrend", 9217.152, -8534.246, 10593.375, -1240.89),
            c(571, 65, "Dragonblight", 3627.0833, -1981.2499, 5575.0, 1835.4166),
            c(571, 3537, "BoreanTundra", 8570.833, 2806.25, 4897.9165, 1054.1666),
        ]
    }

    /// TSK-995 suite : le point d'interet de dialogue est un repere de la carte affichee.
    #[test]
    fn le_point_d_interet_de_dialogue_est_un_repere_de_la_carte() {
        let lua = Lua::new();
        let state = Arc::new(RwLock::new(LuaGameState::default()));
        register(&lua, state.clone()).expect("enregistrement api world_map");
        {
            let mut s = state.write();
            s.cartes = cartes_de_test();
            s.map_id_joueur = 1;
            s.poi_de_dialogue = Some(((11831.25 + 8437.5) / 2.0, (3814.5833 - 1277.0833) / 2.0, 6, "Forge".into()));
        }
        lua.load("SetMapByID(141)").exec().unwrap();
        assert_eq!(lua.load("return GetNumMapLandmarks()").eval::<u32>().unwrap(), 1);
        let (nom, _, icone, x, y): (String, String, u32, f32, f32) = lua.load("return GetMapLandmarkInfo(1)").eval().unwrap();
        assert_eq!((nom.as_str(), icone), ("Forge", 6));
        assert!((x - 0.5).abs() < 0.01 && (y - 0.5).abs() < 0.01, "obtenu {x},{y}");
        lua.load("SetMapZoom(4)").exec().unwrap();
        assert_eq!(lua.load("return GetNumMapLandmarks()").eval::<u32>().unwrap(), 0, "autre continent : pas de repere");
    }

    /// Positions de zone calculees depuis les bornes du DBC, pas depuis des constantes.
    #[test]
    fn test_world_map_player_position_projection() {
        let lua = Lua::new();
        let state = Arc::new(RwLock::new(LuaGameState::default()));
        register(&lua, state.clone()).expect("enregistrement api world_map");
        {
            let mut s = state.write();
            s.cartes = cartes_de_test();
            s.map_id_joueur = 1;
            // Milieu exact de Teldrassil.
            s.position_joueur_monde = Some(((11831.25 + 8437.5) / 2.0, (3814.5833 - 1277.0833) / 2.0));
        }
        lua.load("SetMapByID(141)").exec().unwrap();
        let (x, y): (f32, f32) = lua.load("return GetPlayerMapPosition('player')").eval().unwrap();
        assert!((x - 0.5).abs() < 0.01 && (y - 0.5).abs() < 0.01, "obtenu {x},{y}");

        // Autre continent affiche : le joueur n'y est pas, (0, 0) comme le client.
        lua.load("SetMapZoom(4)").exec().unwrap();
        let (x, y): (f32, f32) = lua.load("return GetPlayerMapPosition('player')").eval().unwrap();
        assert_eq!((x, y), (0.0, 0.0));
    }

    /// Norfendre et ses zones viennent du DBC, et on s'y repere.
    #[test]
    fn test_world_map_northrend_depuis_le_dbc() {
        let lua = Lua::new();
        let state = Arc::new(RwLock::new(LuaGameState::default()));
        register(&lua, state.clone()).expect("enregistrement api world_map");
        {
            let mut s = state.write();
            s.cartes = cartes_de_test();
            s.map_id_joueur = 571;
            s.zone_courante.aire_racine = 65;
            s.position_joueur_monde = Some((3705.0, 1902.0));
        }
        let zones: String = lua.load("return table.concat({GetMapZones(4)}, ',')").eval().unwrap();
        assert_eq!(zones, "BoreanTundra,Dragonblight");
        lua.load("SetMapToCurrentZone()").exec().unwrap();
        let (c, z, nom): (u32, u32, String) =
            lua.load("return GetCurrentMapContinent(), GetCurrentMapZone(), GetMapInfo()").eval().unwrap();
        assert_eq!((c, z, nom.as_str()), (4, 2, "Dragonblight"));
        let (x, y): (f32, f32) = lua.load("return GetPlayerMapPosition('player')").eval().unwrap();
        assert!(x > 0.0 && x < 1.0 && y > 0.0 && y < 1.0, "obtenu {x},{y}");
        // Sur la carte du continent, la meme position reste dans les bornes.
        lua.load("SetMapZoom(4)").exec().unwrap();
        let (x, y): (f32, f32) = lua.load("return GetPlayerMapPosition('player')").eval().unwrap();
        assert!(x > 0.0 && y > 0.0, "obtenu {x},{y}");
    }

    /// TSK-761 : la zone survolee sur la carte d'un continent vient du DBC ; un clic y entre.
    #[test]
    fn tsk761_survol_et_clic_sur_une_zone_du_continent() {
        let lua = Lua::new();
        let state = Arc::new(RwLock::new(LuaGameState::default()));
        register(&lua, state.clone()).expect("enregistrement api world_map");
        {
            let mut s = state.write();
            s.cartes = cartes_de_test();
            s.map_continent = 1;
            s.map_zone = 0;
        }
        // Milieu de Teldrassil, en fractions de la carte de Kalimdor.
        let (wx, wy) = ((11831.25 + 8437.5) / 2.0, (3814.5833 - 1277.0833) / 2.0);
        let (x, y) = ((17066.6 - wy) / (17066.6 + 19733.21), (12799.9 - wx) / (12799.9 + 11733.3));
        let (nom, fichier, tex_x, _, largeur, hauteur, _, _): (String, String, f32, f32, f32, f32, f32, f32) = lua
            .load(format!("return UpdateMapHighlight({x}, {y})"))
            .eval()
            .expect("zone survolee");
        assert_eq!((nom.as_str(), fichier.as_str()), ("Teldrassil", "Teldrassil"));
        assert!(largeur > 0.0 && hauteur > 0.0 && tex_x > 0.0 && tex_x <= 1.0);
        // Hors de toute zone : rien (le libelle « BLAH! » ne reste pas).
        let rien: i64 = lua.load("return select('#', UpdateMapHighlight(0.99, 0.99))").eval().unwrap();
        assert_eq!(rien, 0);
        // Un clic entre dans la zone.
        lua.load(format!("ProcessMapClick({x}, {y})")).exec().unwrap();
        let (c, z): (u32, u32) = lua.load("return GetCurrentMapContinent(), GetCurrentMapZone()").eval().unwrap();
        assert_eq!(c, 1);
        assert!(z > 0, "le clic doit choisir la zone");
        assert_eq!(lua.load("return (GetMapInfo())").eval::<String>().unwrap(), "Teldrassil");
        // Dans une zone, plus de surbrillance (sous-zones : hors DBC).
        let rien: i64 = lua.load(format!("return select('#', UpdateMapHighlight({x}, {y}))")).eval().unwrap();
        assert_eq!(rien, 0);
    }

    /// TSK-761 : le brouillard. Une couche n'est donnee que si l'une de ses aires est exploree.
    #[test]
    fn tsk761_les_couches_suivent_les_zones_explorees() {
        use crate::state::OverlayLua;
        let lua = Lua::new();
        let state = Arc::new(RwLock::new(LuaGameState::default()));
        register(&lua, state.clone()).expect("api");
        {
            let mut s = state.write();
            s.cartes = cartes_de_test();
            s.overlays = vec![
                OverlayLua { carte_id: 141, texture: "A".into(), largeur: 160, hauteur: 210, dx: 382, dy: 281, bits: [40, 0, 0, 0] },
                OverlayLua { carte_id: 141, texture: "B".into(), largeur: 64, hauteur: 64, dx: 0, dy: 0, bits: [70, 0, 0, 0] },
                OverlayLua { carte_id: 65, texture: "C".into(), largeur: 64, hauteur: 64, dx: 0, dy: 0, bits: [40, 0, 0, 0] },
            ];
            s.zones_explorees = vec![0; 128];
            s.map_continent = 1;
            s.map_zone = 1; // Teldrassil dans la liste de test
        }
        lua.load("SetMapByID(141)").exec().unwrap();
        assert_eq!(lua.load("return GetNumMapOverlays()").eval::<u32>().unwrap(), 0, "rien d'explore : brouillard");
        state.write().zones_explorees[1] = 1 << 8; // bit 40
        assert_eq!(lua.load("return GetNumMapOverlays()").eval::<u32>().unwrap(), 1);
        let (nom, l, h, dx, dy): (String, i64, i64, i64, i64) =
            lua.load("local n,l,h,x,y = GetMapOverlayInfo(1) return n,l,h,x,y").eval().unwrap();
        assert_eq!((nom.as_str(), l, h, dx, dy), ("Interface\\WorldMap\\Teldrassil\\A", 160, 210, 382, 281));
    }
}
