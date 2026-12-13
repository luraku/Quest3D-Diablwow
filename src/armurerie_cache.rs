//! TSK-1032 : cache local de l'armurerie. Pendant le jeu, l'instantane que rend
//! `Quest3DArmory_Snapshot('player')` (addon `Quest3D_Armory`) est ecrit toutes les 30 s
//! et a la sortie du jeu, dans `<config>/quest3d/armurerie/<personnage>.json`. Depuis la
//! selection de personnage, `charger_dans_lua` le remet dans `Quest3DArmory_CacheData`,
//! que `Quest3DArmory_ShowCache` affiche.

use bevy::prelude::*;
use quest3d_lua::mlua::prelude::*;
use serde_json::{Map, Number, Value};
use std::path::{Path, PathBuf};

const PERIODE: f32 = 30.0;
const PROFONDEUR_MAX: usize = 12;

/// Dossier des instantanes (`None` sans dossier de configuration).
pub fn dossier() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("quest3d").join("armurerie"))
}

/// Nom de fichier sur d'un personnage : lettres et chiffres gardes, le reste remplace.
pub fn fichier_du_personnage(dossier: &Path, nom: &str) -> PathBuf {
    let sur: String = nom.chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect();
    dossier.join(format!("{}.json", if sur.is_empty() { "_".to_string() } else { sur }))
}

/// Table Lua -> JSON. Une table aux cles 1..n devient une liste, toute autre un objet (cles
/// en texte). Fonctions, userdata et cycles au-dela de `PROFONDEUR_MAX` sont omis.
pub fn lua_vers_json(v: &LuaValue, profondeur: usize) -> Value {
    match v {
        LuaValue::Nil => Value::Null,
        LuaValue::Boolean(b) => Value::Bool(*b),
        LuaValue::Integer(i) => Value::Number((*i).into()),
        LuaValue::Number(n) => Number::from_f64(*n).map(Value::Number).unwrap_or(Value::Null),
        LuaValue::String(s) => Value::String(s.to_string_lossy().to_string()),
        LuaValue::Table(t) if profondeur < PROFONDEUR_MAX => {
            let n = t.raw_len();
            let paires: Vec<(LuaValue, LuaValue)> = t.clone().pairs::<LuaValue, LuaValue>().flatten().collect();
            if n > 0 && paires.len() == n {
                let mut liste = vec![Value::Null; n];
                for (k, val) in &paires {
                    if let LuaValue::Integer(i) = k {
                        if *i >= 1 && (*i as usize) <= n {
                            liste[*i as usize - 1] = lua_vers_json(val, profondeur + 1);
                        }
                    }
                }
                Value::Array(liste)
            } else {
                let mut objet = Map::new();
                for (k, val) in &paires {
                    let cle = match k {
                        LuaValue::String(s) => s.to_string_lossy().to_string(),
                        LuaValue::Integer(i) => i.to_string(),
                        LuaValue::Number(x) => x.to_string(),
                        _ => continue,
                    };
                    let j = lua_vers_json(val, profondeur + 1);
                    if !j.is_null() {
                        objet.insert(cle, j);
                    }
                }
                Value::Object(objet)
            }
        }
        _ => Value::Null,
    }
}

/// JSON -> valeur Lua. Les cles d'objet qui sont des entiers redeviennent des entiers
/// (emplacements d'objet 1..19, onglets 1..8).
pub fn json_vers_lua(lua: &Lua, v: &Value) -> LuaResult<LuaValue> {
    Ok(match v {
        Value::Null => LuaValue::Nil,
        Value::Bool(b) => LuaValue::Boolean(*b),
        Value::Number(n) => match n.as_i64().and_then(|i| quest3d_lua::mlua::Integer::try_from(i).ok()) {
            Some(i) => LuaValue::Integer(i),
            None => LuaValue::Number(n.as_f64().unwrap_or(0.0)),
        },
        Value::String(s) => LuaValue::String(lua.create_string(s)?),
        Value::Array(liste) => {
            let t = lua.create_table()?;
            for (i, e) in liste.iter().enumerate() {
                t.raw_set(i + 1, json_vers_lua(lua, e)?)?;
            }
            LuaValue::Table(t)
        }
        Value::Object(objet) => {
            let t = lua.create_table()?;
            for (k, e) in objet {
                let val = json_vers_lua(lua, e)?;
                match k.parse::<i64>() {
                    Ok(i) => t.raw_set(i, val)?,
                    Err(_) => t.raw_set(k.as_str(), val)?,
                }
            }
            LuaValue::Table(t)
        }
    })
}

/// Prend l'instantane du joueur et l'ecrit. Rend le chemin ecrit.
pub fn ecrire_l_instantane(lua: &Lua, dossier: &Path) -> Result<PathBuf, String> {
    let snap: LuaFunction = lua.globals().get("Quest3DArmory_Snapshot").map_err(|e| e.to_string())?;
    let valeur: LuaValue = snap.call("player").map_err(|e| e.to_string())?;
    let nom: String = lua.load("return (UnitName and UnitName('player')) or ''").eval().map_err(|e| e.to_string())?;
    if nom.is_empty() {
        return Err("personnage sans nom".into());
    }
    let json = lua_vers_json(&valeur, 0);
    quest3d_plateforme::fs::create_dir_all(dossier).map_err(|e| e.to_string())?;
    let chemin = fichier_du_personnage(dossier, &nom);
    let texte = serde_json::to_string_pretty(&json).map_err(|e| e.to_string())?;
    quest3d_plateforme::fs::write(&chemin, texte).map_err(|e| e.to_string())?;
    Ok(chemin)
}

/// Relit l'instantane d'un personnage dans `Quest3DArmory_CacheData`. `false` s'il n'existe pas.
#[allow(dead_code)] // TSK-1417 : servi seulement par les tests
pub fn charger_dans_lua(lua: &Lua, dossier: &Path, nom: &str) -> Result<bool, String> {
    let chemin = fichier_du_personnage(dossier, nom);
    let Ok(texte) = quest3d_plateforme::fs::read_to_string(&chemin) else { return Ok(false) };
    let json: Value = serde_json::from_str(&texte).map_err(|e| format!("{}: {e}", chemin.display()))?;
    let valeur = json_vers_lua(lua, &json).map_err(|e| e.to_string())?;
    lua.globals().set("Quest3DArmory_CacheData", valeur).map_err(|e| e.to_string())?;
    Ok(true)
}

/// TSK-1032 C05 : a l'ecran de selection, relit l'instantane de chaque personnage de la liste
/// dans `Quest3DArmory_Caches[nom]` (le bouton « Armurerie » y prend celui du personnage choisi).
/// Rend le nombre d'instantanes trouves.
pub fn charger_les_caches(lua: &Lua, dossier: &Path, noms: &[String]) -> Result<usize, String> {
    let caches = lua.create_table().map_err(|e| e.to_string())?;
    let mut trouves = 0;
    for nom in noms {
        let Ok(texte) = quest3d_plateforme::fs::read_to_string(fichier_du_personnage(dossier, nom)) else { continue };
        let json: Value = match serde_json::from_str(&texte) {
            Ok(j) => j,
            Err(e) => {
                warn!("[armurerie] instantane de {nom} illisible : {e}");
                continue;
            }
        };
        caches.raw_set(nom.as_str(), json_vers_lua(lua, &json).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        trouves += 1;
    }
    lua.globals().set("Quest3DArmory_Caches", caches).map_err(|e| e.to_string())?;
    Ok(trouves)
}

fn ecrire_depuis_le_monde(runtime: &crate::gui_bridge::LuaRuntime) {
    let Some(dossier) = dossier() else { return };
    let Ok(engine) = runtime.0.read() else { return };
    let pret = engine.lua.load("return Quest3DArmory_Snapshot ~= nil").eval::<bool>().unwrap_or(false);
    if !pret {
        return;
    }
    if let Err(e) = ecrire_l_instantane(&engine.lua, &dossier) {
        debug!("[armurerie] instantane non ecrit : {e}");
    }
}

/// En jeu, toutes les `PERIODE` secondes.
pub fn instantane_periodique_system(
    time: Res<Time>,
    runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut horloge: Local<f32>,
) {
    *horloge += time.delta_secs();
    if *horloge < PERIODE {
        return;
    }
    *horloge = 0.0;
    if let Some(r) = runtime {
        ecrire_depuis_le_monde(&r);
    }
}

/// A la sortie du jeu (deconnexion, retour a la selection).
pub fn instantane_a_la_sortie_system(runtime: Option<Res<crate::gui_bridge::LuaRuntime>>) {
    if let Some(r) = runtime {
        ecrire_depuis_le_monde(&r);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listes_objets_et_cles_entieres_survivent_a_l_aller_retour() {
        let lua = Lua::new();
        let t: LuaValue = lua
            .load(r#"return { entete = { nom = "Toile", niveau = 60 }, objets = { [16] = { nom = "Epee", qualite = 4 } },
                 listes = { [1] = { { "Force", "34" }, { "Base", nil, true } } }, moyenne = 58.5, f = function() end }"#)
            .eval()
            .unwrap();
        let json = lua_vers_json(&t, 0);
        assert_eq!(json["entete"]["nom"], "Toile");
        assert_eq!(json["objets"]["16"]["qualite"], 4);
        assert!(json.get("f").is_none(), "fonction omise");
        let retour = json_vers_lua(&lua, &json).unwrap();
        lua.globals().set("R", retour).unwrap();
        let (nom, arme, ligne, moyenne): (String, String, String, f64) = lua
            .load("return R.entete.nom, R.objets[16].nom, R.listes[1][1][1], R.moyenne")
            .eval()
            .unwrap();
        assert_eq!((nom.as_str(), arme.as_str(), ligne.as_str(), moyenne), ("Toile", "Epee", "Force", 58.5));
    }

    #[test]
    fn un_nom_de_personnage_donne_un_fichier_sur() {
        let d = Path::new("/tmp/x");
        assert_eq!(fichier_du_personnage(d, "Toilé"), d.join("Toilé.json"));
        assert_eq!(fichier_du_personnage(d, "../a b"), d.join("___a_b.json"));
        assert_eq!(fichier_du_personnage(d, ""), d.join("_.json"));
    }
}
