//! Journal des quetes sous le FrameXML (TSK-544, palier 2) : `QuestLogFrame.xml`
//! lit le journal du serveur (`net_entities::QuestLog`, 25 emplacements) et
//! la fiche de chaque quete (`SMSG_QUEST_QUERY_RESPONSE`), et ses gestes
//! repartent au serveur (abandon).

use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use quest3d_net::world::gossip::QuestQueryResponse;

/// Fiches de quete recues du serveur, et celles deja demandees.
#[derive(Resource, Default)]
pub struct FichesDeQuete {
    pub fiches: HashMap<u32, QuestQueryResponse>,
    pub demandees: HashSet<u32>,
    /// Noms de creatures et d'objets deja demandes (une fois chacun).
    pub noms_demandes: HashSet<Nom>,
}

/// Un nom a demander au serveur.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Nom {
    Creature(u32),
    Objet(u32),
}

use quest3d_gui::GuiState;
use quest3d_lua::state::{IntentionJournal, ObjectifDuJournal, QueteDuJournal};
use quest3d_net::world::gossip::QuestRewardItem;
use quest3d_net::world::WorldCommand;

use crate::gui_host::{UiFamily, UiFamilyRegistry};
use crate::net_entities::{NameCache, PlayerStats, QuestLog, QuestLogEntry, QuestTitles};

/// Etat du systeme entre deux images.
#[derive(Default)]
pub struct EtatJournalLua {
    dernier: Vec<QueteDuJournal>,
    dernier_terminees: Vec<QueteDuJournal>,
    dernier_onglet: u8,
    signature: String,
    derniere_zone: String,
    dernieres_terminees: HashSet<u32>,
}

/// Nombre d'exemplaires d'un objet dans le sac a dos et les sacs equipes.
fn nombre_dans_les_sacs(stats: &PlayerStats, noms: &NameCache, entree: u32) -> u32 {
    let sacs = noms.container_slots.values().flat_map(|s| s.iter().flatten());
    stats
        .backpack_items
        .iter()
        .flatten()
        .chain(sacs)
        .filter(|g| noms.item_guid_to_entry.get(g) == Some(&entree))
        .map(|g| noms.item_guid_to_count.get(g).copied().unwrap_or(1))
        .sum()
}

/// Les objectifs d'une quete, textes composes comme le client
/// (`QUEST_MONSTERS_KILLED`, `QUEST_OBJECTS_FOUND`, `QUEST_ITEMS_NEEDED`).
fn tableaux(
    fiche: &QuestQueryResponse,
    entree: &QuestLogEntry,
    stats: &PlayerStats,
    noms: &NameCache,
    manquants: &mut Vec<Nom>,
) -> Vec<ObjectifDuJournal> {
    let mut v = Vec::new();
    for (i, &(cible, requis)) in fiche.required_npc_or_go.iter().enumerate() {
        if requis == 0 || cible == 0 {
            continue;
        }
        let objet = cible & 0x8000_0000 != 0;
        let id = cible & 0x7FFF_FFFF;
        let fait = if entree.complete { requis } else { (entree.counts[i] as u32).min(requis) };
        let texte_fiche = fiche.objective_texts[i].trim();
        let texte = if !texte_fiche.is_empty() {
            format!("{texte_fiche}: {fait}/{requis}")
        } else if objet {
            format!("?: {fait}/{requis}")
        } else {
            match noms.creatures.get(&id) {
                Some(nom) => format!("{nom} slain: {fait}/{requis}"),
                None => {
                    manquants.push(Nom::Creature(id));
                    format!("? slain: {fait}/{requis}")
                }
            }
        };
        v.push(ObjectifDuJournal { texte, genre: if objet { "object" } else { "monster" }.into(), fini: fait >= requis });
    }
    for &(id, requis) in &fiche.required_items {
        if requis == 0 || id == 0 {
            continue;
        }
        let fait = nombre_dans_les_sacs(stats, noms, id).min(requis);
        let info = noms.items.get(&id);
        if !info.is_some_and(|i| i.du_serveur) {
            manquants.push(Nom::Objet(id));
        }
        let nom = info.map_or_else(|| "?".to_string(), |i| i.name.clone());
        v.push(ObjectifDuJournal { texte: format!("{nom}: {fait}/{requis}"), genre: "item".into(), fini: fait >= requis });
    }
    v
}

/// Alimente `QuestLogFrame` depuis le journal du serveur et renvoie ses
/// gestes (abandon).
#[allow(clippy::too_many_arguments)]
pub fn sync_lua_journal_system(
    registry: Option<Res<UiFamilyRegistry>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    journal: Res<QuestLog>,
    titres: Res<QuestTitles>,
    mut fiches: ResMut<FichesDeQuete>,
    noms: Res<NameCache>,
    icones: Option<Res<crate::icon_cache::IconCache>>,
    noms_du_client: Option<Res<crate::social::NomsDuClient>>,
    apparence: Res<crate::net_movement::LocalPlayerAppearance>,
    stats: Res<PlayerStats>,
    completed_quests: Option<Res<crate::quest_tracker::CompletedQuests>>,
    world_conn: Res<crate::net_movement::WorldConnection>,
    windows: Query<&Window>,
    mut gui_state: ResMut<GuiState>,
    mut etat: Local<EtatJournalLua>,
) {
    if !registry.is_some_and(|r| r.is_lua(UiFamily::Quest)) {
        return;
    }
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };
    let noms_du_client = noms_du_client.as_deref();
    let classe = noms_du_client.and_then(|n| n.classe(apparence.class as u32)).unwrap_or_default().to_string();
    let race = noms_du_client.and_then(|n| n.race(apparence.race as u32)).unwrap_or_default().to_string();
    let texte = |t: &str| crate::dialogue_lua::substituer(t, &apparence.name, &classe, &race, apparence.gender == 1);
    let niveau_joueur = stats.level.unwrap_or(1) as i32;

    // Fiches manquantes : une demande par quete.
    for e in journal.entries.iter().flatten() {
        if !fiches.fiches.contains_key(&e.quest_id) && fiches.demandees.insert(e.quest_id) {
            world_conn.send(WorldCommand::QuestQuery { quest_id: e.quest_id });
        }
    }
    let mut manquants = Vec::new();

    let objet_de = |&(item_id, count): &(u32, u32)| {
        crate::dialogue_lua::objet(&QuestRewardItem { item_id, count, display_info_id: 0 }, &noms, icones.as_deref())
    };
    let mut quetes = Vec::new();
    for (emplacement, e) in journal.entries.iter().enumerate() {
        let Some(e) = e else { continue };
        let fiche = fiches.fiches.get(&e.quest_id);
        let titre = fiche
            .map(|f| f.title.clone())
            .filter(|t| !t.is_empty())
            .or_else(|| titres.0.get(&e.quest_id).map(|t| t.title.clone()))
            .unwrap_or_else(|| format!("#{}", e.quest_id));
        let groupe = fiche.map_or(0, |f| f.zone_or_sort);
        let entete = match groupe {
            g if g > 0 => noms_du_client.and_then(|n| n.zone(g as u32)).map(str::to_string),
            g if g < 0 => noms_du_client.and_then(|n| n.categorie_de_quete((-g) as u32)).map(str::to_string),
            _ => None,
        }
        .unwrap_or_else(|| "Other".into());
        let zone = (groupe > 0)
            .then(|| noms_du_client.and_then(|n| n.zone_racine(groupe as u32)))
            .flatten()
            .unwrap_or_default()
            .to_string();
        let mut q = QueteDuJournal {
            quest_id: e.quest_id,
            emplacement: emplacement as u8,
            titre,
            niveau: fiche.map_or(0, |f| if f.level < 0 { niveau_joueur } else { f.level }),
            groupe,
            entete,
            zone,
            terminee: e.complete,
            echouee: e.failed,
            ..Default::default()
        };
        if let Some(f) = fiche {
            q.groupe_suggere = f.suggested_players;
            q.description = texte(&f.details);
            q.objectifs = texte(&f.objectives);
            q.texte_de_fin = texte(&f.completed_text);
            q.tableaux = tableaux(f, e, &stats, &noms, &mut manquants);
            q.recompenses = f.reward_items.iter().map(objet_de).collect();
            q.choix = f.reward_choice_items.iter().map(objet_de).collect();
            q.argent = f.reward_money;
            for &(id, _) in f.reward_items.iter().chain(&f.reward_choice_items) {
                if !noms.items.get(&id).is_some_and(|i| i.du_serveur) {
                    manquants.push(Nom::Objet(id));
                }
            }
        } else if let Some(t) = titres.0.get(&e.quest_id) {
            q.description = texte(&t.details);
            q.objectifs = texte(&t.objectives);
        }
        quetes.push(q);
    }
    for nom in manquants {
        if fiches.noms_demandes.insert(nom) {
            world_conn.send(match nom {
                Nom::Creature(entry) => WorldCommand::QueryCreatureName { entry, guid: 0 },
                Nom::Objet(entry) => WorldCommand::QueryItem { entry, guid: 0 },
            });
        }
    }

    // TSK-744 : Synchronisation des quêtes terminées avec le LuaGameState.
    let mut terminees = Vec::new();
    if let Some(ref comp) = completed_quests {
        if comp.quest_ids != etat.dernieres_terminees {
            etat.dernieres_terminees = comp.quest_ids.clone();
            engine.state.write().quetes_terminees = comp.quest_ids.clone();
            if let Err(err) = engine.fire_event("QUEST_QUERY_COMPLETE", &[]) {
                warn!("[journal] QUEST_QUERY_COMPLETE en échec : {err}");
            }
        }
        for &qid in &comp.quest_ids {
            if !fiches.fiches.contains_key(&qid) && fiches.demandees.insert(qid) {
                world_conn.send(WorldCommand::QuestQuery { quest_id: qid });
            }
            let fiche = fiches.fiches.get(&qid);
            let titre = fiche
                .map(|f| f.title.clone())
                .filter(|t| !t.is_empty())
                .or_else(|| titres.0.get(&qid).map(|t| t.title.clone()))
                .unwrap_or_else(|| format!("#{qid}"));
            let groupe = fiche.map_or(0, |f| f.zone_or_sort);
            let entete = match groupe {
                g if g > 0 => noms_du_client.and_then(|n| n.zone(g as u32)).map(str::to_string),
                g if g < 0 => noms_du_client.and_then(|n| n.categorie_de_quete((-g) as u32)).map(str::to_string),
                _ => None,
            }
            .unwrap_or_else(|| "Other".into());
            let zone = (groupe > 0)
                .then(|| noms_du_client.and_then(|n| n.zone_racine(groupe as u32)))
                .flatten()
                .unwrap_or_default()
                .to_string();
            let mut q = QueteDuJournal {
                quest_id: qid,
                emplacement: 255,
                titre,
                niveau: fiche.map_or(0, |f| if f.level < 0 { niveau_joueur } else { f.level }),
                groupe,
                entete,
                zone,
                terminee: true,
                echouee: false,
                ..Default::default()
            };
            if let Some(f) = fiche {
                q.groupe_suggere = f.suggested_players;
                q.description = texte(&f.details);
                q.objectifs = texte(&f.objectives);
                q.texte_de_fin = texte(&f.completed_text);
                q.recompenses = f.reward_items.iter().map(objet_de).collect();
                q.choix = f.reward_choice_items.iter().map(objet_de).collect();
                q.argent = f.reward_money;
            } else if let Some(t) = titres.0.get(&qid) {
                q.description = texte(&t.details);
                q.objectifs = texte(&t.objectives);
            }
            terminees.push(q);
        }
        terminees.sort_by(|a, b| a.entete.cmp(&b.entete).then(a.niveau.cmp(&b.niveau)).then(a.titre.cmp(&b.titre)));
    }

    // Gestes du joueur.
    let gestes = std::mem::take(&mut engine.state.write().intentions_journal);
    for geste in gestes {
        match geste {
            IntentionJournal::Abandonner { emplacement, quest_id } => {
                info!("[journal] abandon de la quete {quest_id} (emplacement {emplacement})");
                world_conn.send(WorldCommand::QuestLogRemoveQuest { slot: emplacement });
            }
            IntentionJournal::InterrogerQuetesTerminees => {
                info!("[journal] interrogation des quêtes terminées (0x500)");
                world_conn.send(WorldCommand::QueryQuestsCompleted);
            }
        }
    }

    let zone = engine.state.read().zone_courante.zone.clone();
    let zone_changee = zone != etat.derniere_zone;
    etat.derniere_zone = zone;
    let onglet_courant = engine.state.read().journal_onglet;
    let onglet_change = onglet_courant != etat.dernier_onglet;
    etat.dernier_onglet = onglet_courant;

    // Un en-tete replie ou deplie : la liste change sans que les quetes
    // changent. Sans l'annonce, les lignes restaient celles d'avant et un clic
    // sur l'ancienne ligne 4 choisissait une entree qui n'existait plus
    // (detail vide).
    let repli = std::mem::take(&mut engine.state.write().journal_a_annoncer);
    let terminees_change = terminees != etat.dernier_terminees;
    let change = quetes != etat.dernier || repli || onglet_change || (onglet_courant == 2 && terminees_change);
    if change || terminees_change {
        etat.dernier = quetes.clone();
        etat.dernier_terminees = terminees.clone();
        {
            let mut st = engine.state.write();
            st.journal = quetes;
            st.journal_terminees = terminees;
            let lignes = st.lignes_du_journal().len();
            if st.journal_selection > lignes {
                st.journal_selection = 0;
            }
            let presentes: HashSet<u32> = st.journal.iter().map(|q| q.quest_id).collect();
            st.journal_suivies.retain(|id| presentes.contains(id));
        }
        // `WatchFrame_Update` pose `updating` a l'entree et ne le retire qu'a
        // la sortie : un premier appel interrompu (geometrie pas encore
        // resolue au chargement) le laissait vrai, et tout appel suivant
        // repartait aussitot -- le suivi restait vide sans erreur. Hors d'un
        // appel, il ne peut pas etre vrai.
        let _ = engine.lua.load("if WatchFrame then WatchFrame.updating = nil end").exec();
        for ev in ["QUEST_LOG_UPDATE", "UNIT_QUEST_LOG_CHANGED"] {
            let args: &[&str] = if ev == "UNIT_QUEST_LOG_CHANGED" { &["player"] } else { &[] };
            if let Err(err) = engine.fire_event(ev, args) {
                warn!("[journal] {ev} en echec : {err}");
            }
        }
    }
    // Les quetes de la carte courante (`QuestMapUpdateAllQuests`) derivent du
    // journal et de la zone : le client annonce leur changement par
    // `QUEST_POI_UPDATE`, sur lequel le suivi les relit.
    if change || zone_changee {
        if let Err(err) = engine.fire_event("QUEST_POI_UPDATE", &[]) {
            warn!("[journal] QUEST_POI_UPDATE en echec : {err}");
        }
    }

    // Reexport : donnees changees, ou geste du joueur pendant que le journal
    // est ouvert (selection, defilement de la liste, onglet, repli).
    let signature: String = engine
        .lua
        .load(
            r#"
            if WatchFrame and WatchFrame.updating then WatchFrame.updating = nil end
            local suivi = (WatchFrameTitle and WatchFrameTitle:GetText() or "") .. GetNumQuestWatches()
            if not (QuestLogFrame and QuestLogFrame:IsShown()) then return "ferme:" .. suivi end
            local barre = QuestLogScrollFrameScrollBar
            return table.concat({
                suivi,
                GetQuestLogSelection(),
                barre and math.floor(barre:GetValue()) or 0,
                __generation_affichage or 0,
                (QuestLogDetailFrame and QuestLogDetailFrame:IsShown()) and 1 or 0,
                GetQuestLogTab and GetQuestLogTab() or 1,
            }, ":")
        "#,
        )
        .eval()
        .unwrap_or_default();
    if !change && signature == etat.signature {
        return;
    }
    etat.signature = signature;
    if let Ok(window) = windows.single() {
        let screen = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());
        let racines = UiFamily::Quest.root_frames();
        let sub = crate::gui_host::build_widget_arena_from_lua(&engine.lua, &racines);
        crate::gui_host::merge_lua_sub_arena_into_gui_state(&mut gui_state, sub, &racines, screen);
        if crate::gui_host::mettre_a_jour_les_plages_de_defilement(&engine.lua, &gui_state, &racines) {
            let sub = crate::gui_host::build_widget_arena_from_lua(&engine.lua, &racines);
            crate::gui_host::merge_lua_sub_arena_into_gui_state(&mut gui_state, sub, &racines, screen);
        }
    }
}
