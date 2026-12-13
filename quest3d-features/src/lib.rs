//! TSK-693 (DEC-039) -- socle des fonctionnalites propres a Quest3D.
//!
//! Une fonctionnalite n'expose que des CVars `quest3d*` : leur description
//! (libelle, panneau, bornes), leur lecture et leur ecriture dans le monde
//! Bevy. Le pont recopie un CVar ecrit par le Lua (panneau d'options, addon)
//! vers la ressource qu'il commande, et persiste la valeur. L'interface est
//! un addon Lua (`Interface/AddOns/Quest3D_Options`) qui se construit depuis
//! `Quest3D_GetFeatureCvars()` : aucune fenetre n'est decrite en Rust.

use std::collections::BTreeMap;
use std::path::PathBuf;

use bevy::prelude::*;
use quest3d_lua::mlua::prelude::*;

/// Forme du controle d'un CVar dans le panneau d'options.
#[derive(Debug, Clone, PartialEq)]
pub enum GenreCvar {
    /// Case a cocher, valeurs « 0 » / « 1 ».
    Booleen,
    /// Glissiere : bornes, pas, libelles affiches aux deux extremites.
    Curseur { min: f32, max: f32, pas: f32, bas: &'static str, haut: &'static str },
}

/// Un CVar de fonctionnalite.
#[derive(Clone)]
pub struct CvarFeature {
    pub nom: &'static str,
    pub libelle: &'static str,
    /// Panneau d'options ou il apparait (« Quest3D », « Musique »...).
    pub panneau: &'static str,
    pub genre: GenreCvar,
    /// Valeur depuis le monde (etat au lancement).
    pub lire: fn(&mut World) -> String,
    /// Applique une valeur au monde.
    pub ecrire: fn(&mut World, &str),
}

/// Registre des CVars de fonctionnalites, dans l'ordre d'affichage.
#[derive(Resource, Default, Clone)]
pub struct FeatureCvarRegistry(pub Vec<CvarFeature>);

impl FeatureCvarRegistry {
    pub fn ajouter(&mut self, cvar: CvarFeature) -> &mut Self {
        self.0.push(cvar);
        self
    }

    pub fn get(&self, nom: &str) -> Option<&CvarFeature> {
        self.0.iter().find(|c| c.nom == nom)
    }
}

/// Valeurs enregistrees (`quest3d/cvars.json`).
pub fn chemin_des_cvars() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("quest3d").join("cvars.json"))
}

pub fn charger(chemin: Option<&std::path::Path>) -> BTreeMap<String, String> {
    chemin
        .and_then(|p| quest3d_plateforme::fs::read_to_string(p).ok())
        .and_then(|d| serde_json::from_str(&d).ok())
        .unwrap_or_default()
}

pub fn enregistrer(chemin: Option<&std::path::Path>, valeurs: &BTreeMap<String, String>) {
    let Some(p) = chemin else { return };
    if let Some(dir) = p.parent() {
        let _ = quest3d_plateforme::fs::create_dir_all(dir);
    }
    if let Ok(json) = serde_json::to_string_pretty(valeurs) {
        let _ = quest3d_plateforme::fs::write(p, json);
    }
}

/// Publie la description du registre au Lua (`Quest3D_GetFeatureCvars()`),
/// dans l'ordre d'affichage : c'est d'elle que l'addon batit ses panneaux.
pub fn publier(lua: &Lua, registre: &FeatureCvarRegistry) -> LuaResult<()> {
    publier_avec_indisponibles(lua, registre, &BTreeMap::new())
}

/// TSK-1160 C02 : comme `publier`, et chaque CVar refuse par la carte ou le binaire porte sa raison
/// (`disabledReason`) : l'addon grise le controle et affiche la raison.
pub fn publier_avec_indisponibles(lua: &Lua, registre: &FeatureCvarRegistry, indisponibles: &BTreeMap<&'static str, &'static str>) -> LuaResult<()> {
    let liste = lua.create_table()?;
    for (i, c) in registre.0.iter().enumerate() {
        let t = lua.create_table()?;
        t.set("name", c.nom)?;
        t.set("text", c.libelle)?;
        t.set("panel", c.panneau)?;
        match &c.genre {
            GenreCvar::Booleen => t.set("kind", "checkbox")?,
            GenreCvar::Curseur { min, max, pas, bas, haut } => {
                t.set("kind", "slider")?;
                t.set("minValue", *min)?;
                t.set("maxValue", *max)?;
                t.set("valueStep", *pas)?;
                t.set("low", *bas)?;
                t.set("high", *haut)?;
            }
        }
        if let Some(raison) = indisponibles.get(c.nom) {
            t.set("disabledReason", *raison)?;
        }
        liste.set(i + 1, t)?;
    }
    let f = lua.create_function(move |_, ()| Ok(liste.clone()))?;
    lua.globals().set("Quest3D_GetFeatureCvars", f)
}

/// Etat du pont entre deux passages.
#[derive(Default)]
pub struct EtatPont {
    pub amorce: bool,
    derniers: BTreeMap<String, String>,
}

fn table_des_cvars(lua: &Lua) -> Option<LuaTable> {
    lua.globals().get::<Option<LuaTable>>("__QUEST3D_CVARS__").ok().flatten()
}

/// Amorce les CVars : valeur enregistree si elle existe (appliquee au
/// monde), valeur du monde sinon.
pub fn amorcer(world: &mut World, lua: &Lua, registre: &FeatureCvarRegistry, enregistrees: &BTreeMap<String, String>, etat: &mut EtatPont) {
    let Some(cvars) = table_des_cvars(lua) else { return };
    for c in &registre.0 {
        let valeur = match enregistrees.get(c.nom) {
            Some(v) => {
                (c.ecrire)(world, v);
                v.clone()
            }
            None => (c.lire)(world),
        };
        let _ = cvars.set(c.nom, valeur.clone());
        etat.derniers.insert(c.nom.to_string(), valeur);
    }
    etat.amorce = true;
}

/// Recopie vers le monde chaque CVar du registre change depuis le dernier
/// passage ; rend les changements (a persister).
pub fn recopier(world: &mut World, lua: &Lua, registre: &FeatureCvarRegistry, etat: &mut EtatPont) -> Vec<(String, String)> {
    let Some(cvars) = table_des_cvars(lua) else { return Vec::new() };
    let mut changes = Vec::new();
    for c in &registre.0 {
        let valeur = cvars.get::<Option<String>>(c.nom).ok().flatten().unwrap_or_default();
        if etat.derniers.get(c.nom) == Some(&valeur) {
            continue;
        }
        (c.ecrire)(world, &valeur);
        etat.derniers.insert(c.nom.to_string(), valeur.clone());
        changes.push((c.nom.to_string(), valeur));
    }
    changes
}

/// Lecture tolerante d'un nombre de CVar.
pub fn nombre(v: &str) -> Option<f32> {
    v.trim().parse::<f32>().ok()
}

/// Lecture d'un booleen de CVar (« 1 »).
pub fn vrai(v: &str) -> bool {
    v.trim() == "1"
}

pub fn texte_booleen(b: bool) -> String {
    if b { "1" } else { "0" }.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Resource, Default)]
    struct Distance(i32);
    #[derive(Resource, Default)]
    struct Ombres(bool);

    fn registre() -> FeatureCvarRegistry {
        let mut r = FeatureCvarRegistry::default();
        r.ajouter(CvarFeature {
            nom: "quest3dViewDistance",
            libelle: "Distance",
            panneau: "Quest3D",
            genre: GenreCvar::Curseur { min: 1.0, max: 8.0, pas: 1.0, bas: "1", haut: "8" },
            lire: |w| w.resource::<Distance>().0.to_string(),
            ecrire: |w, v| {
                if let Some(n) = nombre(v) {
                    w.resource_mut::<Distance>().0 = n as i32;
                }
            },
        })
        .ajouter(CvarFeature {
            nom: "quest3dShadows",
            libelle: "Ombres",
            panneau: "Quest3D",
            genre: GenreCvar::Booleen,
            lire: |w| texte_booleen(w.resource::<Ombres>().0),
            ecrire: |w, v| w.resource_mut::<Ombres>().0 = vrai(v),
        });
        r
    }

    fn monde() -> World {
        let mut w = World::new();
        w.insert_resource(Distance(3));
        w.insert_resource(Ombres(true));
        w
    }

    /// S01 : amorce depuis le monde, ecriture Lua -> ressource, seul le CVar
    /// change est recopie ; description publiee au Lua.
    #[test]
    fn un_cvar_ecrit_par_le_lua_atteint_sa_ressource() {
        let engine = quest3d_lua::LuaEngine::new().unwrap();
        let r = registre();
        let mut w = monde();
        let mut etat = EtatPont::default();
        amorcer(&mut w, &engine.lua, &r, &BTreeMap::new(), &mut etat);
        let lu: String = engine.lua.load("return GetCVar('quest3dViewDistance') .. GetCVar('quest3dShadows')").eval().unwrap();
        assert_eq!(lu, "31");
        engine.lua.load("SetCVar('quest3dViewDistance', '6')").exec().unwrap();
        let changes = recopier(&mut w, &engine.lua, &r, &mut etat);
        assert_eq!(changes, vec![("quest3dViewDistance".into(), "6".into())]);
        assert_eq!(w.resource::<Distance>().0, 6);
        assert!(recopier(&mut w, &engine.lua, &r, &mut etat).is_empty());

        publier(&engine.lua, &r).unwrap();
        let d: String = engine
            .lua
            .load("local t = Quest3D_GetFeatureCvars() return #t .. t[1].kind .. t[1].maxValue .. t[2].kind")
            .eval()
            .unwrap();
        assert_eq!(d, "2slider8checkbox");
    }

    /// Redemarrage : la valeur enregistree l'emporte et s'applique au monde.
    #[test]
    fn une_valeur_enregistree_est_relue_au_demarrage() {
        let dossier = quest3d_plateforme::env::temp_dir().join(format!("q3d-cvars-{}", std::process::id()));
        let chemin = dossier.join("cvars.json");
        enregistrer(Some(&chemin), &BTreeMap::from([("quest3dShadows".to_string(), "0".to_string())]));
        let engine = quest3d_lua::LuaEngine::new().unwrap();
        let mut w = monde();
        let mut etat = EtatPont::default();
        amorcer(&mut w, &engine.lua, &registre(), &charger(Some(&chemin)), &mut etat);
        assert!(!w.resource::<Ombres>().0);
        let lu: String = engine.lua.load("return GetCVar('quest3dShadows')").eval().unwrap();
        assert_eq!(lu, "0");
        let _ = quest3d_plateforme::fs::remove_dir_all(dossier);
    }
}
