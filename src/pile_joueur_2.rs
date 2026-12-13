//! TSK-991 etapes 5 et 6 -- la VM Lua reduite du joueur 2 et la pile qui l'alimente (conception
//! § 2.1 option B, § 2.2).
//!
//! Etape 5 : des que l'ecran partage a une session 2 et un contexte 2, une seconde instance du
//! moteur Lua (`quest3d-lua`, inchange) est chargee **hors du thread principal**
//! (`quest3d_multi::interface::joueur_2::ChargementHorsThread`) avec les seules familles du HUD de
//! combat (`FAMILLES`) ; les budgets TSK-1419 sont ceux du moteur (`LuaEngine::new`, une famille
//! par entree de chargement). Sa memoire (`used_memory`) est ecrite au journal a son arrivee
//! (`[vm2] ...`). Elle remplace alors le moteur vide du contexte 2.
//!
//! Etape 6 : `PileJoueur2` (programme Bevy dedie) contient des instances distinctes des systemes de
//! synchronisation du joueur 1 (vie et ressource, cible, recharges, incantation, barres, auras) ;
//! `executer_la_pile_joueur_2_system` (exclusif, `Last`, apres la pile normale) bascule sur le
//! contexte du joueur 2, execute la pile, puis rend le contexte du joueur 1, sans marque de
//! changement. Les evenements Lua que ces systemes tirent (`UNIT_HEALTH`, `PLAYER_TARGET_CHANGED`,
//! `UNIT_SPELLCAST_*`, `ACTIONBAR_*`, `UNIT_AURA`) ne vont donc qu'a la VM 2, et
//! `UnitName("player")` y est le personnage de la session 2. Les commandes que la VM 2 enverrait
//! (`SetActionButton`...) partent par la connexion du contexte 2 : un emetteur vers la session 2
//! (`identite_du_joueur_2_system`), le recepteur restant a la session (une seule proprietaire).
//!
//! Rien de cela n'existe a un joueur : les systemes ne sont ajoutes que si l'ecran partage est
//! demande au lancement, et la pile ne tourne qu'en ecran partage, session 2 en jeu et VM 2 prete.
//! Etapes 7 et 8 (`interface_joueur_2.rs`) : la pile met aussi l'arene du joueur 2 sur l'ecran
//! virtuel de sa moitie, lit son curseur virtuel et les boutons de sa manette, envoie les actions de
//! sa VM par sa session, et dessine son arene (copie du rendu de `quest3d-gui`, `quest3d-multi`).

use bevy::prelude::*;
use quest3d_gui::GuiState;
use quest3d_lua::LuaEngine;
use quest3d_multi::interface::joueur_2::{chargement_voulu, pile_voulue, ChargementHorsThread, MesureDeLaVm2, PileJoueur2, EVENEMENTS_D_ENTREE};

use crate::contexte_joueur::{basculer, Contextes};
use crate::gui_bridge::LuaRuntime;
use crate::gui_host::UiFamily;
use crate::sessions::{Sessions, StatutDeSession};

/// Les familles de la VM 2 (memes noms que `quest3d_multi::interface::joueur_2::FAMILLES_REDUITES`).
/// TSK-991 decision 22 : sacs, menu du jeu, dialogues, journal et suivi, butin, discussion en plus.
pub const FAMILLES: [UiFamily; 11] = [
    UiFamily::Bags,
    UiFamily::PlayerFrame,
    UiFamily::TargetFrame,
    UiFamily::CastingBar,
    UiFamily::ActionBars,
    UiFamily::Buffs,
    UiFamily::GameMenu,
    UiFamily::Dialogue,
    UiFamily::Quest,
    UiFamily::Loot,
    UiFamily::Chat,
];

/// TSK-991 decision 22 : le registre des familles de la VM 2 (echange dans le contexte 2) : ses
/// familles en Lua et montees, toutes les autres natives. Les synchronisations de sa pile et la
/// republication des familles a la demande ne voient donc que les siennes, quel que soit le mode du
/// joueur 1 (`--ui-legacy` compris).
pub fn registre_de_la_vm_2(profil: &str) -> crate::gui_host::UiFamilyRegistry {
    let mut r = crate::gui_host::UiFamilyRegistry { profile: profil.to_string(), ..Default::default() };
    r.en_mode_legacy();
    for f in FAMILLES {
        r.set_mode(f, crate::gui_host::BagsUiMode::Lua);
        r.mounted_families.insert(f);
    }
    r
}

/// Initialise et monte une famille de la VM 2. Le menu du jeu ne charge que `GameMenuFrame` (pas les
/// panneaux d'options, de son, d'interface ni les raccourcis : decision 21) et recoit le script qui
/// desactive les boutons des reglages globaux ; la discussion se monte avec sa geometrie, comme chez
/// le joueur 1 (`montage_lua.rs`).
fn charger_une_famille(engine: &LuaEngine, gui: &mut GuiState, f: UiFamily, profil: &str, ecran: quest3d_gui::Rect) -> Result<(), String> {
    use quest3d_multi::interface::joueur_2::{script_du_menu_2, RACINES_DU_MENU_2};
    match f {
        UiFamily::GameMenu => {
            let _entree = quest3d_lua::budget::Entree::ouvrir(&engine.lua, quest3d_lua::budget::GenreEntree::Chargement);
            crate::gui_host::register_wow_file_loader(&engine.lua, profil)?;
            crate::gui_host::init_game_menu_lua(engine, profil)?;
            engine.lua.load(script_du_menu_2()).set_name("menu_du_joueur_2").exec().map_err(|e| format!("menu du joueur 2 : {e}"))?;
            let sub = crate::gui_host::build_widget_arena_from_lua(&engine.lua, &RACINES_DU_MENU_2);
            crate::gui_host::merge_lua_sub_arena_into_gui_state(gui, sub, &RACINES_DU_MENU_2, ecran);
            Ok(())
        }
        UiFamily::Chat => {
            crate::gui_host::init_ui_family(engine, f, profil)?;
            crate::gui_host::mount_ui_family_avec_geometrie(engine, gui, f, ecran).map(|_| ())
        }
        _ => {
            crate::gui_host::init_ui_family(engine, f, profil)?;
            crate::gui_host::mount_ui_family(&engine.lua, gui, f, ecran).map(|_| ())
        }
    }
}

/// Les globales lues par les familles de la VM 2 et definies par des familles qu'elle n'a pas.
pub const SCRIPT_DES_ABSENTS_DE_LA_VM_2: &str = "ChannelFrameAutoJoin = ChannelFrameAutoJoin or {}";

/// Ce que rend le fil de chargement.
pub struct Vm2Chargee {
    pub lua: LuaRuntime,
    pub gui: GuiState,
    pub mesure: MesureDeLaVm2,
    /// Profil du pack d'interface (registre et sacs de la VM 2).
    pub profil: String,
}

/// Etat de la VM 2.
#[derive(Resource, Default)]
pub struct VmJoueur2 {
    pub chargement: Option<ChargementHorsThread<Result<Vm2Chargee, String>>>,
    /// La VM 2 reduite est dans le contexte du joueur 2.
    pub prete: bool,
    pub mesure: Option<MesureDeLaVm2>,
    /// Personnage pour lequel `VARIABLES_LOADED` / `PLAYER_LOGIN` / `PLAYER_ENTERING_WORLD` sont partis.
    pub entree_annoncee_pour: u64,
    /// Passages de la pile (tests, journal).
    pub passages: u64,
}

fn memoire_vive(engine: &LuaEngine) -> usize {
    let _ = engine.lua.gc_collect();
    let _ = engine.lua.gc_collect();
    engine.lua.used_memory()
}

/// Charge la VM 2 reduite (appele sur le fil de chargement) : moteur neuf, familles `FAMILLES`
/// initialisees puis montees dans une arene propre au joueur 2, mesure de la memoire.
pub fn charger_la_vm_2(profil: &str, ecran: quest3d_gui::Rect) -> Result<Vm2Chargee, String> {
    let debut = std::time::Instant::now();
    let engine = LuaEngine::new().map_err(|e| format!("moteur Lua 2 : {e}"))?;
    let vide = memoire_vive(&engine);
    let budget = quest3d_lua::budget::budget(&engine.lua);
    let interruptions_avant = budget.as_ref().map_or(0, |b| b.interruptions());
    // Comme le joueur 1, qui les recoit de la famille des sacs montee avant les autres : les gabarits de
    // cadre d'argent (`SmallMoneyFrameTemplate`) que des cadres des familles reduites heritent.
    crate::gui_host::register_wow_file_loader(&engine.lua, profil)?;
    for fichier in ["Interface/FrameXML/MoneyFrame.lua", "Interface/FrameXML/MoneyFrame.xml.lua"] {
        crate::gui_host::charger_le_fichier_compile(&engine.lua, fichier, profil);
    }
    let mut gui = GuiState::default();
    let mut familles = Vec::new();
    for f in FAMILLES {
        let erreur = charger_une_famille(&engine, &mut gui, f, profil, ecran).err();
        familles.push((f.as_str().to_string(), engine.lua.used_memory(), erreur));
    }
    // TSK-991 (essai du 2026-12-03) : `UIParent_OnEvent` (PLAYER_ENTERING_WORLD) lit la table des canaux
    // rejoints de `ChannelFrame.lua`, famille sociale absente de la VM 2 : « attempt to index global
    // 'ChannelFrameAutoJoin' » a son entree en jeu. Table vide : aucun canal a rejoindre par l'interface.
    if let Err(e) = engine.lua.load(SCRIPT_DES_ABSENTS_DE_LA_VM_2).set_name("absents_de_la_vm_2").exec() {
        warn!("[vm2] tables des familles absentes : {e}");
    }
    let apres = memoire_vive(&engine);
    let interruptions = budget.as_ref().map_or(0, |b| b.interruptions()).saturating_sub(interruptions_avant);
    let mesure = MesureDeLaVm2 { vide, familles, apres, duree_ms: debut.elapsed().as_secs_f64() * 1e3, interruptions };
    Ok(Vm2Chargee { lua: LuaRuntime(std::sync::Arc::new(std::sync::RwLock::new(engine))), gui, mesure, profil: profil.to_string() })
}

fn session_2(sessions: Option<&Sessions>) -> Option<&crate::sessions::SessionSecondaire> {
    sessions.and_then(|s| s.secondaires.iter().find(|s| s.indice == 1))
}

fn en_jeu(sessions: Option<&Sessions>) -> Option<u64> {
    match session_2(sessions)?.statut {
        StatutDeSession::EnJeu { guid } => Some(guid),
        _ => None,
    }
}

/// Etape 5 : lance le chargement de la VM 2 (une fois) des que l'ecran partage a une session 2 et un
/// contexte 2. L'arene est montee pour la moitie de la fenetre (format de la vue 2).
pub fn lancer_la_vm_2_system(
    ecran: Option<Res<crate::ecran_partage::EcranPartage>>,
    sessions: Option<Res<Sessions>>,
    contextes: Res<Contextes>,
    mut vm: ResMut<VmJoueur2>,
    config: Option<Res<crate::gui_host::BagsUiConfig>>,
    windows: Query<&Window>,
) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:lancer_la_vm_2");
    let deja = vm.prete || vm.chargement.is_some();
    if !chargement_voulu(ecran.is_some_and(|e| e.actif), session_2(sessions.as_deref()).is_some(), contextes.a_le_joueur(1), deja) || crate::hud_cata::cata_actif() {
        return;
    }
    let (largeur, hauteur) = windows.single().map(|w| (w.width(), w.height())).unwrap_or((1920.0, 1080.0));
    let ecran = quest3d_gui::ui_scale::ecran_virtuel(largeur / 2.0, hauteur);
    let profil = config.map(|c| c.profile.clone()).filter(|p| !p.is_empty()).unwrap_or_else(|| "wotlk-stock".into());
    info!("[vm2] chargement de la VM Lua reduite du joueur 2 ({} familles) hors du thread principal", FAMILLES.len());
    vm.chargement = Some(ChargementHorsThread::lancer("vm-lua-joueur-2", move || charger_la_vm_2(&profil, ecran)));
}

/// Etape 5 : a son arrivee, la VM 2 prend la place du moteur vide du contexte 2 ; sa mesure va au
/// journal. En echec, le HUD natif du joueur 2 reste seul (rien d'autre ne change).
pub fn recevoir_la_vm_2_system(mut vm: ResMut<VmJoueur2>, mut contextes: ResMut<Contextes>) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:recevoir_la_vm_2");
    let Some(resultat) = vm.chargement.as_ref().and_then(|c| c.relever()) else { return };
    match resultat {
        Ok(chargee) => {
            let Some(contexte) = contextes.du_joueur_mut(1) else {
                warn!("[vm2] VM 2 chargee mais plus de contexte du joueur 2 : abandonnee");
                return;
            };
            info!("{}", chargee.mesure.ligne_du_journal());
            contexte.lua = chargee.lua;
            contexte.gui = chargee.gui;
            // TSK-991 decision 22 : son registre (ses familles seulement) ; ses sacs sont deja charges.
            contexte.registre = registre_de_la_vm_2(&chargee.profil);
            contexte.config_des_sacs = crate::gui_host::BagsUiConfig::default();
            contexte.config_des_sacs.profile = chargee.profil.clone();
            contexte.config_des_sacs.is_initialized = true;
            vm.mesure = Some(chargee.mesure);
            vm.prete = true;
            vm.entree_annoncee_pour = 0;
        }
        Err(e) => error!("[vm2] VM Lua du joueur 2 non chargee : {e} (HUD natif seul)"),
    }
}

/// Etape 6 : l'identite du joueur 2 dans son contexte : guid, statut en jeu (carte), apparence du
/// personnage choisi (`UnitName("player")` de la VM 2), et un emetteur vers sa session pour les
/// commandes de sa pile (le recepteur reste a `SessionSecondaire::handle`).
pub fn identite_du_joueur_2_system(sessions: Option<Res<Sessions>>, mut contextes: ResMut<Contextes>) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:identite_du_joueur_2");
    let Some(session) = session_2(sessions.as_deref()) else { return };
    let Some(contexte) = contextes.du_joueur_mut(1) else { return };
    let guid = match session.statut {
        StatutDeSession::EnJeu { guid } => guid,
        _ => 0,
    };
    if contexte.guid.0 != guid {
        contexte.guid = crate::net_shared::LocalPlayerGuid(guid);
    }
    let statut = if guid != 0 {
        crate::net_shared::WorldStatus::InWorld { player_guid: guid, map_id: session.carte.unwrap_or(0) }
    } else {
        crate::net_shared::WorldStatus::default()
    };
    if contexte.statut.0 != statut {
        contexte.statut.0 = statut;
    }
    if let Some(a) = session.apparence.as_ref().filter(|a| a.name != contexte.apparence.name) {
        contexte.apparence = a.clone();
    }
    // L'emetteur suit la poignee de la session : pose a sa connexion, retire a sa chute.
    let emetteur = session.handle.lock().ok().and_then(|h| h.as_ref().map(|h| h.commands_tx.clone()));
    let mut connexion = contexte.connexion.handle.lock().unwrap_or_else(|e| e.into_inner());
    match (emetteur, connexion.is_some()) {
        (Some(tx), false) => {
            let (_jamais, rx) = std::sync::mpsc::channel();
            *connexion = Some(quest3d_net::world::WorldHandle { events_rx: rx, commands_tx: tx });
        }
        (None, true) => *connexion = None,
        _ => {}
    }
}

/// Etape 6 : la pile du joueur 2 (exclusif, `Last`) : bascule sur son contexte, execute
/// `PileJoueur2`, rend celui du joueur 1. Sans effet a un joueur.
pub fn executer_la_pile_joueur_2_system(world: &mut World) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:executer_la_pile_joueur_2");
    let voulu = pile_voulue(
        world.get_resource::<crate::ecran_partage::EcranPartage>().is_some_and(|e| e.actif),
        en_jeu(world.get_resource::<Sessions>()).is_some(),
        world.get_resource::<Contextes>().is_some_and(|c| c.du_joueur(1).is_some()),
        world.get_resource::<VmJoueur2>().is_some_and(|v| v.prete),
    );
    if !voulu || world.resource::<Contextes>().actif != 0 {
        return;
    }
    if !basculer(world, 1) {
        return;
    }
    let debut = std::time::Instant::now();
    let _ = world.try_run_schedule(PileJoueur2);
    basculer(world, 0);
    // TSK-991 (essai du 2026-12-03, 6 i/s) : le cout de la pile, au journal toutes les 10 s.
    if let Some(mut m) = world.get_resource_mut::<crate::ecran_partage::MesureDuJoueur2>() {
        m.bypass_change_detection().0.pile_2.ajouter(debut.elapsed());
    }
    world.resource_mut::<VmJoueur2>().bypass_change_detection().passages += 1;
}

/// Dans la pile : evenements d'entree en jeu, une fois par personnage, apres la premiere
/// synchronisation du joueur (nom, classe, vie).
pub fn entree_de_la_vm_2_system(lua: Res<LuaRuntime>, guid: Res<crate::net_shared::LocalPlayerGuid>, mut vm: ResMut<VmJoueur2>) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:entree_de_la_vm_2");
    if guid.0 == 0 || vm.entree_annoncee_pour == guid.0 {
        return;
    }
    vm.entree_annoncee_pour = guid.0;
    let Ok(engine) = lua.0.read() else { return };
    for evenement in EVENEMENTS_D_ENTREE {
        if let Err(e) = engine.fire_event(evenement, &[]) {
            warn!("[vm2] {evenement} en echec : {e}");
        }
    }
}

/// TSK-991 (essai du 2026-12-03, barre du joueur 2 couverte de « ? ») : la page de barre de chaque
/// forme ou posture (`GetBonusBarOffset`), que le joueur 1 recoit de la synchronisation de son
/// grimoire (`grimoire.rs`, famille absente de la VM 2). Sans elle, un guerrier (toujours en posture)
/// voyait la page 1, vide chez lui (ses techniques sont sur les cases 73 et suivantes de chaque
/// posture). Rend vrai si la table vient d'etre posee (evenements de barre tires).
pub fn poser_les_barres_de_forme(engine: &LuaEngine, barres: &std::collections::HashMap<u8, u32>) -> bool {
    {
        let mut st = engine.state.write();
        if barres.is_empty() || st.barres_de_forme == *barres {
            return false;
        }
        st.barres_de_forme = barres.clone();
    }
    for evenement in ["UPDATE_SHAPESHIFT_FORM", "UPDATE_BONUS_ACTIONBAR", "ACTIONBAR_PAGE_CHANGED"] {
        if let Err(e) = engine.fire_event(evenement, &[]) {
            warn!("[vm2] {evenement} en echec : {e}");
        }
    }
    true
}

/// Dans la pile : `poser_les_barres_de_forme` avec la table de `SpellShapeshiftForm.dbc`.
pub fn barres_de_forme_du_joueur_2_system(lua: Res<LuaRuntime>, icones: Option<Res<crate::icon_cache::IconCache>>, mut posees: Local<bool>) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:barres_de_forme_du_joueur_2");
    if *posees {
        return;
    }
    let Some(icones) = icones else { return };
    let Ok(engine) = lua.0.read() else { return };
    if poser_les_barres_de_forme(&engine, &icones.shapeshift_bonus_bars()) {
        info!("[vm2] pages de barre des formes et postures posees dans la VM 2");
    }
    *posees = true;
}

/// Dans la pile : les `OnUpdate` de la VM 2 (barre d'incantation, recharges, clignotements).
pub fn animer_la_vm_2_system(time: Res<Time>, lua: Res<LuaRuntime>) {
    let _chrono = crate::profil_systemes::Chrono::demarrer("multi:animer_la_vm_2");
    let Ok(mut engine) = lua.0.write() else { return };
    if let Err(e) = engine.update(time.delta_secs()) {
        warn!("[vm2] OnUpdate en echec : {e}");
    }
}

/// Branche la VM 2 et la pile du joueur 2 (appele seulement si l'ecran partage est demande au
/// lancement, `ecran_partage::EcranPartagePlugin`).
pub fn ajouter(app: &mut App) {
    use crate::gui_host::{sync_lua_action_bars_system, sync_lua_casting_bar_system, sync_lua_player_system, sync_lua_recharges_system, sync_lua_target_system};
    app.init_resource::<VmJoueur2>()
        .init_resource::<quest3d_multi::interface::joueur_2::MenuFrameXmlDuJoueur2>()
        // TSK-991 decision 22 : caches communs lus par les familles en plus (presents en jeu).
        .init_resource::<crate::journal_lua::FichesDeQuete>()
        .init_resource::<crate::dialogue_lua::TextesDesPnj>()
        .init_resource::<crate::net_entities::QuestTitles>()
        .init_resource::<crate::skills::PlayerSkills>()
        .init_resource::<crate::factions::PlayerReputations>()
        .init_resource::<quest3d_multi::interface::rendu::EntreesInterface2>()
        .init_resource::<quest3d_gui::GuiTextureCache>();
    app.add_schedule(Schedule::new(PileJoueur2));
    app.add_systems(
        PileJoueur2,
        (
            (
                // TSK-991 etape 7 : l'arene du joueur 2 sur l'ecran virtuel de sa moitie.
                quest3d_multi::interface::joueur_2::ecran_de_la_vue_2_system,
                // TSK-991 decision 22 : ses sacs (contenu et ouverture), avant ses cadres d'unite comme
                // chez le joueur 1.
                crate::gui_host::sync_lua_bags_system,
                sync_lua_player_system,
                barres_de_forme_du_joueur_2_system,
                sync_lua_target_system,
                entree_de_la_vm_2_system,
                sync_lua_recharges_system,
                sync_lua_casting_bar_system,
                sync_lua_action_bars_system,
                crate::auras_lua::sync_lua_auras_system,
                // TSK-991 decision 22 : sa discussion, ses dialogues et quetes, son journal et son suivi,
                // son butin et ses mises aux des.
                crate::gui_host::sync_lua_chat_system,
                crate::dialogue_lua::sync_lua_dialogue_system,
                crate::journal_lua::sync_lua_journal_system,
                crate::familles_joueur_2::jets_du_joueur_2_system,
                crate::butin_lua::sync_lua_butin_system,
                animer_la_vm_2_system,
            )
                .chain(),
            (
                // TSK-991 etape 8 : curseur virtuel et boutons de sa manette, actions de sa VM.
                crate::interface_joueur_2::entrees_de_l_interface_2_system,
                crate::interface_joueur_2::boutons_du_joueur_2_system,
                crate::interface_joueur_2::actions_du_joueur_2_system,
                // TSK-991 decisions 21 et 22 : son menu du jeu, ses gestes d'objet (curseur Lua unique).
                crate::familles_joueur_2::menu_du_joueur_2_system,
                crate::familles_joueur_2::objets_du_joueur_2_system,
                // TSK-991 decision 19 : les sons de son interface (`PlaySound` de sa VM).
                crate::son_a_deux::sons_de_l_interface_2_system,
                // TSK-991 decision 22 : republication des familles ouvertes ou fermees par sa VM (menu,
                // journal, dialogues, butin...), comme `reexporter_les_familles_system` du joueur 1.
                crate::gui_host::reexporter_les_familles_system,
                // TSK-991 etape 7 : rendu de son arene (entites `WidgetDuJoueur2`, couche de sa camera
                // d'interface), copie de celui de `quest3d-gui` dans `quest3d-multi`.
                quest3d_multi::interface::rendu::dessiner_l_interface_2_system,
                quest3d_multi::interface::rendu::decouper_l_interface_2_system,
                crate::familles_joueur_2::vider_les_entrees_gui_2_system,
            )
                .chain(),
        )
            .chain(),
    );
    app.add_systems(
        Update,
        (lancer_la_vm_2_system, recevoir_la_vm_2_system, identite_du_joueur_2_system)
            .chain()
            .after(crate::contexte_joueur::preparer_le_contexte_du_joueur_2_system)
            .run_if(in_state(crate::AppState::InGame)),
    );
    app.add_systems(Last, executer_la_pile_joueur_2_system.run_if(in_state(crate::AppState::InGame)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecran_partage::EcranPartage;
    use crate::net_entities::PlayerStats;

    #[derive(Resource, Default)]
    struct ChangementsVusParLeJoueur1(u32);

    fn observer_le_joueur_1(stats: Res<PlayerStats>, guid: Res<crate::net_shared::LocalPlayerGuid>, mut vus: ResMut<ChangementsVusParLeJoueur1>) {
        if stats.is_changed() || guid.is_changed() {
            vus.0 += 1;
        }
    }

    fn eval_i(lua: &LuaRuntime, code: &str) -> i64 {
        lua.0.read().unwrap().eval::<Option<i64>>(code).unwrap().unwrap_or(-1)
    }

    fn eval_s(lua: &LuaRuntime, code: &str) -> String {
        lua.0.read().unwrap().eval::<Option<String>>(code).unwrap().unwrap_or_default()
    }

    /// Une `App` sans rendu : joueur 1 (VM 1, vie 100, « Un ») avec sa propre synchronisation dans
    /// `Update`, contexte du joueur 2 (VM 2, vie 70, « Deux »), session 2 en jeu, VM 2 prete.
    fn app_a_deux(ecran_partage: bool) -> (App, LuaRuntime, LuaRuntime) {
        let mut app = App::new();
        app.add_plugins(bevy::state::app::StatesPlugin).insert_state(crate::AppState::InGame);
        app.world_mut().spawn(Window::default());
        app.init_resource::<Time>()
            .init_resource::<Assets<Image>>()
            .init_resource::<crate::gui_host::UiFamilyRegistry>()
            .init_resource::<GuiState>()
            .init_resource::<crate::net_entities::NameCache>()
            .init_resource::<crate::icon_cache::IconCache>()
            .init_resource::<crate::spell_ui::Spellbook>()
            .init_resource::<crate::auras::PlayerAuras>()
            .init_resource::<crate::auras::AurasDesUnites>()
            .init_resource::<crate::combat_target::CurrentTarget>()
            .init_resource::<crate::spell_mechanics::PlayerCastingState>()
            .init_resource::<ChangementsVusParLeJoueur1>()
            .insert_resource(EcranPartage { actif: ecran_partage });
        // Joueur 1.
        let vm_1 = LuaRuntime::default();
        app.insert_resource(vm_1.clone())
            .insert_resource(crate::net_shared::LocalPlayerGuid(1))
            .insert_resource(PlayerStats { health: Some(100), max_health: Some(100), ..Default::default() })
            .insert_resource(crate::net_movement::LocalPlayerAppearance { name: "Un".into(), ..Default::default() });
        app.add_systems(Update, (crate::gui_host::sync_lua_player_system, observer_le_joueur_1).chain());
        // Joueur 2 : session en jeu, contexte, VM 2 (ici sans FrameXML : la synchronisation et les
        // evenements ne dependent pas des cadres).
        let mut sessions = Sessions::default();
        let mut session = crate::sessions::SessionSecondaire::nouvelle(1, "deux".into(), None, StatutDeSession::EnJeu { guid: 2 }, None);
        session.carte = Some(0);
        session.apparence = Some(crate::net_movement::LocalPlayerAppearance { name: "Deux".into(), class: 8, ..Default::default() });
        sessions.secondaires.push(session);
        app.insert_resource(sessions);
        let vm_2 = LuaRuntime::default();
        let mut contexte = crate::contexte_joueur::ContexteJoueur::neuf(vm_2.clone());
        contexte.stats = PlayerStats { health: Some(70), max_health: Some(90), ..Default::default() };
        let mut contextes = Contextes::default();
        contextes.ajouter(1, contexte);
        app.insert_resource(contextes);
        ajouter(&mut app);
        app.world_mut().resource_mut::<VmJoueur2>().prete = true;
        (app, vm_1, vm_2)
    }

    /// TSK-991 etape 6 (conception § 3) : apres une image, la VM 2 a la vie et le nom du joueur 2, la
    /// VM 1 garde ceux du joueur 1 ; les ressources du joueur 1 sont rendues et l'echange ne
    /// declenche pas `is_changed()` chez lui.
    #[test]
    fn tsk991_6_apres_une_image_la_vm_2_a_la_vie_du_joueur_2() {
        let (mut app, vm_1, vm_2) = app_a_deux(true);
        app.update();
        assert_eq!(app.world().resource::<VmJoueur2>().passages, 1);
        assert_eq!(eval_i(&vm_2, "return UnitHealth('player')"), 70);
        assert_eq!(eval_i(&vm_2, "return UnitHealthMax('player')"), 90);
        assert_eq!(eval_s(&vm_2, "return UnitName('player')"), "Deux");
        assert_eq!(eval_s(&vm_2, "return select(2, UnitClass('player'))"), "MAGE");
        assert_eq!(eval_i(&vm_1, "return UnitHealth('player')"), 100);
        assert_eq!(eval_s(&vm_1, "return UnitName('player')"), "Un", "UnitName(\"player\") distinct dans les deux VM");
        // Le monde a rendu les ressources du joueur 1.
        let w = app.world();
        assert_eq!(w.resource::<Contextes>().actif, 0);
        assert_eq!(w.resource::<crate::net_shared::LocalPlayerGuid>().0, 1);
        assert_eq!(w.resource::<PlayerStats>().health, Some(100));
        assert!(std::sync::Arc::ptr_eq(&w.resource::<LuaRuntime>().0, &vm_1.0));
        assert_eq!(w.resource::<Contextes>().du_joueur(1).map(|c| c.guid.0), Some(2), "guid du joueur 2 pose par son identite");
        // Images suivantes : le joueur 2 perd de la vie, sa VM suit ; le joueur 1 ne voit aucun changement.
        app.world_mut().resource_mut::<Contextes>().du_joueur_mut(1).unwrap().stats.health = Some(55);
        app.update();
        app.update();
        assert_eq!(eval_i(&vm_2, "return UnitHealth('player')"), 55);
        assert_eq!(eval_i(&vm_1, "return UnitHealth('player')"), 100);
        assert_eq!(app.world().resource::<ChangementsVusParLeJoueur1>().0, 1, "seule la premiere image (ajout) est vue comme un changement");
        assert_eq!(app.world().resource::<VmJoueur2>().passages, 3);
        assert_eq!(app.world().resource::<VmJoueur2>().entree_annoncee_pour, 2, "entree en jeu annoncee a la VM 2");
        // Le joueur 1 change pour de vrai : il le voit.
        app.world_mut().resource_mut::<PlayerStats>().health = Some(99);
        app.update();
        assert_eq!(app.world().resource::<ChangementsVusParLeJoueur1>().0, 2);
        assert_eq!(eval_i(&vm_1, "return UnitHealth('player')"), 99);
        assert_eq!(eval_i(&vm_2, "return UnitHealth('player')"), 55);
    }

    /// TSK-991 etape 6 : les evenements tires par la pile vont a la VM 2 seulement.
    #[test]
    fn tsk991_6_les_evenements_du_joueur_2_ne_vont_qu_a_la_vm_2() {
        let (mut app, vm_1, vm_2) = app_a_deux(true);
        let ecoute = "VUS = {} local f = CreateFrame('Frame') for _, e in ipairs({'UNIT_HEALTH', 'PLAYER_TARGET_CHANGED', 'PLAYER_ENTERING_WORLD'}) do f:RegisterEvent(e) end f:SetScript('OnEvent', function(_, e, u) VUS[e] = (VUS[e] or 0) + 1 end)";
        vm_1.0.read().unwrap().execute(ecoute).unwrap();
        vm_2.0.read().unwrap().execute(ecoute).unwrap();
        app.update();
        app.world_mut().resource_mut::<Contextes>().du_joueur_mut(1).unwrap().stats.health = Some(60);
        app.update();
        let compte = |vm: &LuaRuntime, e: &str| eval_i(vm, &format!("return VUS['{e}'] or 0"));
        assert!(compte(&vm_2, "UNIT_HEALTH") >= 2, "la VM 2 recoit les UNIT_HEALTH de son joueur");
        assert_eq!(compte(&vm_2, "PLAYER_ENTERING_WORLD"), 1);
        let vus_1 = compte(&vm_1, "UNIT_HEALTH");
        app.world_mut().resource_mut::<Contextes>().du_joueur_mut(1).unwrap().stats.health = Some(50);
        app.update();
        assert_eq!(compte(&vm_1, "UNIT_HEALTH"), vus_1, "la vie du joueur 2 ne touche pas la VM 1");
        assert_eq!(compte(&vm_1, "PLAYER_ENTERING_WORLD"), 0);
    }

    /// TSK-991 etape 6 : a un joueur (pas d'ecran partage), la pile ne tourne pas et aucune VM 2
    /// n'est chargee ; sans session 2 en jeu non plus.
    #[test]
    fn tsk991_6_rien_ne_tourne_a_un_joueur() {
        let (mut app, vm_1, vm_2) = app_a_deux(false);
        app.world_mut().resource_mut::<VmJoueur2>().prete = false;
        let vie_avant = eval_i(&vm_2, "return UnitHealth('player')");
        app.update();
        app.update();
        let vm = app.world().resource::<VmJoueur2>();
        assert_eq!(vm.passages, 0);
        assert!(vm.chargement.is_none(), "aucun chargement de VM 2 a un joueur");
        assert_eq!(eval_i(&vm_2, "return UnitHealth('player')"), vie_avant, "la VM 2 n'a rien recu");
        assert_ne!(vie_avant, 70);
        assert_ne!(eval_s(&vm_2, "return UnitName('player')"), "Deux");
        assert_eq!(eval_i(&vm_1, "return UnitHealth('player')"), 100);
        // Ecran partage, VM prete, mais session 2 pas en jeu.
        let (mut app, _, _) = app_a_deux(true);
        app.world_mut().resource_mut::<Sessions>().secondaires[0].statut = StatutDeSession::ChoixDuPersonnage;
        app.update();
        assert_eq!(app.world().resource::<VmJoueur2>().passages, 0);
    }

    /// TSK-991 etape 6 : l'emetteur de la session 2 arrive dans la connexion du contexte 2 (commandes
    /// de la VM 2), la session garde son recepteur.
    #[test]
    fn tsk991_6_les_commandes_du_contexte_2_partent_par_la_session_2() {
        let (mut app, _, _) = app_a_deux(true);
        let (tx, rx_serveur) = std::sync::mpsc::channel();
        let (_tx_ev, rx_ev) = std::sync::mpsc::channel();
        *app.world_mut().resource_mut::<Sessions>().secondaires[0].handle.get_mut().unwrap() = Some(quest3d_net::world::WorldHandle { events_rx: rx_ev, commands_tx: tx });
        app.update();
        let contextes = app.world().resource::<Contextes>();
        contextes.du_joueur(1).unwrap().connexion.send(quest3d_net::world::WorldCommand::WorldportAck);
        assert!(matches!(rx_serveur.try_recv(), Ok(quest3d_net::world::WorldCommand::WorldportAck)));
        assert!(app.world().resource::<Sessions>().secondaires[0].handle.lock().unwrap().is_some(), "la session garde sa poignee");
    }

    /// TSK-991 etape 5 : les noms des familles du binaire sont ceux du crate multi.
    #[test]
    fn tsk991_5_les_familles_reduites_sont_celles_du_crate_multi() {
        let noms: Vec<&str> = FAMILLES.iter().map(|f| f.as_str()).collect();
        assert_eq!(noms, quest3d_multi::interface::joueur_2::FAMILLES_REDUITES);
    }

    /// TSK-991 etape 5 (conception § 3) : la VM 2 reduite, chargee hors du thread principal avec le
    /// FrameXML reel, a ses cadres (`PlayerFrame`, `TargetFrame`, `CastingBarFrame`, `ActionButton1`,
    /// `BuffFrame`) et pas ceux des autres familles ; `UnitName("player")` y differe de la VM 1 ;
    /// sa memoire est relevee (journal du test). Demande le pack FrameXML (`QUEST3D_MPQ_CLIENT`).
    #[test]
    fn tsk991_5_la_vm_2_reduite_a_ses_cadres_et_sa_memoire() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent (QUEST3D_MPQ_CLIENT) : test ignore");
            return;
        }
        let ecran = quest3d_gui::ui_scale::ecran_virtuel(960.0, 1080.0);
        let principal = std::thread::current().id();
        let chargement = ChargementHorsThread::lancer("vm-lua-joueur-2", move || {
            assert_ne!(std::thread::current().id(), principal);
            charger_la_vm_2("wotlk-stock", ecran)
        });
        let debut = std::time::Instant::now();
        let chargee = loop {
            if let Some(r) = chargement.relever() {
                break r.expect("VM 2 chargee");
            }
            assert!(debut.elapsed().as_secs() < 600, "chargement trop long");
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        println!("{}", chargee.mesure.ligne_du_journal());
        println!("TSK991_5 memoire VM 2 reduite : {} octets (moteur vide {} octets)", chargee.mesure.apres, chargee.mesure.vide);
        for (nom, _, erreur) in &chargee.mesure.familles {
            assert!(erreur.is_none(), "famille {nom} : {erreur:?}");
        }
        assert_eq!(chargee.mesure.interruptions, 0, "budgets TSK-1419 respectes");
        assert!(quest3d_lua::budget::budget(&chargee.lua.0.read().unwrap().lua).is_some(), "budgets TSK-1419 poses");
        for cadre in quest3d_multi::interface::joueur_2::CADRES_REDUITS {
            assert_eq!(eval_s(&chargee.lua, &format!("return type({cadre})")), "table", "{cadre} absent de la VM 2");
        }
        // Les familles hors de la VM 2 ne sont pas montees dans son arene (certains de leurs cadres
        // existent cote Lua, charges par les fichiers communs du pack des sacs, comme chez le joueur 1).
        for absent in ["CharacterFrame", "SpellBookFrame", "MerchantFrame", "VideoOptionsFrame", "KeyBindingFrame", "MailFrame", "HelpFrame"] {
            assert!(!chargee.gui.arena.by_name.contains_key(absent), "{absent} ne fait pas partie de l'interface du joueur 2");
        }
        // TSK-991 decision 22 : les cadres des familles en plus sont dans son arene (sacs, menu,
        // dialogues, journal, suivi, butin, discussion).
        for cadre in ["ContainerFrame1", "GameMenuFrame", "QuestFrame", "QuestLogFrame", "WatchFrame", "LootFrame", "ChatFrame1"] {
            assert!(chargee.gui.arena.by_name.contains_key(cadre), "{cadre} absent de l'arene du joueur 2");
        }
        // TSK-991 decision 21 : le menu du jeu FrameXML, boutons choisis un par un, ferme au depart.
        {
            use quest3d_multi::interface::joueur_2::{EtatDuBouton2, BOUTONS_DU_MENU_2, SCRIPT_BASCULER_LE_MENU_2};
            let engine = chargee.lua.0.read().unwrap();
            let actif = |b: &str| engine.lua.load(format!("return {b} ~= nil and {b}:IsEnabled() and true or false")).eval::<bool>().unwrap();
            let vu = |b: &str| engine.lua.load(format!("return {b} ~= nil and {b}:IsShown() and true or false")).eval::<bool>().unwrap();
            assert!(!vu("GameMenuFrame"), "menu ferme au chargement");
            engine.lua.load(SCRIPT_BASCULER_LE_MENU_2).exec().unwrap();
            assert!(vu("GameMenuFrame"), "Start ouvre le menu");
            for (bouton, etat, _) in BOUTONS_DU_MENU_2 {
                match etat {
                    EtatDuBouton2::Actif => assert!(actif(bouton), "{bouton} actif"),
                    EtatDuBouton2::Desactive => assert!(!actif(bouton), "{bouton} desactive (apres l'OnShow du menu)"),
                    EtatDuBouton2::Masque => assert!(!vu(bouton) && !actif(bouton), "{bouton} masque"),
                }
            }
            // Quitter le jeu desactive : son clic ne demande rien.
            let _ = engine.fire_frame_script_with_args("GameMenuButtonQuit", "OnClick", quest3d_lua::mlua::MultiValue::new(), None);
            assert!(!engine.state.read().pending_quit, "Quitter le jeu ne fait rien dans la VM 2");
            // Reprendre ferme le menu.
            engine.fire_frame_script_with_args("GameMenuButtonContinue", "OnClick", quest3d_lua::mlua::MultiValue::new(), None).unwrap();
            assert!(!vu("GameMenuFrame"), "Reprendre ferme le menu");
            // Deconnexion : `Logout()` de la VM 2 (la pile ferme alors la session 2 seulement).
            engine.lua.load(SCRIPT_BASCULER_LE_MENU_2).exec().unwrap();
            engine.fire_frame_script_with_args("GameMenuButtonLogout", "OnClick", quest3d_lua::mlua::MultiValue::new(), None).unwrap();
            assert!(engine.state.read().pending_logout, "Deconnexion demandee a la VM 2");
            assert!(!vu("GameMenuFrame"));
            engine.state.write().pending_logout = false;
        }
        assert!(!chargee.gui.arena.nodes.is_empty(), "arene du joueur 2 montee");
        // `UnitName("player")` distinct : chaque VM a son etat.
        let vm_1 = LuaRuntime::default();
        vm_1.0.read().unwrap().state.write().player.name = "Un".into();
        chargee.lua.0.read().unwrap().state.write().player.name = "Deux".into();
        assert_eq!(eval_s(&vm_1, "return UnitName('player')"), "Un");
        assert_eq!(eval_s(&chargee.lua, "return UnitName('player')"), "Deux");
        assert!(chargee.mesure.apres < 200 * 1024 * 1024, "VM 2 reduite : moins que le FrameXML complet");
        // TSK-991 decision 22 : chaque famille ajoutee se charge sans erreur (verifie plus haut) ; la
        // memoire est relevee au journal du test (avant la decision 22 : 26,3 Mio).
        assert_eq!(chargee.mesure.familles.len(), FAMILLES.len());
    }
    /// Un cadre colore nomme `nom` dans une arene de 1000 x 768.
    fn arene_d_un_cadre(nom: &str, couleur: (f32, f32, f32, f32)) -> GuiState {
        let mut arena = quest3d_gui::WidgetArena::default();
        let mut n = quest3d_gui::WidgetNode::new(nom, Some(quest3d_gui::WidgetKind::Frame));
        n.color = Some(couleur);
        let i = arena.push(n);
        let mut s = GuiState { arena, screen: quest3d_gui::Rect { x: 0.0, y: 0.0, w: 1000.0, h: 768.0 }, dirty: true, ..Default::default() };
        s.rects.insert(i, quest3d_gui::Rect { x: 10.0, y: 10.0, w: 100.0, h: 40.0 });
        s
    }

    fn entites<F: bevy::ecs::query::QueryFilter>(app: &mut App) -> Vec<Entity> {
        let w = app.world_mut();
        let mut v: Vec<Entity> = w.query_filtered::<Entity, F>().iter(w).collect();
        v.sort();
        v
    }

    /// TSK-991 etape 7 (conception § 3) : dans l'application, la pile du joueur 2 dessine l'arene de sa
    /// VM (contexte 2) sur ses propres entites et sa couche ; le rendu du joueur 1 (`quest3d-gui`, dans
    /// `Update`) dessine la sienne ; aucun des deux ne detruit les entites de l'autre (les deux arenes
    /// ont un cadre du meme nom ; pas `PlayerFrame`, que la synchronisation des VM de test, sans
    /// FrameXML, retirerait de l'arene).
    #[test]
    fn tsk991_7_la_pile_dessine_l_interface_du_joueur_2_a_part() {
        use bevy::camera::visibility::RenderLayers;
        use quest3d_gui::GuiWidgetEntity;
        use quest3d_multi::interface::rendu::{WidgetDuJoueur2, COUCHE_INTERFACE_2};
        let (mut app, _, _) = app_a_deux(true);
        app.insert_resource(arene_d_un_cadre("CadreDeTest", (1.0, 0.0, 0.0, 1.0)))
            .add_systems(Update, (quest3d_gui::spawn_gui_entities_system, quest3d_gui::decouper_les_entites_system).chain());
        app.world_mut().resource_mut::<Contextes>().du_joueur_mut(1).unwrap().gui = arene_d_un_cadre("CadreDeTest", (0.0, 0.0, 1.0, 1.0));
        app.update();
        let j1 = entites::<With<GuiWidgetEntity>>(&mut app);
        let j2 = entites::<With<WidgetDuJoueur2>>(&mut app);
        assert_eq!((j1.len(), j2.len()), (1, 1));
        assert!(entites::<(With<GuiWidgetEntity>, With<WidgetDuJoueur2>)>(&mut app).is_empty(), "aucune entite commune");
        assert_eq!(app.world().get::<RenderLayers>(j2[0]), Some(&RenderLayers::layer(COUCHE_INTERFACE_2)));
        assert!(app.world().get::<RenderLayers>(j1[0]).is_none(), "le joueur 1 reste sur la couche de sa GuiCamera");
        assert_eq!(app.world().get::<Sprite>(j2[0]).unwrap().color, Color::srgba(0.0, 0.0, 1.0, 1.0), "arene du contexte 2");
        assert!(!app.world().resource::<Contextes>().du_joueur(1).unwrap().gui.dirty, "arene du joueur 2 dessinee dans sa pile");
        // Redessins complets de part et d'autre : chacun garde les entites de l'autre.
        app.world_mut().resource_mut::<GuiState>().arena.nodes[0].color = Some((0.0, 1.0, 0.0, 1.0));
        app.world_mut().resource_mut::<GuiState>().dirty = true;
        app.update();
        assert_eq!(entites::<With<WidgetDuJoueur2>>(&mut app), j2);
        let j1 = entites::<With<GuiWidgetEntity>>(&mut app);
        {
            let mut c = app.world_mut().resource_mut::<Contextes>();
            let g = &mut c.du_joueur_mut(1).unwrap().gui;
            g.arena.nodes[0].color = Some((1.0, 1.0, 0.0, 1.0));
            g.dirty = true;
        }
        app.update();
        assert_eq!(entites::<With<GuiWidgetEntity>>(&mut app), j1);
        assert_eq!(entites::<With<WidgetDuJoueur2>>(&mut app).len(), 1);
        // A un joueur (pas de pile) : aucune entite du joueur 2.
        let (mut app, _, _) = app_a_deux(false);
        app.world_mut().resource_mut::<Contextes>().du_joueur_mut(1).unwrap().gui = arene_d_un_cadre("CadreDeTest", (0.0, 0.0, 1.0, 1.0));
        app.update();
        app.update();
        assert!(entites::<With<WidgetDuJoueur2>>(&mut app).is_empty(), "rien de dessine a un joueur");
    }

    /// TSK-991 etape 8 (conception § 3) : un bouton de la manette du joueur 2 devient `UseAction` de la
    /// VM 2 ; l'action de sa barre (grimoire du contexte 2) part par la session 2, sur sa cible ; la
    /// VM 1 ne voit rien. Un emplacement vide ne fait rien.
    #[test]
    fn tsk991_8_les_boutons_de_la_manette_lancent_les_sorts_du_joueur_2() {
        let (mut app, vm_1, vm_2) = app_a_deux(true);
        app.init_resource::<crate::ecran_partage::EntreesJoueur2>();
        let (tx, rx) = std::sync::mpsc::channel();
        let (_tx_ev, rx_ev) = std::sync::mpsc::channel();
        *app.world_mut().resource_mut::<Sessions>().secondaires[0].handle.get_mut().unwrap() = Some(quest3d_net::world::WorldHandle { events_rx: rx_ev, commands_tx: tx });
        {
            let mut c = app.world_mut().resource_mut::<Contextes>();
            let c = c.du_joueur_mut(1).unwrap();
            c.grimoire.bars = vec![crate::spell_ui::ActionBarState::default()];
            c.grimoire.bars[0].slots[1] = Some(crate::spell_ui::ActionSlot::Spell(133));
            c.cible.0 = Some(0xF130_0000_0000_0042);
        }
        for vm in [&vm_1, &vm_2] {
            vm.0.read().unwrap().state.write().action_slots.insert(2, quest3d_lua::state::ActionSlotData { slot: 2, action_type: "spell".into(), id: 133, ..Default::default() });
        }
        // TSK-991 etape 9 : l'avatar 2, dont la position sert de depart a son incantation.
        let depart = Vec3::new(100_020.0, 3.0, 45.0);
        app.world_mut().spawn((Transform::from_translation(depart), crate::sessions::AvatarSecondaire));
        app.update();
        let _ = rx.try_iter().count();
        // Croix droite (emplacement 2) et croix gauche (emplacement 4, vide).
        app.world_mut().resource_mut::<crate::ecran_partage::EntreesJoueur2>().emplacements = quest3d_multi::entrees::masque_des_emplacements(
            |b| matches!(b, bevy::input::gamepad::GamepadButton::DPadRight | bevy::input::gamepad::GamepadButton::DPadLeft),
            false,
        );
        app.update();
        let sorts: Vec<(u32, u64)> = rx.try_iter().filter_map(|c| if let quest3d_net::world::WorldCommand::CastSpell { spell_id, target_guid } = c { Some((spell_id, target_guid)) } else { None }).collect();
        assert_eq!(sorts, [(133, 0xF130_0000_0000_0042)], "le sort de l'emplacement 2, par la session 2, sur la cible du joueur 2");
        assert!(vm_2.0.read().unwrap().state.read().pending_actions.is_empty(), "demande consommee");
        assert!(vm_1.0.read().unwrap().state.read().pending_actions.is_empty(), "la VM 1 n'a rien recu");
        assert!(app.world().resource::<Contextes>().du_joueur(1).unwrap().recharges.is_on_cooldown(133), "recharge du joueur 2");
        assert!(!app.world().resource::<crate::spell_mechanics::SpellCooldowns>().is_on_cooldown(133), "pas celle du joueur 1");
        // TSK-991 etape 9 : incantation du joueur 2 partie de la position de son avatar (plus de l'origine),
        // interruptible au mouvement ; l'avatar n'a pas ete deplace par le lancement.
        let incantation = app.world().resource::<Contextes>().du_joueur(1).unwrap().incantation.clone();
        assert!(incantation.is_casting && incantation.interruptible_on_move, "Boule de feu : incantation du joueur 2");
        assert_eq!(incantation.start_pos, depart);
        let w = app.world_mut();
        assert_eq!(w.query_filtered::<&Transform, With<crate::sessions::AvatarSecondaire>>().single(w).unwrap().translation, depart);
        assert!(!app.world().resource::<crate::spell_mechanics::PlayerCastingState>().is_casting, "le joueur 1 n'incante pas");
    }

    // ---------------------------------------------------------------------------------------------
    // TSK-991 decisions 21 et 22 : menu du jeu et familles en plus de la VM 2.
    // ---------------------------------------------------------------------------------------------

    use quest3d_net::world::WorldCommand;
    use std::sync::mpsc::Receiver;

    const OBJET_1: u64 = 0x4000_0000_0000_0101;
    const OBJET_2: u64 = 0x4000_0000_0000_0201;
    const PNJ: u64 = 0xF130_0000_0000_0077;

    /// Branche des canaux de commandes a la session 2 et a la session 1 (connexion du joueur 1).
    fn brancher_les_sessions(app: &mut App) -> (Receiver<WorldCommand>, Receiver<WorldCommand>) {
        let (tx2, rx2) = std::sync::mpsc::channel();
        let (_ev2, rx_ev2) = std::sync::mpsc::channel();
        *app.world_mut().resource_mut::<Sessions>().secondaires[0].handle.get_mut().unwrap() = Some(quest3d_net::world::WorldHandle { events_rx: rx_ev2, commands_tx: tx2 });
        let (tx1, rx1) = std::sync::mpsc::channel();
        let (_ev1, rx_ev1) = std::sync::mpsc::channel();
        let c1 = crate::net_shared::WorldConnection::default();
        *c1.handle.lock().unwrap() = Some(quest3d_net::world::WorldHandle { events_rx: rx_ev1, commands_tx: tx1 });
        app.insert_resource(c1);
        (rx2, rx1)
    }

    /// Le joueur 1 porte l'objet 117 dans la premiere case de son sac a dos, le joueur 2 l'objet 6948
    /// (pierre de foyer) ; la VM 2 a son registre et ses sacs charges (comme a l'arrivee de la VM 2).
    fn preparer_les_sacs(app: &mut App) {
        {
            let mut noms = app.world_mut().resource_mut::<crate::net_entities::NameCache>();
            noms.item_guid_to_entry.insert(OBJET_1, 117);
            noms.item_guid_to_entry.insert(OBJET_2, 6948);
            noms.items.insert(117, crate::net_entities::ItemInfo { name: "Viande coriace".into(), quality: 1, ..Default::default() });
            noms.items.insert(6948, crate::net_entities::ItemInfo { name: "Pierre de foyer".into(), quality: 1, ..Default::default() });
        }
        app.world_mut().resource_mut::<PlayerStats>().backpack_items[0] = Some(OBJET_1);
        let mut c = app.world_mut().resource_mut::<Contextes>();
        let c = c.du_joueur_mut(1).unwrap();
        c.stats.backpack_items[0] = Some(OBJET_2);
        c.registre = registre_de_la_vm_2("wotlk-stock");
        c.config_des_sacs.is_initialized = true;
    }

    /// Un evenement recu par la session 2, applique a son contexte comme par son gestionnaire reduit.
    fn recu_par_la_session_2(app: &mut App, ev: quest3d_net::world::WorldEvent) {
        let mut donnees = crate::ecran_partage::DonneesJoueur2::default();
        let mut c = app.world_mut().resource_mut::<Contextes>();
        crate::routage_joueur_2::traiter(ev, c.du_joueur_mut(1).unwrap(), &mut donnees, None);
    }

    fn lien_de_la_case(vm: &LuaRuntime) -> String {
        eval_s(vm, "local _, _, _, _, _, _, lien = GetContainerItemInfo(0, 1) return lien")
    }

    /// TSK-991 decision 22 (conception § 3) : dans la VM 2, chaque famille ajoutee est alimentee par
    /// les donnees du joueur 2 (ses sacs, son butin, sa quete proposee, son journal, sa discussion),
    /// jamais par celles du joueur 1 ; chaque geste part par la session 2, en un seul paquet (prise de
    /// butin, acceptation de quete, deplacement d'objet par le curseur Lua) ; rien ne part par la
    /// session 1 et la VM 1 ne recoit rien.
    #[test]
    fn tsk991_22_les_familles_de_la_vm_2_sont_celles_du_joueur_2() {
        let (mut app, vm_1, vm_2) = app_a_deux(true);
        app.add_message::<quest3d_gui::input::GuiInputEvent>();
        let (rx2, rx1) = brancher_les_sessions(&mut app);
        preparer_les_sacs(&mut app);
        let ecoute = "DITS = 0 local f = CreateFrame('Frame') f:RegisterEvent('CHAT_MSG_SAY') f:SetScript('OnEvent', function() DITS = DITS + 1 end)";
        vm_1.0.read().unwrap().execute(ecoute).unwrap();
        vm_2.0.read().unwrap().execute(ecoute).unwrap();
        app.update();
        let mut envoyes_2: Vec<WorldCommand> = rx2.try_iter().collect();
        // Sacs : la case 1 du sac a dos de la VM 2 est l'objet du joueur 2.
        let lien = lien_de_la_case(&vm_2);
        assert!(lien.contains("item:6948") && lien.contains("Pierre de foyer"), "sac a dos du joueur 2 : {lien}");
        assert_eq!(lien_de_la_case(&vm_1), "", "la VM 1 n'a pas recu les sacs du joueur 2");
        // Deplacement d'objet par le curseur Lua unique de la VM 2 : un paquet, par la session 2.
        vm_2.0.read().unwrap().execute("PickupContainerItem(0, 1) PickupContainerItem(0, 2)").unwrap();
        app.update();
        envoyes_2.extend(rx2.try_iter());
        let echanges: Vec<_> = envoyes_2.iter().filter_map(|c| if let WorldCommand::SwapItem { src_bag, src_slot, dst_bag, dst_slot } = c { Some((*src_bag, *src_slot, *dst_bag, *dst_slot)) } else { None }).collect();
        assert_eq!(echanges, [(255, 23, 255, 24)], "un seul SwapItem, sac a dos case 1 -> case 2, par la session 2");
        // Butin du joueur 2.
        recu_par_la_session_2(
            &mut app,
            quest3d_net::world::WorldEvent::Loot(quest3d_net::world::loot::LootResponse {
                loot_guid: 0xF130_0000_0000_0042,
                loot_type: 1,
                money: 0,
                items: vec![quest3d_net::world::loot::LootItem { slot: 0, item_id: 6948, count: 1, display_id: 0, random_suffix: 0, random_property_id: 0, loot_slot_type: 0, is_quest_item: false }],
            }),
        );
        app.update();
        assert_eq!(eval_i(&vm_2, "return GetNumLootItems()"), 1, "butin du joueur 2 dans la VM 2");
        assert_eq!(eval_i(&vm_1, "return GetNumLootItems()"), 0, "rien dans la VM 1");
        assert!(app.world().get_resource::<crate::loot_ui::LootWindowState>().is_none_or(|b| b.current.is_none()), "le butin du joueur 1 reste ferme");
        vm_2.0.read().unwrap().execute("LootSlot(1)").unwrap();
        app.update();
        envoyes_2.extend(rx2.try_iter());
        assert_eq!(envoyes_2.iter().filter(|c| matches!(c, WorldCommand::AutoStoreLootItem(0))).count(), 1, "prise de butin : un paquet, par la session 2");
        // Quete proposee au joueur 2 (QuestFrame) puis acceptee.
        recu_par_la_session_2(
            &mut app,
            quest3d_net::world::WorldEvent::QuestDetails(Box::new(quest3d_net::world::gossip::QuestDetails { npc_guid: PNJ, quest_id: 33, title: "Les kobolds".into(), ..Default::default() })),
        );
        app.update();
        assert_eq!(eval_s(&vm_2, "return GetTitleText()"), "Les kobolds");
        assert_ne!(eval_s(&vm_1, "return GetTitleText()"), "Les kobolds");
        vm_2.0.read().unwrap().execute("AcceptQuest()").unwrap();
        app.update();
        envoyes_2.extend(rx2.try_iter());
        let acceptees: Vec<_> = envoyes_2.iter().filter_map(|c| if let WorldCommand::QuestgiverAcceptQuest { npc_guid, quest_id } = c { Some((*npc_guid, *quest_id)) } else { None }).collect();
        assert_eq!(acceptees, [(PNJ, 33)], "acceptation : un paquet, par la session 2");
        // Journal du joueur 2 (champs de son personnage) : sa quete, sa fiche demandee par sa session.
        let mut champs = quest3d_net::world::update_object::UpdateFields::default();
        champs.quest_log[0][0] = Some(33);
        let bloc = quest3d_net::world::update_object::ObjectUpdate::Values { guid: 2, fields: champs };
        {
            let mut c = app.world_mut().resource_mut::<Contextes>();
            assert!(crate::routage_joueur_2::fusionner_le_journal_propre(&bloc, 2, &mut c.du_joueur_mut(1).unwrap().journal));
        }
        app.update();
        envoyes_2.extend(rx2.try_iter());
        assert_eq!(eval_i(&vm_2, "return select(2, GetNumQuestLogEntries())"), 1, "journal du joueur 2 : une quete (et son en-tete)");
        assert_eq!(eval_i(&vm_1, "return select(2, GetNumQuestLogEntries())"), 0);
        assert!(envoyes_2.iter().any(|c| matches!(c, WorldCommand::QuestQuery { quest_id: 33 })), "fiche de sa quete demandee par la session 2");
        // Discussion : un /dire recu par la session 2 va a la VM 2 seulement.
        recu_par_la_session_2(
            &mut app,
            quest3d_net::world::WorldEvent::ChatMessage(quest3d_net::world::chat::ChatMessage {
                chat_type: quest3d_net::world::chat::CHAT_MSG_SAY,
                language: 0,
                sender_guid: 9,
                sender_name: Some("Kobold".into()),
                channel_name: None,
                text: "Pas la bougie !".into(),
                tag: 0,
            }),
        );
        app.update();
        assert_eq!(eval_i(&vm_2, "return DITS"), 1, "CHAT_MSG_SAY dans la VM 2");
        assert_eq!(eval_i(&vm_1, "return DITS"), 0, "pas dans la VM 1");
        // Rien n'est parti par la session 1, et la VM 1 n'a aucun geste en attente.
        assert_eq!(rx1.try_iter().count(), 0, "aucun paquet par la session 1");
        assert!(vm_1.0.read().unwrap().state.read().pending_item_moves.is_empty());
    }

    /// TSK-991 decision 21 : Start ouvre le menu FrameXML de la VM 2 (etat releve par la pile) ;
    /// Deconnexion (`Logout()` de la VM 2) ferme la session 2 seulement : demande de deconnexion par
    /// elle, aucun paquet par la session 1, le joueur 1 garde sa connexion.
    #[test]
    fn tsk991_21_deconnexion_ferme_la_session_2_seulement() {
        let (mut app, vm_1, vm_2) = app_a_deux(true);
        let (rx2, rx1) = brancher_les_sessions(&mut app);
        vm_2.0.read().unwrap().execute("local f = CreateFrame('Frame', 'GameMenuFrame') f:Hide()").unwrap();
        app.update();
        app.world_mut().resource_mut::<quest3d_multi::interface::joueur_2::MenuFrameXmlDuJoueur2>().demande = Some(quest3d_multi::interface::joueur_2::DemandeAuMenu2::Basculer);
        app.update();
        assert!(app.world().resource::<quest3d_multi::interface::joueur_2::MenuFrameXmlDuJoueur2>().ouvert, "Start : menu ouvert dans la VM 2");
        assert_eq!(eval_s(&vm_1, "return type(GameMenuFrame)"), "nil");
        vm_2.0.read().unwrap().execute("Quit()").unwrap();
        app.update();
        assert_eq!(app.world().resource::<Sessions>().secondaires.len(), 1, "Quit() de la VM 2 ignore");
        vm_2.0.read().unwrap().execute("Logout()").unwrap();
        app.update();
        assert!(app.world().resource::<Sessions>().secondaires.is_empty(), "session 2 fermee");
        assert!(rx2.try_iter().any(|c| matches!(c, WorldCommand::LogoutRequest)), "deconnexion demandee par la session 2");
        assert_eq!(rx1.try_iter().count(), 0, "rien par la session 1");
        assert!(app.world().resource::<crate::net_shared::WorldConnection>().handle.lock().unwrap().is_some(), "le joueur 1 garde sa connexion");
        assert!(!vm_1.0.read().unwrap().state.read().pending_logout);
    }

    /// TSK-991 decisions 21 et 22 : a un joueur (pas d'ecran partage), rien de nouveau : la pile ne
    /// tourne pas, le butin, la quete et les sacs prepares pour le joueur 2 n'arrivent nulle part,
    /// aucun paquet ne part, la session 2 n'est pas fermee par un `Logout()` de sa VM.
    #[test]
    fn tsk991_22_rien_de_nouveau_a_un_joueur() {
        let (mut app, vm_1, vm_2) = app_a_deux(false);
        app.add_message::<quest3d_gui::input::GuiInputEvent>();
        let (rx2, rx1) = brancher_les_sessions(&mut app);
        preparer_les_sacs(&mut app);
        recu_par_la_session_2(
            &mut app,
            quest3d_net::world::WorldEvent::QuestDetails(Box::new(quest3d_net::world::gossip::QuestDetails { npc_guid: PNJ, quest_id: 33, title: "Les kobolds".into(), ..Default::default() })),
        );
        vm_2.0.read().unwrap().execute("Logout()").unwrap();
        app.update();
        app.update();
        assert_eq!(app.world().resource::<VmJoueur2>().passages, 0);
        assert_eq!(lien_de_la_case(&vm_2), "");
        assert_eq!(lien_de_la_case(&vm_1), "");
        assert_ne!(eval_s(&vm_2, "return GetTitleText()"), "Les kobolds");
        assert_eq!(app.world().resource::<Sessions>().secondaires.len(), 1);
        assert_eq!(rx2.try_iter().count() + rx1.try_iter().count(), 0, "aucun paquet");
        assert!(app.world().get_resource::<crate::gossip_ui::GossipWindow>().is_none(), "aucune ressource de dialogue ajoutee au joueur 1");
    }

    /// TSK-991 (essai du 2026-12-03 : barre du joueur 2, guerrier niveau 80, couverte de « ? ») : dans
    /// la VM 2 reelle, une case vide ne montre plus le point d'interrogation, et la posture du guerrier
    /// donne sa barre (cases 73 et suivantes, `BonusActionBarFrame`) avec l'icone du sort ; l'entree en
    /// jeu ne bute plus sur `ChannelFrameAutoJoin`. Demande le pack FrameXML (`QUEST3D_MPQ_CLIENT`).
    #[test]
    fn tsk991_la_barre_du_guerrier_2_montre_ses_icones() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent (QUEST3D_MPQ_CLIENT) : test ignore");
            return;
        }
        let ecran = quest3d_gui::ui_scale::ecran_virtuel(960.0, 1080.0);
        let chargee = charger_la_vm_2("wotlk-stock", ecran).expect("VM 2 chargee");
        let engine = chargee.lua.0.read().unwrap();
        let texte = |code: &str| engine.lua.load(code).eval::<Option<String>>().unwrap().unwrap_or_default();
        // Entree en jeu : plus d'erreur sur la table des canaux.
        assert_eq!(texte("return type(ChannelFrameAutoJoin)"), "table");
        let erreur = texte("local ok, e = pcall(UIParent_OnEvent, UIParent, 'PLAYER_ENTERING_WORLD') return (not ok) and tostring(e) or ''");
        assert!(!erreur.contains("ChannelFrameAutoJoin"), "{erreur}");
        // Guerrier en posture de combat (forme 17) : page 1 vide, Frappe heroique en case 73.
        engine.state.write().contexte_de_cout.forme = 17;
        let mut cases = vec![(73u32, "spell", "Interface\\Icons\\Ability_Rogue_Ambush", 78u32, true, 0.0f32, 0.0f32, true)];
        for i in 1..=12u32 {
            cases.push((i, "empty", "Interface\\Icons\\INV_Misc_QuestionMark", 0, false, 0.0, 0.0, false));
        }
        crate::gui_host::sync_game_state_to_lua_action_bars(&engine, &cases).unwrap();
        let icone_1 = texte("return ActionButton1Icon:IsShown() and (ActionButton1Icon:GetTexture() or '') or 'cachee'");
        assert!(!icone_1.contains("QuestionMark"), "case vide sans point d'interrogation : {icone_1}");
        assert_eq!(texte("return tostring(HasAction(1))"), "false");
        // Sans table des formes (avant le correctif), la page restait la 1.
        assert_eq!(texte("return tostring(GetBonusBarOffset())"), "0");
        let barres: std::collections::HashMap<u8, u32> = [(17u8, 1u32), (18, 2), (19, 3)].into_iter().collect();
        assert!(poser_les_barres_de_forme(&engine, &barres));
        assert!(!poser_les_barres_de_forme(&engine, &barres), "posee une fois");
        assert_eq!(texte("return tostring(GetBonusBarOffset())"), "1");
        // Les evenements de barre tires suffisent : la barre de posture s'affiche, ses boutons a jour.
        assert_eq!(texte("return tostring(BonusActionBarFrame:IsShown())"), "true");
        assert_eq!(texte("return tostring(ActionButton_GetPagedID(BonusActionButton1))"), "73");
        assert_eq!(texte("return BonusActionButton1Icon:GetTexture()"), "Interface\\Icons\\Ability_Rogue_Ambush");
        assert_eq!(texte("return tostring(BonusActionButton1Icon:IsShown())"), "true");
        let icone_2 = texte("return BonusActionButton2Icon:IsShown() and (BonusActionButton2Icon:GetTexture() or '') or 'cachee'");
        assert!(!icone_2.contains("QuestionMark"), "{icone_2}");
    }
}
