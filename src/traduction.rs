//! TSK-978 -- traduction des textes libres du serveur (dialogues, quetes, livres) quand sa langue
//! n'est pas celle du client : cache et glossaire `WTF/traductions.json` (original -> traduit),
//! fournisseur optionnel compatible LibreTranslate (`QUEST3D_TRANSLATE_URL`, cle
//! `QUEST3D_TRANSLATE_KEY`, langue cible `QUEST3D_TRANSLATE_TARGET`, `fr` par defaut) interroge sur un
//! fil ; les textes traduits remplacent ceux de l'etat Lua, l'original reste lisible par
//! `Quest3D_OriginalText(texte)`. Les noms de sorts et de zones viennent deja des DBC de la locale
//! du client ; les objets et PNJ (noms du serveur) passent par le meme cache quand un glossaire les
//! connait.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Mutex;

use bevy::prelude::*;

#[derive(Resource)]
#[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
pub struct Traduction {
    /// 0 arret, 1 glossaire seul, 2 glossaire + service.
    pub mode: u8,
    pub cible: String,
    pub source: String,
    pub cache: HashMap<String, String>,
    pub originaux: HashMap<String, String>,
    pub en_attente: HashSet<String>,
    pub demandes: Option<Sender<String>>,
    pub reponses: Option<Mutex<Receiver<(String, Option<String>)>>>,
    pub charge: bool,
    pub a_ecrire: bool,
}

impl Default for Traduction {
    fn default() -> Self {
        Self {
            mode: 0,
            cible: quest3d_plateforme::env::var("QUEST3D_TRANSLATE_TARGET").unwrap_or_else(|_| "fr".into()),
            source: quest3d_plateforme::env::var("QUEST3D_TRANSLATE_SOURCE").unwrap_or_else(|_| "auto".into()),
            cache: HashMap::new(),
            originaux: HashMap::new(),
            en_attente: HashSet::new(),
            demandes: None,
            reponses: None,
            charge: false,
            a_ecrire: false,
        }
    }
}

pub fn fichier_du_glossaire() -> PathBuf {
    crate::chemins::dossier_des_saved_variables().parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("WTF")).join("traductions.json")
}

pub fn lire_le_glossaire(chemin: &std::path::Path) -> HashMap<String, String> {
    quest3d_plateforme::fs::read_to_string(chemin).ok().and_then(|t| serde_json::from_str::<HashMap<String, String>>(&t).ok()).unwrap_or_default()
}

pub fn ecrire_le_glossaire(chemin: &std::path::Path, cache: &HashMap<String, String>) -> std::io::Result<()> {
    if let Some(p) = chemin.parent() {
        quest3d_plateforme::fs::create_dir_all(p)?;
    }
    let mut tri: Vec<(&String, &String)> = cache.iter().collect();
    tri.sort();
    let objet: serde_json::Map<String, serde_json::Value> = tri.into_iter().map(|(k, v)| (k.clone(), serde_json::Value::String(v.clone()))).collect();
    quest3d_plateforme::fs::write(chemin, serde_json::to_string_pretty(&serde_json::Value::Object(objet)).unwrap_or_default())
}

/// Le corps JSON d'une demande au service (format LibreTranslate).
pub fn corps_de_la_demande(texte: &str, source: &str, cible: &str, cle: Option<&str>) -> serde_json::Value {
    let mut v = serde_json::json!({ "q": texte, "source": source, "target": cible, "format": "text" });
    if let Some(k) = cle {
        v["api_key"] = serde_json::Value::String(k.to_string());
    }
    v
}

/// Le texte traduit d'une reponse (`translatedText`, ou `data.translations[0].translatedText`).
pub fn lire_la_reponse(json: &serde_json::Value) -> Option<String> {
    json.get("translatedText")
        .and_then(|v| v.as_str())
        .or_else(|| json.pointer("/data/translations/0/translatedText").and_then(|v| v.as_str()))
        .map(|s| s.to_string())
        .filter(|s| !s.trim().is_empty())
}

fn fil_de_traduction(reception: Receiver<String>, envoi: Sender<(String, Option<String>)>, url: String, cle: Option<String>, source: String, cible: String) {
    let agent = ureq::AgentBuilder::new().timeout(quest3d_plateforme::time::Duration::from_secs(15)).build();
    for texte in reception {
        let corps = corps_de_la_demande(&texte, &source, &cible, cle.as_deref());
        let resultat = agent.post(&url).set("Content-Type", "application/json").send_string(&corps.to_string()).ok().and_then(|r| r.into_json::<serde_json::Value>().ok()).and_then(|j| lire_la_reponse(&j));
        if resultat.is_none() {
            warn!("[traduction] sans reponse du service pour « {} »", texte.chars().take(40).collect::<String>());
        }
        if envoi.send((texte, resultat)).is_err() {
            break;
        }
    }
}

impl Traduction {
    fn demarrer_le_service(&mut self) {
        if self.demandes.is_some() {
            return;
        }
        let Ok(url) = quest3d_plateforme::env::var("QUEST3D_TRANSLATE_URL") else {
            warn!("[traduction] QUEST3D_TRANSLATE_URL non defini : glossaire seul");
            self.mode = 1;
            return;
        };
        let cle = quest3d_plateforme::env::var("QUEST3D_TRANSLATE_KEY").ok().filter(|k| !k.trim().is_empty());
        let (d_envoi, d_reception) = channel::<String>();
        let (r_envoi, r_reception) = channel::<(String, Option<String>)>();
        let (source, cible) = (self.source.clone(), self.cible.clone());
        if std::thread::Builder::new().name("quest3d-traduction".into()).spawn(move || fil_de_traduction(d_reception, r_envoi, url, cle, source, cible)).is_ok() {
            self.demandes = Some(d_envoi);
            self.reponses = Some(Mutex::new(r_reception));
        }
    }

    /// Le texte a afficher pour `original` : traduction connue, sinon l'original (et une demande).
    pub fn traduire(&mut self, original: &str) -> Option<String> {
        if original.trim().is_empty() || self.originaux.contains_key(original) {
            return None;
        }
        if let Some(t) = self.cache.get(original) {
            return Some(t.clone());
        }
        if self.mode >= 2 && !self.en_attente.contains(original) {
            if let Some(d) = self.demandes.as_ref() {
                if d.send(original.to_string()).is_ok() {
                    self.en_attente.insert(original.to_string());
                }
            }
        }
        None
    }

    fn recolter(&mut self) {
        let Some(r) = self.reponses.as_ref().and_then(|m| m.lock().ok()) else { return };
        let mut recues = Vec::new();
        while let Ok(x) = r.try_recv() {
            recues.push(x);
        }
        drop(r);
        for (original, traduit) in recues {
            self.en_attente.remove(&original);
            if let Some(t) = traduit {
                self.cache.insert(original, t);
                self.a_ecrire = true;
            }
        }
    }
}

/// Chaque trame : glossaire charge, reponses recoltees, textes de l'etat Lua remplaces.
pub fn traduire_system(mut trad: ResMut<Traduction>, lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>, mut trames: Local<u32>) {
    if trad.mode == 0 {
        return;
    }
    if !trad.charge {
        trad.charge = true;
        let g = lire_le_glossaire(&fichier_du_glossaire());
        info!("[traduction] glossaire : {} entrees", g.len());
        trad.cache.extend(g);
    }
    if trad.mode >= 2 {
        trad.demarrer_le_service();
    }
    trad.recolter();
    let Some(rt) = lua_runtime.as_ref() else { return };
    let Ok(engine) = rt.0.read() else { return };
    let mut st = engine.state.write();
    let mut nouveaux_originaux = Vec::new();
    let mut remplacer = |trad: &mut Traduction, texte: &mut String| {
        if let Some(t) = trad.traduire(texte) {
            nouveaux_originaux.push((t.clone(), texte.clone()));
            *texte = t;
        }
    };
    {
        let d = &mut st.dialogue;
        remplacer(&mut trad, &mut d.texte_pnj);
        remplacer(&mut trad, &mut d.texte);
        remplacer(&mut trad, &mut d.objectifs);
        remplacer(&mut trad, &mut d.titre);
    }
    for p in st.livre_pages.iter_mut() {
        remplacer(&mut trad, p);
    }
    for (t, o) in nouveaux_originaux {
        trad.originaux.insert(t.clone(), o.clone());
        st.textes_originaux.insert(t, o);
    }
    *trames = trames.wrapping_add(1);
    if trad.a_ecrire && (*trames).is_multiple_of(300) {
        trad.a_ecrire = false;
        if let Err(e) = ecrire_le_glossaire(&fichier_du_glossaire(), &trad.cache) {
            warn!("[traduction] glossaire non ecrit : {e}");
        }
    }
}

pub struct TraductionPlugin;

impl Plugin for TraductionPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Traduction>().add_systems(Update, traduire_system);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glossaire_cache_et_formats() {
        let dossier = quest3d_plateforme::env::temp_dir().join(format!("quest3d_trad_{}", std::process::id()));
        let f = dossier.join("traductions.json");
        let mut cache = HashMap::new();
        cache.insert("Hello, $N!".to_string(), "Bonjour, $N !".to_string());
        ecrire_le_glossaire(&f, &cache).unwrap();
        assert_eq!(lire_le_glossaire(&f), cache);
        let mut t = Traduction { mode: 1, cache, ..Default::default() };
        assert_eq!(t.traduire("Hello, $N!"), Some("Bonjour, $N !".to_string()));
        assert_eq!(t.traduire("Unknown"), None, "sans service, rien n'est demande");
        assert!(t.en_attente.is_empty());
        let corps = corps_de_la_demande("Hi", "auto", "fr", Some("k"));
        assert_eq!(corps["q"], "Hi");
        assert_eq!(corps["api_key"], "k");
        assert_eq!(lire_la_reponse(&serde_json::json!({ "translatedText": "Salut" })), Some("Salut".into()));
        assert_eq!(lire_la_reponse(&serde_json::json!({ "data": { "translations": [{ "translatedText": "Salut" }] } })), Some("Salut".into()));
        assert_eq!(lire_la_reponse(&serde_json::json!({ "error": "x" })), None);
        let _ = quest3d_plateforme::fs::remove_dir_all(&dossier);
    }
}
