//! TSK-980 -- pilotage des scenarios Lua (`Quest3D_Scenario`, api `scenario.rs`) par le harnais
//! `Etapes` : quand le harnais est au repos, la coroutine est reprise, le geste cede est traduit en
//! `Etape` et joue ; `fin` ou erreur ecrit `logs/scenarios/<nom>.json`. `/scenario <nom>` en jeu,
//! `--scenario-lua <fichier>` en ligne de commande (tous les scenarios du fichier, puis sortie
//! avec le code 1 si l'un a echoue).

use std::path::PathBuf;

use bevy::prelude::*;

use crate::harnais_etapes::{Etape, EtapesDuScenario};

pub struct ScenarioEnCours {
    pub nom: String,
    pub debut: f64,
    pub gestes: Vec<String>,
}

#[derive(Resource, Default)]
pub struct ScenarioLua {
    /// Fichier de la ligne de commande, charge une fois en jeu.
    pub fichier: Option<PathBuf>,
    pub quitter_a_la_fin: bool,
    pub en_cours: Option<ScenarioEnCours>,
    pub file_d_attente: Vec<String>,
    pub echecs: u32,
    pub joues: u32,
}

#[derive(serde::Serialize)]
pub struct Rapport {
    pub nom: String,
    pub ok: bool,
    pub gestes: Vec<String>,
    pub erreur: Option<String>,
    pub duree_s: f64,
}

pub fn dossier_des_rapports() -> PathBuf {
    crate::chemins::dossier_des_logs().join("scenarios")
}

fn ecrire_le_rapport(r: &Rapport) -> Option<PathBuf> {
    let d = dossier_des_rapports();
    quest3d_plateforme::fs::create_dir_all(&d).ok()?;
    let nom_sur: String = r.nom.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    let f = d.join(format!("{nom_sur}.json"));
    quest3d_plateforme::fs::write(&f, serde_json::to_string_pretty(r).ok()?).ok()?;
    Some(f)
}

fn dire(chat: &mut Option<ResMut<crate::chat_ui::ChatLog>>, texte: &str) {
    info!("[scenario] {texte}");
    if let Some(c) = chat.as_deref_mut() {
        c.push_system(&format!("Scenario : {texte}"));
    }
}

/// Lance `nom` (coroutine Lua) et met le harnais en pilotage.
fn demarrer(engine: &quest3d_lua::LuaEngine, scenario: &mut ScenarioLua, etapes: &mut EtapesDuScenario, nom: &str, maintenant: f64) -> Result<(), String> {
    let f: quest3d_lua::mlua::Function = engine.lua.globals().get("Quest3D_Scenario_Start").map_err(|e| e.to_string())?;
    let (ok, raison): (bool, String) = f.call(nom.to_string()).map_err(|e| e.to_string())?;
    if !ok {
        return Err(raison);
    }
    etapes.actif = true;
    etapes.pilote = true;
    etapes.au_repos = true;
    etapes.erreur = None;
    scenario.en_cours = Some(ScenarioEnCours { nom: nom.to_string(), debut: maintenant, gestes: Vec::new() });
    Ok(())
}

/// `/scenario <nom>|stop` (intentions `scenario`) et chargement du fichier de la ligne de commande.
pub fn commandes_scenario_system(
    time: Res<Time<Real>>,
    etat: Option<Res<State<crate::AppState>>>,
    mut scenario: ResMut<ScenarioLua>,
    mut etapes: ResMut<EtapesDuScenario>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut chat: Option<ResMut<crate::chat_ui::ChatLog>>,
) {
    let Some(rt) = lua_runtime.as_ref() else { return };
    let Ok(engine) = rt.0.read() else { return };
    let maintenant = time.elapsed_secs_f64();
    // Fichier de la ligne de commande, une fois en jeu.
    if let Some(fichier) = scenario.fichier.clone() {
        if etat.as_ref().is_some_and(|e| *e.get() == crate::AppState::InGame) {
            scenario.fichier = None;
            match quest3d_plateforme::fs::read_to_string(&fichier) {
                Ok(code) => {
                    if let Err(e) = engine.lua.load(&code).set_name(fichier.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()).exec() {
                        dire(&mut chat, &format!("{} illisible : {e}", fichier.display()));
                        scenario.echecs += 1;
                    } else {
                        let noms: Vec<String> = engine.lua.globals().get::<quest3d_lua::mlua::Function>("Quest3D_Scenario_List").and_then(|f| f.call(())).unwrap_or_default();
                        dire(&mut chat, &format!("{} : {} scenario(s)", fichier.display(), noms.len()));
                        scenario.file_d_attente = noms;
                    }
                }
                Err(e) => {
                    dire(&mut chat, &format!("{} : {e}", fichier.display()));
                    scenario.echecs += 1;
                }
            }
        }
    }
    let mut ordres = Vec::new();
    engine.state.write().intentions_quest3d.retain(|(c, a)| {
        if c == "scenario" {
            ordres.push(a.clone());
            false
        } else {
            true
        }
    });
    for ordre in ordres {
        if ordre == "stop" {
            if scenario.en_cours.take().is_some() {
                let _ = engine.lua.globals().get::<quest3d_lua::mlua::Function>("Quest3D_Scenario_Abort").and_then(|f| f.call::<()>(()));
                etapes.pilote = false;
                dire(&mut chat, "scenario interrompu");
            }
            continue;
        }
        if scenario.en_cours.is_some() {
            dire(&mut chat, "un scenario est deja en cours (/scenario stop)");
            continue;
        }
        match demarrer(&engine, &mut scenario, &mut etapes, &ordre, maintenant) {
            Ok(()) => dire(&mut chat, &format!("{ordre} : debut")),
            Err(e) => dire(&mut chat, &e),
        }
    }
    // File de la ligne de commande.
    if scenario.en_cours.is_none() && !scenario.file_d_attente.is_empty() {
        let nom = scenario.file_d_attente.remove(0);
        if let Err(e) = demarrer(&engine, &mut scenario, &mut etapes, &nom, maintenant) {
            dire(&mut chat, &e);
            scenario.echecs += 1;
        }
    }
}

/// Reprend la coroutine quand le harnais est au repos ; termine et rapporte.
pub fn piloter_le_scenario_system(
    time: Res<Time<Real>>,
    mut scenario: ResMut<ScenarioLua>,
    mut etapes: ResMut<EtapesDuScenario>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut chat: Option<ResMut<crate::chat_ui::ChatLog>>,
    mut exit: MessageWriter<AppExit>,
) {
    if scenario.en_cours.is_none() {
        if scenario.quitter_a_la_fin && scenario.fichier.is_none() && scenario.file_d_attente.is_empty() && scenario.joues + scenario.echecs > 0 {
            info!("[scenario] {} joue(s), {} echec(s) : sortie", scenario.joues, scenario.echecs);
            exit.write(if scenario.echecs > 0 { AppExit::from_code(1) } else { AppExit::Success });
            scenario.quitter_a_la_fin = false;
        }
        return;
    }
    let Some(rt) = lua_runtime.as_ref() else { return };
    let Ok(engine) = rt.0.read() else { return };
    let maintenant = time.elapsed_secs_f64();
    let mut terminer = |scenario: &mut ScenarioLua, etapes: &mut EtapesDuScenario, erreur: Option<String>| {
        let Some(s) = scenario.en_cours.take() else { return };
        etapes.pilote = false;
        let rapport = Rapport { nom: s.nom.clone(), ok: erreur.is_none(), gestes: s.gestes, erreur: erreur.clone(), duree_s: maintenant - s.debut };
        let fichier = ecrire_le_rapport(&rapport);
        match erreur {
            None => {
                scenario.joues += 1;
                dire(&mut chat, &format!("{} : reussi ({} gestes, {:.1} s){}", s.nom, rapport.gestes.len(), rapport.duree_s, fichier.map(|f| format!(", rapport {}", f.display())).unwrap_or_default()));
            }
            Some(e) => {
                scenario.echecs += 1;
                dire(&mut chat, &format!("{} : ECHEC apres {} gestes : {e}", s.nom, rapport.gestes.len()));
            }
        }
    };
    if let Some(e) = etapes.erreur.take() {
        let _ = engine.lua.globals().get::<quest3d_lua::mlua::Function>("Quest3D_Scenario_Abort").and_then(|f| f.call::<()>(()));
        terminer(&mut scenario, &mut etapes, Some(e));
        return;
    }
    if !etapes.au_repos {
        return;
    }
    let Ok(pas) = engine.lua.globals().get::<quest3d_lua::mlua::Function>("Quest3D_Scenario_Step") else { return };
    let resultat: Result<(String, Option<quest3d_lua::mlua::Value>), _> = pas.call(());
    match resultat {
        Ok((etat, valeur)) => match etat.as_str() {
            "geste" => {
                let ligne = valeur.and_then(|v| v.to_string().ok()).unwrap_or_default();
                match Etape::lire(&ligne) {
                    Ok(etape) => {
                        if let Some(s) = scenario.en_cours.as_mut() {
                            s.gestes.push(ligne);
                        }
                        etapes.liste.push(etape);
                        etapes.au_repos = false;
                    }
                    Err(e) => terminer(&mut scenario, &mut etapes, Some(format!("geste illisible « {ligne} » : {e}"))),
                }
            }
            "fini" => terminer(&mut scenario, &mut etapes, None),
            "erreur" => terminer(&mut scenario, &mut etapes, Some(valeur.and_then(|v| v.to_string().ok()).unwrap_or_default())),
            _ => terminer(&mut scenario, &mut etapes, Some("coroutine perdue".to_string())),
        },
        Err(e) => terminer(&mut scenario, &mut etapes, Some(e.to_string())),
    }
}

pub struct ScenarioLuaPlugin;

impl Plugin for ScenarioLuaPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ScenarioLua>();
        // Hors harnais E2E, le derouleur de gestes n'est pas monte : on le monte ici.
        let harnais = app.world().get_resource::<crate::test_harness::TestHarnessConfig>().is_some_and(|c| c.enabled);
        if !harnais {
            app.init_resource::<EtapesDuScenario>()
                .init_resource::<crate::harnais_etapes::GesteMonde>()
                .add_systems(
                    Update,
                    (
                        crate::harnais_etapes::derouler_les_etapes_system.before(quest3d_gui::input::gui_input_system),
                        crate::harnais_etapes::gestes_monde_system.after(crate::harnais_etapes::derouler_les_etapes_system),
                    ),
                );
        }
        app.add_systems(Update, (commandes_scenario_system, piloter_le_scenario_system).chain().before(crate::harnais_etapes::derouler_les_etapes_system));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rapport_ecrit_sous_un_nom_sur() {
        quest3d_plateforme::env::set_var("QUEST3D_LOGS_DIR", quest3d_plateforme::env::temp_dir().join(format!("quest3d_sc_{}", std::process::id())).to_string_lossy().to_string());
        let r = Rapport { nom: "sacs/ouvrir".into(), ok: false, gestes: vec!["touche:KeyB".into()], erreur: Some("x".into()), duree_s: 1.5 };
        let f = ecrire_le_rapport(&r).expect("rapport");
        assert!(f.ends_with("sacs_ouvrir.json"), "{}", f.display());
        let lu: serde_json::Value = serde_json::from_str(&quest3d_plateforme::fs::read_to_string(&f).unwrap()).unwrap();
        assert_eq!(lu["ok"], false);
        assert_eq!(lu["gestes"][0], "touche:KeyB");
    }
}
