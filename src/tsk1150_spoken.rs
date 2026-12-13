//! TSK-1150 lot 1 : l'addon Spoken (fork `luraku/spoken-wow`, dossier `addons/`) charge sans fenetre
//! apres le FrameXML 3.3.5a de Quest3D, comme en jeu ; la connexion est rejouee et tout ce qui echoue
//! est rapporte. Ignore par defaut :
//! `QUEST3D_SPOKEN_ADDONS=<.../addons> BEVY_ASSET_ROOT=<depot> cargo test --bin quest3d tsk1150 -- --ignored --nocapture`

use quest3d_lua::LuaEngine;

use crate::gui_host::{init_ui_family, UiFamily, FAMILLES_A_LA_DEMANDE};

#[test]
#[ignore = "demande QUEST3D_SPOKEN_ADDONS (clone du fork Spoken)"]
fn tsk1150_spoken_se_charge_apres_le_framexml() {
    let Some(dossier) = quest3d_plateforme::env::var_os("QUEST3D_SPOKEN_ADDONS").map(std::path::PathBuf::from) else { return };
    let engine = LuaEngine::new().unwrap();
    let profil = quest3d_plateforme::env::var("QUEST3D_SPOKEN_PROFIL").unwrap_or_else(|_| "wotlk-stock".into());
    let familles = [
        UiFamily::Bags,
        UiFamily::PlayerFrame,
        UiFamily::TargetFrame,
        UiFamily::CastingBar,
        UiFamily::ActionBars,
        UiFamily::Minimap,
        UiFamily::Chat,
        UiFamily::Quest,
        UiFamily::GameMenu,
    ];
    for f in familles.iter().chain(FAMILLES_A_LA_DEMANDE) {
        if let Err(e) = init_ui_family(&engine, *f, &profil) {
            println!("FRAMEXML {f:?} : {e}");
        }
    }
    // Les erreurs du FrameXML seul ne comptent pas : le gestionnaire est pose apres lui.
    engine
        .lua
        .load("__ERREURS_SPOKEN = {} seterrorhandler(function(m) table.insert(__ERREURS_SPOKEN, tostring(m)) end)")
        .exec()
        .unwrap();
    // Les sons demandes par les addons sont notes (fichier, canal, retours).
    engine
        .lua
        .load("__SONS = {} local origine = PlaySoundFile PlaySoundFile = function(f, c, ...) local r = { origine(f, c, ...) } table.insert(__SONS, tostring(f) .. ' | ' .. tostring(c) .. ' | ' .. tostring(r[1]) .. ',' .. tostring(r[2])) return unpack(r) end")
        .exec()
        .unwrap();
    let sauvegardes = quest3d_plateforme::env::temp_dir().join(format!("quest3d_spoken_sv_{}", std::process::id()));
    let mut charges = engine.charger_les_addons_tiers(&dossier, &sauvegardes);
    // `QUEST3D_SPOKEN_AUDIO` : dossier de paquets de voix (decouverts, charges a la demande par Spoken).
    if let Some(audio) = quest3d_plateforme::env::var_os("QUEST3D_SPOKEN_AUDIO") {
        charges.extend(engine.charger_les_addons_tiers(std::path::Path::new(&audio), &sauvegardes));
    }
    for ev in ["PLAYER_LOGIN", "PLAYER_ENTERING_WORLD", "QUEST_DETAIL", "GOSSIP_SHOW", "ZONE_CHANGED_NEW_AREA"] {
        if let Err(e) = engine.fire_event(ev, &[]) {
            println!("ERREUR {ev} : {e}");
        }
    }
    // `QUEST3D_SPOKEN_QUETE=<id>` : le QuestFrame montre cette quete (detail), puis 6 s de jeu.
    if let Some(id) = quest3d_plateforme::env::var("QUEST3D_SPOKEN_QUETE").ok().and_then(|v| v.parse::<u32>().ok()) {
        engine.state.write().dialogue = quest3d_lua::state::DialogueLua {
            etape: quest3d_lua::state::EtapeDialogue::Detail,
            quete: id,
            titre: "Quete d'essai".into(),
            texte: "Texte d'essai.".into(),
            ..Default::default()
        };
        let _ = engine.lua.load("if QuestFrame then QuestFrame:Show() end").exec();
        if let Err(e) = engine.fire_event("QUEST_DETAIL", &[]) {
            println!("ERREUR QUEST_DETAIL : {e}");
        }
        let mut moteur = engine;
        for _ in 0..60 {
            let _ = moteur.update(0.1);
            let _ = moteur.lua.load("if __QUEST3D_TICK_TIMERS__ then __QUEST3D_TICK_TIMERS__() end").exec();
        }
        let sons: Vec<String> = moteur.lua.load("return __SONS").eval().unwrap();
        println!("== sons demandes ({})", sons.len());
        for son in &sons {
            println!("  {son}");
        }
        let (stop, charge): (bool, bool) = moteur.lua.load("return StopSound ~= nil, (IsAddOnLoaded('SpokenQuestsAudioActed'))").eval().unwrap();
        println!("== StopSound present : {stop} ; paquet de voix charge : {charge}");
        rapport(&moteur, &charges);
        return;
    }
    rapport(&engine, &charges);
}

fn rapport(engine: &LuaEngine, charges: &[String]) {
    let loader = engine.addon_loader.read();
    println!("== charges au demarrage ({}) : {charges:?}", charges.len());
    let refuses: Vec<&String> = loader.addons.iter().filter(|(_, i)| !i.is_loaded && !i.load_on_demand).map(|(n, _)| n).collect();
    println!("== non charges : {refuses:?}");
    println!("== avertissements de chargement ({})", loader.avertissements.len());
    for a in &loader.avertissements {
        println!("  {a}");
    }
    drop(loader);
    let erreurs: Vec<String> = engine.lua.load("return __ERREURS_SPOKEN").eval().unwrap();
    println!("== erreurs Lua ({})", erreurs.len());
    for e in &erreurs {
        // `QUEST3D_SPOKEN_TRACES=1` : message complet (pile comprise).
        if quest3d_plateforme::env::var_os("QUEST3D_SPOKEN_TRACES").is_some() {
            println!("  {e}");
        } else {
            println!("  {}", e.lines().next().unwrap_or(""));
        }
    }
}
