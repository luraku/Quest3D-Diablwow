//! TSK-1233 : mode Cataclysm Classic 4.4.x du client. Choix du protocole et du backend d'assets,
//! la session de jeu est dans la crate `quest3d-client-cata` (TSK-1277). Le mode WotLK reste le defaut : rien ici ne joue sans client 4.4.x detecte,
//! protocole sauvegarde ou `QUEST3D_PROTOCOLE=4.4.2`. TSK-1236 : la connexion de la liste reste ouverte et
//! devient la session de jeu (`session_de_jeu`), un `WorldHandle` comme celui de WotLK.

use std::path::Path;

use crate::connection::{PROTOCOLES, PROTOCOLE_3_3_5, PROTOCOLE_4_4_2};
use crate::world_source::ModeCasc;

/// Version `Version` de la premiere ligne de `<dossier>/.build.info` (`4.4.2.60895`).
fn version_du_client_casc(dossier: &Path) -> Option<String> {
    let texte = quest3d_plateforme::fs::read_to_string(dossier.join(".build.info")).ok()?;
    quest3d_casc::build_info::parse_build_info(&texte)?.fields.get("Version").cloned()
}

/// TSK-1288 : le dossier d'un client CASC (celui qui porte `.build.info`) : le dossier donne, ou l'un de ses
/// sous-dossiers directs.
pub fn dossier_du_client_casc(p: &Path) -> Option<std::path::PathBuf> {
    if p.join(".build.info").is_file() {
        return Some(p.to_path_buf());
    }
    std::fs::read_dir(p).ok()?.flatten().map(|e| e.path()).find(|d| d.join(".build.info").is_file())
}

/// Le dossier est une installation CASC de Cataclysm Classic 4.4.x.
pub fn est_un_client_cata(dossier: &Path) -> bool {
    version_du_client_casc(dossier).is_some_and(|v| v.starts_with("4.4."))
}

/// TSK-1386 : le dossier est une installation CASC de Retail 12.x.
pub fn est_un_client_retail(dossier: &Path) -> bool {
    version_du_client_casc(dossier).is_some_and(|v| v.starts_with("12."))
}

/// Protocole de depart : `QUEST3D_PROTOCOLE` (choix explicite), puis le choix sauvegarde, puis la
/// detection d'un client 4.4.x (`QUEST3D_CASC_CLIENT`), sinon WotLK.
pub fn choisir_le_protocole(impose: Option<&str>, sauvegarde: Option<&str>, casc: Option<&Path>) -> &'static str {
    // TSK-1308 : client compile sans Cata : WotLK seul.
    if !cfg!(feature = "cata") {
        return PROTOCOLE_3_3_5;
    }
    let connu = |v: Option<&str>| v.and_then(|v| PROTOCOLES.iter().find(|p| **p == v.trim()).copied());
    connu(impose)
        .or_else(|| connu(sauvegarde))
        .unwrap_or_else(|| {
            if casc.is_some_and(est_un_client_cata) {
                PROTOCOLE_4_4_2
            } else if cfg!(feature = "retail") && casc.is_some_and(est_un_client_retail) {
                crate::connection::PROTOCOLE_RETAIL
            } else {
                PROTOCOLE_3_3_5
            }
        })
}

/// Backend d'assets : `QUEST3D_CASC_MODE` s'il est pose ; sinon le CASC d'un client 4.4.x est monte
/// seul (pas de MPQ 3.3.5 a cote), et tout autre cas garde le defaut (derriere les MPQ).
pub fn mode_casc(valeur: Option<&str>, casc: Option<&Path>) -> ModeCasc {
    if valeur.is_none_or(|v| v.trim().is_empty()) && casc.is_some_and(est_un_client_cata) {
        return ModeCasc::Seul;
    }
    ModeCasc::depuis(valeur)
}

/// TSK-1266 : le client CASC ne sert qu'au protocole 4.4.x, ou sur demande explicite (`QUEST3D_CASC_MODE`,
/// ex. donnees Forever derriere les MPQ) : en WotLK, un dossier CASC (bon ou faux) ne doit rien changer.
pub fn casc_utilise(protocole: &str, mode_explicite: Option<&str>) -> bool {
    protocole == PROTOCOLE_4_4_2 || protocole == crate::connection::PROTOCOLE_RETAIL || mode_explicite.is_some_and(|v| !v.trim().is_empty())
}

/// TSK-1271 : la partie se joue en Cata 4.4 (protocole resolu au demarrage, puis fige : les fichiers du jeu
/// sont montes une fois). Separation stricte : en Cata, aucun fichier du client WotLK n'est lu.
pub fn actif() -> bool {
    static A: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *A.get_or_init(|| crate::connection::protocole_de_depart() == PROTOCOLE_4_4_2)
}

/// Le dossier du client Cata (`QUEST3D_CASC_CLIENT`), en mode Cata seulement.
#[cfg_attr(not(feature = "cata"), allow(dead_code))]
pub fn client_cata() -> Option<std::path::PathBuf> {
    actif().then(|| quest3d_plateforme::env::var("QUEST3D_CASC_CLIENT").ok()).flatten().filter(|v| !v.trim().is_empty()).map(Into::into)
}

/// TSK-1308 : sans Cata, aucune liste 4.4 ne transite (type vide) et l'apparence HD suit la regle WotLK.
#[cfg(not(feature = "cata"))]
pub enum ListeCata {}
#[cfg(not(feature = "cata"))]
pub fn choix_du_joueur(d: &quest3d_donnees_modernes::personnage_hd::Donnees, race: u32, sexe: u32, chr_model: u32, octets: [u32; 5]) -> Vec<u32> {
    d.choix_de_l_apparence(race, sexe, chr_model, octets)
}

/// TSK-1292 : textures d'armure 4.4 (section 0 a 7, FileDataID) de l'affichage d'objet `affichage` pour `race` et
/// `sexe` (0 homme, 1 femme), lues une fois dans les DB2 du client Cata (`ArmuresCata`). Sans Cata : aucune.
#[cfg(feature = "cata")]
pub fn textures_d_armure_cata(set: &quest3d_mpq::MpqSet, affichage: u32, race: u32, sexe: u32) -> Vec<(usize, u32)> {
    static ARMURES: std::sync::OnceLock<Option<quest3d_donnees_cata::dbc_cata::ArmuresCata>> = std::sync::OnceLock::new();
    let armures = ARMURES.get_or_init(|| {
        let a = quest3d_donnees_cata::dbc_cata::ArmuresCata::lire(|t| set.read(&format!("DBFilesClient\\{t}.db2")));
        bevy::log::info!("[personnages HD] textures d'armure 4.4 : {} affichages", a.as_ref().map_or(0, |a| a.affichages()));
        a
    });
    armures.as_ref().map_or_else(Vec::new, |a| a.textures(affichage, race, sexe))
}
#[cfg(not(feature = "cata"))]
pub fn textures_d_armure_cata(_set: &quest3d_mpq::MpqSet, _affichage: u32, _race: u32, _sexe: u32) -> Vec<(usize, u32)> {
    Vec::new()
}

#[cfg(feature = "cata")]
// TSK-1277 : la session Cata est dans sa crate ; ces noms restent ceux qu'emploie le programme.
pub use quest3d_client_cata::{choix_du_joueur, lister_les_personnages, ListeCata, ParametresCata};

#[cfg(feature = "cata")]
/// TSK-1283 : l'interface 4.4 montee dans un moteur Lua.
#[derive(Debug, Default)]
pub struct InterfaceCata {
    /// Addons Blizzard decouverts dans le client.
    pub addons: usize,
    /// Addons executes, dans l'ordre, avec leur bilan.
    pub bilans: Vec<(String, quest3d_lua::interface_moderne::Bilan)>,
    pub socle: quest3d_lua::interface_moderne::SocleInstalle,
}

#[cfg(feature = "cata")]
/// TSK-1283 : monte l'interface 4.4 du client Cata `dossier` dans `lua`, lue en memoire par `lire` (avant-jeu si
/// `glue`) : prototypes et intrinseques, socle (chaines, couleurs, Enum de la doc d'API, constantes du moteur), puis
/// les addons dans l'ordre de demarrage. Rien de WotLK n'est lu.
pub fn monter_l_interface(moteur: &quest3d_lua::LuaEngine, dossier: &Path, lire: &quest3d_lua::interface_moderne::Lecteur, glue: bool) -> quest3d_lua::mlua::Result<InterfaceCata> {
    use quest3d_lua::interface_moderne::*;
    let lua = &moteur.lua;
    let mut loader = decouvrir(SAVEURS_CATA, TYPE_DE_JEU_CATA, lire);
    quest3d_lua::interface_moderne::ajouter_les_dependances_de_modeles(&mut loader, lire);
    let loader = std::sync::Arc::new(loader);
    preparer(lua)?;
    let (chaines, couleurs) = quest3d_donnees_cata::chaines_et_couleurs(|n| lire(n));
    let socle = installer_le_socle(lua, lire, &Socle { chaines, couleurs, version: version_du_client_casc(dossier).unwrap_or_default(), ecran_glue: glue })?;
    installer_les_atlas(lua, lire)?;
    if glue {
        quest3d_lua::api::glue_cata::installer(lua, moteur.state.clone())?;
    } else {
        installer_c_map(lua, moteur.state.clone(), lire)?;
        // TSK-1343 : la guilde 4.4 passe par les Communautes (`C_Club`) ; club unique, alimente par l'API de guilde.
        // TSK-1356 : sorts des avantages de guilde (`GuildPerkSpells`), lus par `GetGuildPerkInfo`.
        let avantages = quest3d_donnees_cata::dbc_cata::sorts_des_avantages_de_guilde(|t| lire(&format!("DBFilesClient\\{t}.db2")));
        lua.globals().set("__avantages_de_guilde", lua.create_sequence_from(avantages)?)?;
        lua.load(include_str!("c_club_guilde.lua")).set_name("@c_club_guilde.lua").exec()?;
        // TSK-1349 : noms des classes et sous-classes d'objets du client (categories de l'hotel des ventes), lus par
        // `ajustements_cata.lua` : `__classes_d_objets[classe]`, `__sous_classes_d_objets[classe][sous-classe]`.
        let (classes, sous) = quest3d_donnees_cata::dbc_cata::noms_des_classes_d_objets(|t| lire(&format!("DBFilesClient\\{t}.db2")));
        let t_classes = lua.create_table()?;
        for (c, nom) in &classes {
            t_classes.set(*c, nom.as_str())?;
        }
        let t_sous = lua.create_table()?;
        for ((c, s), (nom, _)) in &sous {
            let t: quest3d_lua::mlua::Table = match t_sous.get::<Option<quest3d_lua::mlua::Table>>(*c)? {
                Some(t) => t,
                None => {
                    let t = lua.create_table()?;
                    t_sous.set(*c, t.clone())?;
                    t
                }
            };
            t.set(*s, nom.as_str())?;
        }
        lua.globals().set("__classes_d_objets", t_classes)?;
        // TSK-1347 : arbres de talents 4.4 (`__arbres_de_talents[TalentTab.ID]` : description, roles, maitrise, sorts).
        let t_arbres = lua.create_table()?;
        for (id, a) in quest3d_donnees_cata::dbc_cata::infos_des_arbres(|t| lire(&format!("DBFilesClient\\{t}.db2"))) {
            let t = lua.create_table()?;
            t.set("description", a.description)?;
            t.set("roles", a.roles)?;
            t.set("maitrise", lua.create_sequence_from(a.maitrise.into_iter().filter(|&s| s != 0))?)?;
            t.set("sorts", lua.create_sequence_from(a.sorts.into_iter().map(|(s, _)| s))?)?;
            t_arbres.set(id, t)?;
        }
        lua.globals().set("__arbres_de_talents", t_arbres)?;
        lua.globals().set("__sous_classes_d_objets", t_sous)?;
        // TSK-783 (tour de l'interface) : recherche de groupe ouvrable, nom de classe traduit.
        lua.load(include_str!("ajustements_cata.lua")).set_name("@ajustements_cata.lua").exec()?;
    }
    let mut bilans = Vec::new();
    let demarrage = ordre_de_demarrage(&loader, glue, TYPE_DE_JEU_CATA);
    for n in &demarrage {
        let b = executer_l_addon(lua, &loader.addons[n], lire)?;
        bilans.push((n.clone(), b));
        // TSK-1296 : comme le client, `ADDON_LOADED` apres chaque addon (la console 4.4 n'initialisait pas ses
        // variables sans lui, d'ou une erreur a chaque image).
        let arg = quest3d_lua::mlua::Value::String(lua.create_string(n)?);
        if let Err(e) = quest3d_lua::engine::diffuser_un_evenement(lua, &moteur.dispatcher, "ADDON_LOADED", quest3d_lua::mlua::MultiValue::from_vec(vec![arg])) {
            bevy::log::warn!("[cata] ADDON_LOADED {n} : {e}");
        }
    }
    installer_le_chargement_a_la_demande(lua, moteur.dispatcher.clone(), loader.clone(), lire.clone(), demarrage)?;
    if glue {
        // TSK-1286 : dans le client, le decor 3D est dessine par-dessus ce noir opaque ; ici la 3D est rendue
        // derriere toute l'interface, qu'il masquait.
        lua.load("if AccountLogin and AccountLogin.BlackLoginBackground then AccountLogin.BlackLoginBackground:Hide() end").exec()?;
    }
    // TSK-1295 : comme l'hote WotLK (TSK-1122), les `OnLoad` tombes faute d'une fonction definie par un fichier charge
    // plus tard (modeles d'argent, LFG, discussion) sont rejoues une fois toute l'interface chargee.
    // Les echecs persistants restent dans `__framexml_onload_echecs`, avec leur nouvelle erreur.
    let rejoues: i64 = lua
        .load(
            r#"local reste, n = {}, 0
            for _, e in ipairs(__framexml_onload_echecs or {}) do
                local h = e.frame and e.frame.GetScript and e.frame:GetScript("OnLoad")
                local ok, err = true, nil
                if h then ok, err = pcall(h, e.frame) end
                if ok then n = n + 1 else e.err = tostring(err) ; reste[#reste + 1] = e end
            end
            __framexml_onload_echecs = reste
            return n"#,
        )
        .eval()
        .unwrap_or(0);
    bevy::log::info!("[cata] interface 4.4 : {rejoues} OnLoad rejoue(s) avec succes apres chargement");
    Ok(InterfaceCata { addons: loader.addons.len(), bilans, socle })
}

#[cfg(feature = "cata")]
/// TSK-1299 : `C_Map` de la carte du monde 4.4 sur les tables du client (`quest3d_donnees_cata::cartes`) et la position
/// du joueur que l'hote publie (`position_joueur_monde`, `map_id_joueur`). Sans tables, rien n'est pose (bouchon).
fn installer_c_map(
    lua: &quest3d_lua::mlua::Lua,
    etat: std::sync::Arc<quest3d_lua::parking_lot::RwLock<quest3d_lua::state::LuaGameState>>,
    lire: &quest3d_lua::interface_moderne::Lecteur,
) -> quest3d_lua::mlua::Result<()> {
    use quest3d_lua::mlua::{Table, Value};
    let Some(cartes) = quest3d_donnees_cata::cartes::CartesDuMonde::charger(|t| lire(&format!("DBFilesClient\\{t}.db2"))) else {
        bevy::log::warn!("[cata] tables des cartes illisibles : carte du monde vide");
        return Ok(());
    };
    let cartes = std::sync::Arc::new(cartes);
    let g = lua.globals();
    // `get` (et non `raw_get`) : l'espace cree par le socle garde son bouchon pour les fonctions non posees ici.
    let c_map: Table = match g.get::<Option<Table>>("C_Map")? {
        Some(t) => t,
        None => lua.create_table()?,
    };
    let info = |lua: &quest3d_lua::mlua::Lua, c: &quest3d_donnees_cata::cartes::Carte| -> quest3d_lua::mlua::Result<Table> {
        let t = lua.create_table()?;
        t.set("mapID", c.id)?;
        t.set("name", c.nom.as_str())?;
        t.set("mapType", c.genre)?;
        t.set("parentMapID", c.parent)?;
        t.set("flags", c.drapeaux)?;
        Ok(t)
    };
    let c = cartes.clone();
    c_map.set("GetMapInfo", lua.create_function(move |lua, id: u32| c.cartes.get(&id).map(|m| info(lua, m)).transpose())?)?;
    let c = cartes.clone();
    c_map.set("GetMapChildrenInfo", lua.create_function(move |lua, (id, genre): (u32, Option<u32>)| {
        lua.create_sequence_from(c.enfants(id).into_iter().filter(|m| genre.is_none_or(|g| m.genre == g)).map(|m| info(lua, m)).collect::<quest3d_lua::mlua::Result<Vec<_>>>()?)
    })?)?;
    let c = cartes.clone();
    c_map.set("GetMapArtID", lua.create_function(move |_, id: u32| Ok(c.art(id)))?)?;
    // TSK-1344 : `MapUtil.GetDisplayableMapForPlayer` remonte les parents tant que la carte n'a pas d'art ; sans
    // `MapHasArt` (bouchon : nil), la carte du monde s'ouvrait toujours sur Azeroth au lieu de la zone du joueur.
    let c = cartes.clone();
    c_map.set("MapHasArt", lua.create_function(move |_, id: u32| Ok(!c.couches(id).is_empty()))?)?;
    let c = cartes.clone();
    c_map.set("GetMapArtLayers", lua.create_function(move |lua, id: u32| {
        let v = c.couches(id).iter().map(|k| {
            let t = lua.create_table()?;
            t.set("layerWidth", k.largeur)?;
            t.set("layerHeight", k.hauteur)?;
            t.set("tileWidth", k.largeur_tuile)?;
            t.set("tileHeight", k.hauteur_tuile)?;
            t.set("minScale", k.echelle_min)?;
            t.set("maxScale", k.echelle_max)?;
            t.set("additionalZoomSteps", k.zooms)?;
            Ok(t)
        });
        lua.create_sequence_from(v.collect::<quest3d_lua::mlua::Result<Vec<_>>>()?)
    })?)?;
    let c = cartes.clone();
    // L'indice de couche du Lua commence a 1 ; celui des tables a 0.
    c_map.set("GetMapArtLayerTextures", lua.create_function(move |lua, (id, couche): (u32, u32)| lua.create_sequence_from(c.tuiles(id, couche.saturating_sub(1)).to_vec()))?)?;
    let monde = cartes.monde_par_defaut().unwrap_or(0);
    c_map.set("GetFallbackWorldMapID", lua.create_function(move |_, ()| Ok(monde))?)?;
    let (c, e) = (cartes.clone(), etat.clone());
    c_map.set("GetBestMapForUnit", lua.create_function(move |_, unite: String| {
        let s = e.read();
        Ok(match (unite.eq_ignore_ascii_case("player"), s.position_joueur_monde) {
            (true, Some((x, y))) => c.carte_du_point(s.map_id_joueur, x, y).map(|(m, _)| m),
            _ => None,
        })
    })?)?;
    let (c, e) = (cartes.clone(), etat);
    c_map.set("GetPlayerMapPosition", lua.create_function(move |lua, (carte, unite): (u32, String)| {
        let s = e.read();
        let Some((x, y)) = s.position_joueur_monde.filter(|_| unite.eq_ignore_ascii_case("player")) else { return Ok(Value::Nil) };
        let Some([u, v]) = c.position(carte, s.map_id_joueur, x, y) else { return Ok(Value::Nil) };
        drop(s);
        // `CreateVector2D` (Blizzard_SharedXMLBase) : le vecteur du client, avec ses methodes (`GetXY`).
        let creer: Option<quest3d_lua::mlua::Function> = lua.globals().get("CreateVector2D")?;
        match creer {
            Some(f) => f.call((u, v)),
            None => {
                let t = lua.create_table()?;
                t.set("x", u)?;
                t.set("y", v)?;
                Ok(Value::Table(t))
            }
        }
    })?)?;
    g.raw_set("C_Map", c_map)?;
    Ok(())
}

#[cfg(feature = "cata")]
/// TSK-1301 : `C_AddOns.LoadAddOn` / `IsAddOnLoaded` sur les addons 4.4 du client (`LoadOnDemand` :
/// minuterie, enchères, talents...). Le chargeur de l'hote, celui des addons WotLK, ne les connait pas : chaque
/// demande echouait (« Impossible de lancer Blizzard_TimeManager : Manquant », boite `message` ouverte en jeu).
/// Les dependances sont chargees d'abord ; `ADDON_LOADED` est diffuse comme par le client.
fn installer_le_chargement_a_la_demande(
    lua: &quest3d_lua::mlua::Lua,
    dispatcher: std::sync::Arc<quest3d_lua::parking_lot::RwLock<quest3d_lua::EventDispatcher>>,
    loader: std::sync::Arc<quest3d_lua::AddonLoader>,
    lire: quest3d_lua::interface_moderne::Lecteur,
    charges: Vec<String>,
) -> quest3d_lua::mlua::Result<()> {
    let charges = std::sync::Arc::new(std::sync::Mutex::new(charges.into_iter().collect::<std::collections::HashSet<String>>()));
    let trouver = {
        let noms: Vec<String> = loader.addons.keys().cloned().collect();
        move |n: &str| noms.iter().find(|k| k.eq_ignore_ascii_case(n)).cloned()
    };
    let (c, t) = (charges.clone(), trouver.clone());
    let charger = lua.create_function(move |lua, nom: String| {
        let Some(nom) = t(&nom) else { return Ok((false, Some("MISSING".to_string()))) };
        let mut pile = vec![nom.clone()];
        let mut ordre = Vec::new();
        while let Some(n) = pile.pop() {
            if ordre.contains(&n) || c.lock().unwrap().contains(&n) {
                continue;
            }
            ordre.push(n.clone());
            pile.extend(loader.addons[&n].dependencies.iter().filter_map(|d| t(d)));
        }
        for n in ordre.into_iter().rev() {
            quest3d_lua::interface_moderne::executer_l_addon(lua, &loader.addons[&n], &lire)?;
            c.lock().unwrap().insert(n.clone());
            let arg = quest3d_lua::mlua::Value::String(lua.create_string(&n)?);
            if let Err(e) = quest3d_lua::engine::diffuser_un_evenement(lua, &dispatcher, "ADDON_LOADED", quest3d_lua::mlua::MultiValue::from_vec(vec![arg])) {
                bevy::log::warn!("[cata] ADDON_LOADED {n} : {e}");
            }
        }
        Ok((true, None))
    })?;
    let est_charge = lua.create_function(move |_, nom: String| Ok(trouver(&nom).is_some_and(|n| charges.lock().unwrap().contains(&n))))?;
    let g = lua.globals();
    let c_addons: quest3d_lua::mlua::Table = match g.get::<Option<quest3d_lua::mlua::Table>>("C_AddOns")? {
        Some(t) => t,
        None => lua.create_table()?,
    };
    c_addons.set("LoadAddOn", charger.clone())?;
    c_addons.set("IsAddOnLoaded", est_charge.clone())?;
    g.set("C_AddOns", c_addons)?;
    g.set("LoadAddOn", charger)?;
    g.set("IsAddOnLoaded", est_charge)?;
    Ok(())
}

/// TSK-1348 : atlas de l'interface 4.4 (`UiTextureAtlas*` du client), lus une fois pour l'avant-jeu et le jeu.
#[cfg(feature = "cata")]
type TableDesAtlas = std::collections::HashMap<String, (u32, f32, f32, f32, f32, u32, u32)>;

/// TSK-1348 : `Texture:SetAtlas`, `GetAtlas` et `C_Texture.GetAtlasInfo` servis par les tables du client. Avant, `SetAtlas`
/// etait un bouchon muet (methode de secours) : icones de role, cases a cocher et tout attribut `atlas=` des XML 4.4
/// restaient vides.
#[cfg(feature = "cata")]
fn installer_les_atlas(lua: &quest3d_lua::mlua::Lua, lire: &quest3d_lua::interface_moderne::Lecteur) -> quest3d_lua::mlua::Result<()> {
    static ATLAS: std::sync::OnceLock<std::sync::Arc<TableDesAtlas>> = std::sync::OnceLock::new();
    let table = ATLAS
        .get_or_init(|| {
            let t = quest3d_donnees_cata::dbc_cata::atlas_de_l_interface(|n| lire(&format!("DBFilesClient\\{n}.db2")));
            bevy::log::info!("[cata] atlas de l'interface : {}", t.len());
            std::sync::Arc::new(t)
        })
        .clone();
    let f = lua.create_function(move |lua, nom: Option<String>| {
        use quest3d_lua::mlua::IntoLuaMulti;
        match nom.and_then(|n| table.get(&n.to_lowercase()).copied()) {
            Some(v) => v.into_lua_multi(lua),
            None => Ok(quest3d_lua::mlua::MultiValue::new()),
        }
    })?;
    lua.globals().set("__atlas", f)?;
    lua.load(
        r#"
        local secours = __QUEST3D_METHODES_DE_SECOURS__
        local function poser(self, nom, taille)
            local fdid, g, d, h, b, l, ht = nil
            if type(nom) == "string" then
                local info = { __atlas(nom) }
                fdid, g, d, h, b, l, ht = info[1], info[2], info[3], info[4], info[5], info[6], info[7]
            end
            if not fdid then return false end
            rawset(self, "__atlas", nom)
            if self.SetTexture then self:SetTexture(fdid) end
            if self.SetTexCoord then self:SetTexCoord(g, d, h, b) end
            if taille and self.SetSize then self:SetSize(l, ht) end
            return true
        end
        if secours then
            secours.SetAtlas = poser
            secours.GetAtlas = function(self) return rawget(self, "__atlas") end
        end
        C_Texture = C_Texture or {}
        C_Texture.GetAtlasInfo = function(nom)
            if type(nom) ~= "string" then return nil end
            local fdid, g, d, h, b, l, ht = __atlas(nom)
            if not fdid then return nil end
            return { width = l, height = ht, leftTexCoord = g, rightTexCoord = d, topTexCoord = h, bottomTexCoord = b,
                file = fdid, filename = "fdid:" .. fdid, tilesHorizontally = false, tilesVertically = false }
        end
        "#,
    )
    .set_name("@atlas_cata")
    .exec()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client(version: &str) -> std::path::PathBuf {
        // Un dossier par appel : les tests tournent en parallele et reecriraient le meme `.build.info`.
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let d = quest3d_plateforme::env::temp_dir().join(format!("quest3d-cata-{}-{n}-{version}", std::process::id()));
        quest3d_plateforme::fs::create_dir_all(&d).unwrap();
        quest3d_plateforme::fs::write(d.join(".build.info"), format!("Branch!STRING:0|Active!DEC:1|Version!STRING:0\nus|1|{version}\n")).unwrap();
        d
    }

    #[cfg(feature = "cata")]
    #[test]
    fn le_protocole_suit_le_choix_puis_la_sauvegarde_puis_la_detection() {
        let cata = client("4.4.2.60895");
        let autre = client("5.5.0.62000");
        // WotLK par defaut, avec ou sans client non 4.4.x.
        assert_eq!(choisir_le_protocole(None, None, None), PROTOCOLE_3_3_5);
        assert_eq!(choisir_le_protocole(None, None, Some(&autre)), PROTOCOLE_3_3_5);
        assert_eq!(choisir_le_protocole(None, None, Some(Path::new("/inexistant"))), PROTOCOLE_3_3_5);
        // Detection d'un client 4.4.x.
        assert_eq!(choisir_le_protocole(None, None, Some(&cata)), PROTOCOLE_4_4_2);
        // La sauvegarde (choix de l'ecran de connexion) passe avant la detection, l'environnement avant la sauvegarde.
        assert_eq!(choisir_le_protocole(None, Some("3.3.5"), Some(&cata)), PROTOCOLE_3_3_5);
        assert_eq!(choisir_le_protocole(Some("4.4.2"), Some("3.3.5"), None), PROTOCOLE_4_4_2);
        assert_eq!(choisir_le_protocole(Some("n'importe quoi"), Some("4.4.2"), None), PROTOCOLE_4_4_2);
        assert_eq!(choisir_le_protocole(Some(" 3.3.5 "), None, Some(&cata)), PROTOCOLE_3_3_5);
    }

    #[test]
    fn le_backend_suit_le_client_et_le_mode_explicite() {
        let cata = client("4.4.2.60895");
        let autre = client("5.5.0.62000");
        assert_eq!(mode_casc(None, None), ModeCasc::Derriere, "WotLK : inchange");
        assert_eq!(mode_casc(None, Some(&autre)), ModeCasc::Derriere);
        assert_eq!(mode_casc(Some(""), Some(&autre)), ModeCasc::Derriere);
        assert_eq!(mode_casc(None, Some(&cata)), ModeCasc::Seul);
        assert_eq!(mode_casc(Some("devant"), Some(&cata)), ModeCasc::Devant);
        assert_eq!(mode_casc(Some("derriere"), Some(&cata)), ModeCasc::Derriere);
        assert!(est_un_client_cata(&cata) && !est_un_client_cata(&autre));
    }

    #[cfg(feature = "cata")]
    /// Monte l'interface 4.4 (avant-jeu si `glue`, sinon jeu) et rend son bilan ; rapport dans la variable `rapport`.
    fn monter_et_rapporter(moteur: &quest3d_lua::LuaEngine, d: &str, glue: bool, rapport_env: &str) -> (Vec<String>, usize, Vec<String>, Vec<String>, usize, quest3d_lua::interface_moderne::SocleInstalle) {
        use quest3d_lua::interface_moderne::Lecteur;
        let set = std::sync::Arc::new(quest3d_donnees_cata::ouvrir(Path::new(d)).unwrap());
        let lire: Lecteur = std::sync::Arc::new(move |n: &str| set.read(n));
        let interface = monter_l_interface(moteur, Path::new(d), &lire, glue).unwrap();
        let installe = interface.socle;
        let ordre: Vec<String> = interface.bilans.iter().map(|(n, _)| n.clone()).collect();
        let mut rapport = format!("{} addons decouverts ; {} : {}\nsocle : {installe:?}\n", interface.addons, if glue { "avant-jeu" } else { "jeu" }, ordre.join(", "));
        let (mut fichiers, mut introuvables, mut erreurs) = (0, Vec::new(), Vec::new());
        for (n, b) in interface.bilans {
            rapport += &format!("{n} : {} fichiers, {} introuvables, {} erreurs\n", b.fichiers, b.introuvables.len(), b.erreurs.len());
            fichiers += b.fichiers;
            introuvables.extend(b.introuvables);
            erreurs.extend(b.erreurs);
        }
        let mut absents: Vec<String> = erreurs.iter().filter_map(|e| e.split("global 'C_").nth(1)).map(|r| format!("C_{}", r.split('\'').next().unwrap_or(""))).collect();
        absents.sort();
        absents.dedup();
        let onload: usize = moteur.lua.load("return __framexml_onload_echecs and #__framexml_onload_echecs or 0").eval().unwrap();
        rapport += &format!("TOTAL {fichiers} fichiers, {} introuvables, {} erreurs, {onload} OnLoad en echec\nintrouvables : {introuvables:?}\nespaces C_ absents : {absents:?}\n", introuvables.len(), erreurs.len());
        for e in &erreurs {
            rapport += &format!("ERREUR {}\n", e.lines().next().unwrap_or(""));
        }
        // TSK-1281 : les OnLoad en echec et les mixins absents, par cause.
        let details: String = moteur.lua.load(r#"local t = {} ; for _, e in ipairs(__framexml_onload_echecs or {}) do t[#t + 1] = "ONLOAD " .. tostring(e.name) .. " (parent " .. tostring(e.frame.GetParent and e.frame:GetParent() and e.frame:GetParent().GetName and e.frame:GetParent():GetName()) .. ") : " .. tostring(e.err) end ; for _, m in ipairs(__framexml_mixins_absents or {}) do t[#t + 1] = "MIXIN ABSENT " .. m end ; return table.concat(t, "\n")"#).eval().unwrap();
        rapport += &details;
        let absentes: String = moteur.lua.load(r#"local t = {} for k in pairs(__QUEST3D_METHODES_ABSENTES__ or {}) do t[#t+1] = k end table.sort(t) return table.concat(t, " ")"#).eval().unwrap();
        rapport += &format!("\nreglages absents de l'hote (sans effet) : {absentes}");
        let espaces: String = moteur.lua.load(r#"local t = {} for k in pairs(__QUEST3D_ESPACES_ABSENTS__ or {}) do t[#t+1] = k end table.sort(t) return table.concat(t, " ")"#).eval().unwrap();
        rapport += &format!("\nespaces C_ bouchonnes : {espaces}\n");
        // TSK-1295 : les addons de l'ecran qui se chargeraient mais sont ecartes, et pourquoi (dependance absente...).
        {
            use quest3d_lua::interface_moderne::*;
            let loader = decouvrir(SAVEURS_CATA, TYPE_DE_JEU_CATA, &lire);
            for n in &loader.load_order {
                let i = &loader.addons[n];
                if se_charge(i, glue, TYPE_DE_JEU_CATA) && !i.load_on_demand && !ordre.contains(n) {
                    rapport += &format!("\nECARTE {n} : {:?}", loader.plan_de_chargement(n).err());
                }
            }
        }
        rapport.push('\n');
        println!("{rapport}");
        if let Ok(f) = std::env::var(rapport_env) {
            std::fs::write(f, &rapport).unwrap();
        }
        (ordre, fichiers, introuvables, erreurs, onload, installe)
    }

    #[cfg(feature = "cata")]
    /// TSK-1295 (lot 0b, mesure) : l'interface de JEU 4.4 (addons `AllowLoad: Game`) montee en memoire depuis le
    /// CASC ; rapport dans `QUEST3D_RAPPORT_TSK1295`. Plafonds poses a la mesure pour ne pas regresser.
    #[test]
    fn tsk1295_l_interface_de_jeu_cata_se_monte_en_memoire() {
        let Some(d) = quest3d_donnees_cata::client_cata_de_test() else { return };
        let moteur = quest3d_lua::LuaEngine::new().unwrap();
        let (ordre, fichiers, introuvables, erreurs, onload, _) = monter_et_rapporter(&moteur, &d, false, "QUEST3D_RAPPORT_TSK1295");
        println!("JEU : {} addons, {fichiers} fichiers, {} introuvables, {} erreurs, {onload} OnLoad en echec", ordre.len(), introuvables.len(), erreurs.len());
        assert!(ordre.iter().any(|n| n == "Blizzard_UIParent"), "{ordre:?}");
    }

    #[cfg(feature = "cata")]
    /// TSK-1280 : l'avant-jeu 4.4 de Blizzard, lu en memoire dans le seul client Cata, s'execute dans l'hote Lua.
    /// Rapport (fichiers, introuvables, erreurs, espaces C_* absents) dans `QUEST3D_RAPPORT_TSK1280` si defini.
    #[test]
    fn tsk1280_l_avant_jeu_cata_s_execute_en_memoire_depuis_le_casc() {
        let Some(d) = quest3d_donnees_cata::client_cata_de_test() else { return };
        let moteur = quest3d_lua::LuaEngine::new().unwrap();
        let (ordre, fichiers, introuvables, erreurs, onload, installe) = monter_et_rapporter(&moteur, &d, true, "QUEST3D_RAPPORT_TSK1280");
        for a in ["Blizzard_SharedXMLBase", "Blizzard_SharedXML", "Blizzard_GlueXMLBase", "Blizzard_GlueXML"] {
            assert!(ordre.iter().any(|n| n == a), "{a} absent de l'avant-jeu : {ordre:?}");
        }
        assert!(fichiers > 200, "{fichiers} fichiers");
        assert!(introuvables.len() <= 3, "fichiers d'interface introuvables : {introuvables:?}");
        // TSK-1282 : le socle vient du client (doc d'API, DB2), et l'avant-jeu ne bute plus sur lui.
        assert!(installe.enums >= 400 && installe.constantes >= 15 && installe.chaines > 10_000 && installe.couleurs > 100, "{installe:?}");
        let (tank, okay, r): (i64, String, f64) = moteur.lua.load("return Enum.LFGRole.Tank, OKAY, select(1, HIGHLIGHT_FONT_COLOR:GetRGB())").eval().unwrap();
        assert!(tank == 0 && !okay.is_empty() && r > 0.9, "{tank} {okay} {r}");
        // Plafonds (2026-11-17 : 0 erreur, 13 OnLoad en echec, surtout C_Login/C_CharacterCreation de TSK-1283).
        assert!(erreurs.is_empty(), "erreurs de chargement : {erreurs:?}");
        assert!(onload <= 6, "{onload} OnLoad en echec");
    }

    #[cfg(feature = "cata")]
    /// TSK-1283 : l'avant-jeu 4.4 reel suit les evenements de l'hote : ecran de connexion, connexion (intention
    /// `pending_login` avec le mot de passe de la zone de saisie), liste des personnages, Enter World.
    #[test]
    fn tsk1283_l_avant_jeu_cata_va_de_la_connexion_a_l_entree_en_jeu() {
        let Some(d) = quest3d_donnees_cata::client_cata_de_test() else { return };
        let set = std::sync::Arc::new(quest3d_donnees_cata::ouvrir(Path::new(&d)).unwrap());
        let lire: quest3d_lua::interface_moderne::Lecteur = std::sync::Arc::new(move |n: &str| set.read(n));
        let moteur = quest3d_lua::LuaEngine::new().unwrap();
        monter_l_interface(&moteur, Path::new(&d), &lire, true).unwrap();
        let lua = &moteur.lua;
        // Joueur deja venu : avertissement de photosensibilite et cinematique d'introduction deja vus (sinon,
        // comme le client, ces ecrans plein ecran passent d'abord).
        lua.load(r#"SetCVar("showPhotosensitivityWarning", LE_EXPANSION_LEVEL_CURRENT) ; SetCVar("playIntroMovie", GetClientDisplayExpansionLevel() + 1)"#).exec().unwrap();
        for e in ["FRAMES_LOADED", "SCREEN_FIRST_DISPLAYED", "LOGIN_STATE_CHANGED"] {
            moteur.fire_event(e, &[]).unwrap();
        }
        let (ecran, visible): (Option<String>, bool) = lua.load("return GlueParent_GetCurrentScreen(), AccountLogin:IsShown()").eval().unwrap();
        let ecran = ecran.unwrap_or_default();
        assert_eq!((ecran.as_str(), visible), ("login", true), "ecran de connexion");
        // Saisie puis clic sur Connexion, comme le joueur.
        lua.load(r#"AccountLogin.UI.AccountEditBox:SetText("qatest@admin.com") ; AccountLogin.UI.PasswordEditBox:SetText("secret") ; AccountLogin_Login()"#).exec().unwrap();
        assert_eq!(moteur.state.write().pending_login.take(), Some(("qatest@admin.com".into(), "secret".into())));
        // L'hote recoit la liste : etat connecte, LOGIN_STATE_CHANGED, puis CHARACTER_LIST_UPDATE(1).
        moteur.state.write().characters = vec![quest3d_lua::state::CharacterSelectData { name: "Lulu".into(), race: "Humain".into(), class: "Mage".into(), race_id: 1, class_id: 8, level: 12, zone: "Elwynn".into(), guid: 7, ..Default::default() }];
        lua.load("__QUEST3D_LOGIN__.connecte = true").exec().unwrap();
        moteur.fire_event("LOGIN_STATE_CHANGED", &[]).unwrap();
        moteur.fire_event_with_values("CHARACTER_LIST_UPDATE", quest3d_lua::mlua::MultiValue::from_vec(vec![quest3d_lua::mlua::Value::Integer(1)])).unwrap();
        let (ecran, nom): (String, String) = lua.load("return GlueParent_GetCurrentScreen(), CharSelectCharacterName and CharSelectCharacterName:GetText() or ''").eval().unwrap();
        assert_eq!(ecran, "charselect");
        assert_eq!(nom, "Lulu", "nom du personnage selectionne");
        let actif: bool = lua.load("return CharSelectEnterWorldButton:IsEnabled() and CharSelectEnterWorldButton:IsShown()").eval().unwrap();
        assert!(actif, "bouton Enter World actif");
        lua.load("CharSelectEnterWorldButton:Click()").exec().unwrap();
        assert!(moteur.state.read().pending_enter_world, "Enter World");
    }

    #[test]
    fn tsk1288_le_client_cata_se_trouve_depuis_son_dossier_parent() {
        let cata = client("4.4.2.60895");
        let parent = cata.parent().unwrap().join(format!("parent-{}", std::process::id()));
        std::fs::create_dir_all(&parent).unwrap();
        let dedans = parent.join("Games");
        let _ = std::fs::rename(&cata, &dedans);
        assert_eq!(dossier_du_client_casc(&parent), Some(dedans.clone()));
        assert_eq!(dossier_du_client_casc(&dedans), Some(dedans));
        assert_eq!(dossier_du_client_casc(Path::new("/inexistant")), None);
        let _ = std::fs::remove_dir_all(&parent);
    }

    #[cfg(feature = "cata")]
    #[test]
    fn le_casc_ne_sert_qu_au_4_4_ou_sur_demande() {
        assert!(!casc_utilise(PROTOCOLE_3_3_5, None));
        assert!(!casc_utilise(PROTOCOLE_3_3_5, Some(" ")));
        assert!(casc_utilise(PROTOCOLE_4_4_2, None));
        assert!(casc_utilise(PROTOCOLE_3_3_5, Some("derriere")));
    }
    #[cfg(feature = "cata")]
    /// Outil de diagnostic : copie les fichiers d'interface 4.4 listes par les TOC dans `QUEST3D_EXTRAIRE_UI`
    /// (dossier hors depot : matériau Blizzard). Sans la variable, ne fait rien.
    #[test]
    fn extraire_l_interface_4_4_pour_lecture() {
        let (Some(d), Ok(sortie)) = (quest3d_donnees_cata::client_cata_de_test(), std::env::var("QUEST3D_EXTRAIRE_UI")) else { return };
        let set = std::sync::Arc::new(quest3d_donnees_cata::ouvrir(std::path::Path::new(&d)).unwrap());
        let lire: quest3d_lua::interface_moderne::Lecteur = std::sync::Arc::new(move |n: &str| set.read(n));
        let loader = quest3d_lua::interface_moderne::decouvrir(quest3d_lua::interface_moderne::SAVEURS_CATA, quest3d_lua::interface_moderne::TYPE_DE_JEU_CATA, &lire);
        let mut n = 0;
        for info in loader.addons.values() {
            let dossier = info.directory.to_string_lossy().into_owned();
            for saveur in quest3d_lua::interface_moderne::SAVEURS_CATA {
                let toc = format!("{dossier}\\{}{saveur}.toc", info.name);
                if let Some(o) = lire(&toc) {
                    let cible = std::path::Path::new(&sortie).join(toc.replace('\\', "/"));
                    std::fs::create_dir_all(cible.parent().unwrap()).unwrap();
                    std::fs::write(cible, o).unwrap();
                }
            }
            for f in &info.files {
                let chemin = format!("{dossier}\\{}", quest3d_lua::interface_moderne::normaliser(f));
                if let Some(o) = lire(&chemin) {
                    let cible = std::path::Path::new(&sortie).join(chemin.replace('\\', "/"));
                    std::fs::create_dir_all(cible.parent().unwrap()).unwrap();
                    std::fs::write(cible, o).unwrap();
                    n += 1;
                }
            }
        }
        println!("{n} fichiers extraits");
    }
}
