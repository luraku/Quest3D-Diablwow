//! TSK-1419 : mesure, sans fenetre, de la memoire Lua et des instructions du FrameXML 3.3.5a reel
//! (pack compile depuis `QUEST3D_MPQ_CLIENT`), pour fixer le plafond memoire et les budgets
//! d'instructions avec une marge mesuree ; puis verification que le FrameXML se charge et tourne
//! sous les budgets par defaut, et mesure du surcout du crochet sur `update()`.
//! `QUEST3D_MPQ_CLIENT=<Data> BEVY_ASSET_ROOT=<depot> cargo test --bin quest3d tsk1419 -- --nocapture --test-threads=1`

use quest3d_lua::budget::{self, GenreEntree, ReglagesBudget};
use quest3d_lua::LuaEngine;

use crate::gui_host::{init_glue_lua, init_ui_family, UiFamily, FAMILLES_A_LA_DEMANDE};

const PROFIL: &str = "wotlk-stock";

/// Familles montees en jeu, dans l'ordre de `montage_lua.rs`.
fn familles_du_jeu() -> Vec<UiFamily> {
    let mut v = vec![
        UiFamily::Bags,
        UiFamily::PlayerFrame,
        UiFamily::TargetFrame,
        UiFamily::CastingBar,
        UiFamily::ActionBars,
        UiFamily::VideoOptions,
        UiFamily::Character,
        UiFamily::Talents,
    ];
    v.extend(FAMILLES_A_LA_DEMANDE.iter().copied());
    v.push(UiFamily::Chat);
    v
}

fn mio(octets: usize) -> f64 {
    octets as f64 / (1024.0 * 1024.0)
}

/// Memoire apres un ramassage complet.
fn memoire_vive(engine: &LuaEngine) -> usize {
    let _ = engine.lua.gc_collect();
    let _ = engine.lua.gc_collect();
    engine.lua.used_memory()
}

fn mesurer_sans_interrompre(engine: &LuaEngine) {
    budget::installer(&engine.lua, &ReglagesBudget { instructions_script: u64::MAX, instructions_chargement: u64::MAX, ..ReglagesBudget::aucun() }).unwrap();
}

fn poser_le_joueur(engine: &LuaEngine) {
    let mut s = engine.state.write();
    s.player.exists = true;
    s.player.name = "Testeur".into();
    s.player.class_name = "WARRIOR".into();
    s.player.class_id = 1;
    s.player.race_name = "Human".into();
    s.player.race_id = 1;
    s.player.level = 80;
}

/// Evenements typiques d'une entree en jeu puis d'une seconde de combat.
const EVENEMENTS: &[(&str, &[&str])] = &[
    ("VARIABLES_LOADED", &[]),
    ("PLAYER_LOGIN", &[]),
    ("PLAYER_ENTERING_WORLD", &[]),
    ("UPDATE_BINDINGS", &[]),
    ("ACTIONBAR_SLOT_CHANGED", &["1"]),
    ("BAG_UPDATE", &["0"]),
    ("PLAYER_TARGET_CHANGED", &[]),
    ("UNIT_HEALTH", &["player"]),
    ("UNIT_AURA", &["player"]),
    ("UNIT_SPELLCAST_START", &["player"]),
    ("ACTIONBAR_UPDATE_COOLDOWN", &[]),
    ("CHAT_MSG_SAY", &["Bonjour", "Testeur", "", "", "Testeur"]),
    ("QUEST_LOG_UPDATE", &[]),
    ("ZONE_CHANGED_NEW_AREA", &[]),
];

#[test]
fn tsk1419_mesure_de_la_memoire_et_des_instructions_du_framexml() {
    if !crate::chemins::pack_compile_present() {
        eprintln!("pack FrameXML compile absent (QUEST3D_MPQ_CLIENT) : test ignore");
        return;
    }
    // --- Avant-jeu (GlueXML), moteur a part comme en jeu.
    let glue = LuaEngine::new().unwrap();
    mesurer_sans_interrompre(&glue);
    let vide = memoire_vive(&glue);
    let debut = std::time::Instant::now();
    init_glue_lua(&glue, PROFIL).unwrap();
    let b = budget::budget(&glue.lua).unwrap();
    println!("TSK1419 moteur vide : {:.1} Mio", mio(vide));
    println!(
        "TSK1419 glue : {:.1} Mio apres chargement, {} instructions, {:.0} ms",
        mio(memoire_vive(&glue)),
        b.pic(GenreEntree::Chargement),
        debut.elapsed().as_secs_f64() * 1e3
    );
    drop(glue);

    // --- Jeu : familles FrameXML une par une.
    let mut engine = LuaEngine::new().unwrap();
    mesurer_sans_interrompre(&engine);
    poser_le_joueur(&engine);
    let b = budget::budget(&engine.lua).unwrap();
    let mut pic_famille = (0u64, "");
    let mut total = 0u64;
    let debut = std::time::Instant::now();
    for f in familles_du_jeu() {
        b.remettre_les_pics_a_zero();
        if let Err(e) = init_ui_family(&engine, f, PROFIL) {
            println!("TSK1419 famille {} : {e}", f.as_str());
        }
        let n = b.pic(GenreEntree::Chargement);
        total += n;
        if n > pic_famille.0 {
            pic_famille = (n, f.as_str());
        }
        println!("TSK1419 famille {:<14} {:>12} instructions, memoire {:.1} Mio", f.as_str(), n, mio(engine.lua.used_memory()));
    }
    println!(
        "TSK1419 FrameXML : {total} instructions en tout ({:.0} ms), plus grande famille {} ({})",
        debut.elapsed().as_secs_f64() * 1e3,
        pic_famille.1,
        pic_famille.0
    );
    let apres_chargement = memoire_vive(&engine);
    println!("TSK1419 memoire apres chargement du FrameXML (ramassee) : {:.1} Mio", mio(apres_chargement));

    // --- Evenements typiques : total par evenement (entree exterieure partagee) et pire OnEvent.
    let mut pire_evenement = (0u64, "");
    for (nom, args) in EVENEMENTS {
        b.remettre_les_pics_a_zero();
        let entree = budget::Entree::ouvrir(&engine.lua, GenreEntree::Script);
        let r = engine.fire_event(nom, args);
        drop(entree);
        let n = b.pic(GenreEntree::Script);
        if n > pire_evenement.0 {
            pire_evenement = (n, nom);
        }
        println!("TSK1419 evenement {nom:<26} {n:>10} instructions (tous abonnes){}", if r.is_err() { " (erreur)" } else { "" });
    }
    // --- OnUpdate : 200 trames ; pic = le plus gros OnUpdate isole.
    b.remettre_les_pics_a_zero();
    let _ = engine.lua.load("if GameMenuFrame then GameMenuFrame:Show() end").exec();
    for _ in 0..200 {
        let _ = engine.update(0.016);
    }
    let pic_onupdate = b.pic(GenreEntree::Script);
    let apres_evenements = memoire_vive(&engine);
    let brute = engine.lua.used_memory();
    println!("TSK1419 OnUpdate : plus gros OnUpdate {pic_onupdate} instructions ; pire evenement {} ({})", pire_evenement.1, pire_evenement.0);
    println!("TSK1419 memoire apres evenements et 200 trames : {:.1} Mio (ramassee), {:.1} Mio (brute)", mio(apres_evenements), mio(brute));

    // --- Marges des budgets par defaut.
    let defaut = ReglagesBudget::default();
    println!(
        "TSK1419 marges : memoire x{:.0}, chargement x{:.0} (plus grande famille), script x{:.0} (pire evenement)",
        defaut.memoire_octets as f64 / apres_evenements as f64,
        defaut.instructions_chargement as f64 / pic_famille.0.max(1) as f64,
        defaut.instructions_script as f64 / pire_evenement.0.max(pic_onupdate).max(1) as f64
    );
    assert!(defaut.memoire_octets > 4 * apres_evenements, "marge memoire insuffisante");
    assert!(defaut.instructions_chargement > 20 * pic_famille.0, "budget de chargement trop bas");
    assert!(defaut.instructions_script > 20 * pire_evenement.0.max(pic_onupdate), "budget de script trop bas");

    // --- Surcout sur `update()` du FrameXML charge : sans budget, par defaut (crochet), strict.
    let mesurer = |engine: &mut LuaEngine| {
        let debut = std::time::Instant::now();
        for _ in 0..300 {
            let _ = engine.update(0.016);
        }
        debut.elapsed().as_secs_f64() * 1e6 / 300.0
    };
    let configurations = [
        ("sans budget", ReglagesBudget::aucun()),
        ("par defaut", ReglagesBudget::default()),
        ("plafond strict", ReglagesBudget { memoire_stricte: true, ..ReglagesBudget::default() }),
    ];
    let mut meilleurs = [f64::MAX; 3];
    for _ in 0..5 {
        for (i, (_, r)) in configurations.iter().enumerate() {
            budget::installer(&engine.lua, r).unwrap();
            meilleurs[i] = meilleurs[i].min(mesurer(&mut engine));
        }
    }
    for (i, (nom, _)) in configurations.iter().enumerate() {
        println!("TSK1419 surcout update() FrameXML {nom:<15} {:.1} us ({:+.1} %)", meilleurs[i], (meilleurs[i] / meilleurs[0] - 1.0) * 100.0);
    }
}

/// C03 (partie locale) : avec les budgets par defaut, le FrameXML se charge sans aucune
/// interruption, et les evenements et OnUpdate typiques non plus.
#[test]
fn tsk1419_le_framexml_tourne_sous_les_budgets_par_defaut() {
    if !crate::chemins::pack_compile_present() {
        eprintln!("pack FrameXML compile absent (QUEST3D_MPQ_CLIENT) : test ignore");
        return;
    }
    let mut engine = LuaEngine::new().unwrap();
    budget::installer(&engine.lua, &ReglagesBudget::default()).unwrap();
    poser_le_joueur(&engine);
    for f in familles_du_jeu() {
        let _ = init_ui_family(&engine, f, PROFIL);
    }
    for (nom, args) in EVENEMENTS {
        let _ = engine.fire_event(nom, args);
    }
    for _ in 0..100 {
        let _ = engine.update(0.016);
    }
    let b = budget::budget(&engine.lua).unwrap();
    assert_eq!(b.interruptions(), 0, "un budget par defaut a interrompu le FrameXML");
    // Le glue aussi.
    let glue = LuaEngine::new().unwrap();
    budget::installer(&glue.lua, &ReglagesBudget::default()).unwrap();
    init_glue_lua(&glue, PROFIL).unwrap();
    assert_eq!(budget::budget(&glue.lua).unwrap().interruptions(), 0);
}
