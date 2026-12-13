//! Dialogues avec les PNJ sous le FrameXML (TSK-544) : `GossipFrame.xml` et
//! `QuestFrame.xml` lisent le dialogue que le reseau a deja ouvert
//! (`GossipWindow`), et leurs gestes repartent par les memes commandes que
//! la fenetre native (`gossip_native`).

use std::collections::HashMap;

use bevy::prelude::*;
use quest3d_gui::GuiState;
use quest3d_lua::{DialogueLua, EtapeDialogue, IntentionDialogue, ObjetDeQuete, QueteDuMenu};
use quest3d_net::world::gossip::{GossipMessage, GossipQuestItem, QuestRewardItem};
use quest3d_net::world::WorldCommand;

use crate::gossip_native::{classify_option, query_missing_reward_items, GossipCommand};
use crate::gossip_ui::GossipWindow;
use crate::gui_host::{UiFamily, UiFamilyRegistry};

/// Textes d'accueil recus (`SMSG_NPC_TEXT_UPDATE`), par identifiant :
/// (masculin, feminin).
#[derive(Resource, Default)]
pub struct TextesDesPnj(pub HashMap<u32, (String, String)>);

/// Type d'option du client (`GossipFrame`), par icone du serveur.
const TYPES_D_OPTION: [&str; 11] =
    ["gossip", "vendor", "taxi", "trainer", "healer", "binder", "banker", "petition", "tabard", "battlemaster", "gossip"];

/// Statuts de quete du menu qui designent une quete a rendre.
fn a_rendre(q: &GossipQuestItem, dans_le_journal: bool) -> bool {
    dans_le_journal || matches!(q.quest_icon, 5 | 6 | 9 | 10)
}

/// Les variables du texte (`$N` nom, `$C` classe, `$R` race, `$B` saut de
/// ligne, `$Gmasculin:feminin;`), comme le client les remplace.
pub fn substituer(texte: &str, nom: &str, classe: &str, race: &str, feminin: bool) -> String {
    let mut sortie = String::with_capacity(texte.len());
    let mut car = texte.chars().peekable();
    while let Some(c) = car.next() {
        if c != '$' {
            sortie.push(c);
            continue;
        }
        match car.next() {
            Some('N' | 'n') => sortie.push_str(nom),
            Some('C' | 'c') => sortie.push_str(classe),
            Some('R' | 'r') => sortie.push_str(race),
            Some('B' | 'b') => sortie.push('\n'),
            Some('G' | 'g') => {
                let reste: String = car.by_ref().take_while(|&c| c != ';').collect();
                let (m, f) = reste.split_once(':').unwrap_or((&reste, &reste));
                sortie.push_str(if feminin { f } else { m }.trim());
            }
            Some(autre) => {
                sortie.push('$');
                sortie.push(autre);
            }
            None => sortie.push('$'),
        }
    }
    sortie
}

pub(crate) fn objet(o: &QuestRewardItem, noms: &crate::net_entities::NameCache, icones: Option<&crate::icon_cache::IconCache>) -> ObjetDeQuete {
    let info = noms.items.get(&o.item_id);
    let affichage = info.map(|i| i.display_id).unwrap_or(o.display_info_id);
    ObjetDeQuete {
        nom: info.map(|i| i.name.clone()).unwrap_or_default(),
        icone: icones
            .and_then(|c| c.get_item_icon_name(affichage))
            .map(|n| format!("Interface\\Icons\\{n}"))
            .unwrap_or_else(|| "Interface\\Icons\\INV_Misc_QuestionMark".into()),
        nombre: o.count,
        qualite: info.map(|i| i.quality as i32).unwrap_or(1),
    }
}

/// Ce que le reseau a ouvert, et les listes du menu telles qu'indexees par
/// le FrameXML (proposees, en cours).
struct Ouvert {
    npc: u64,
    menu: Option<GossipMessage>,
    proposees: Vec<GossipQuestItem>,
    en_cours: Vec<GossipQuestItem>,
    quete: u32,
}

#[derive(Default)]
pub struct EtatDialogueLua {
    dernier: DialogueLua,
    texte_demande: Option<u32>,
    objets_demandes: Option<u32>,
    fondu: bool,
    defilements: Vec<(String, i32)>,
}

#[allow(clippy::too_many_arguments)]
pub fn sync_lua_dialogue_system(
    registry: Option<Res<UiFamilyRegistry>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut fenetre: ResMut<GossipWindow>,
    journal: Res<crate::net_entities::QuestLog>,
    noms: Res<crate::net_entities::NameCache>,
    icones: Option<Res<crate::icon_cache::IconCache>>,
    textes: Res<TextesDesPnj>,
    noms_du_client: Option<Res<crate::social::NomsDuClient>>,
    apparence: Res<crate::net_movement::LocalPlayerAppearance>,
    world_conn: Res<crate::net_movement::WorldConnection>,
    windows: Query<&Window>,
    remote_query: Query<(&crate::net_entities::RemoteEntity, Option<&crate::net_entities::NameplateStats>)>,
    mut gui_state: ResMut<GuiState>,
    mut etat: Local<EtatDialogueLua>,
) {
    if !registry.is_some_and(|r| r.is_lua(UiFamily::Dialogue)) {
        return;
    }
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };
    let icones = icones.as_deref();
    let dans_le_journal = |id: u32| journal.entries.iter().flatten().any(|e| e.quest_id == id);
    let noms_du_client = noms_du_client.as_deref();
    let classe = noms_du_client.and_then(|n| n.classe(apparence.class as u32)).unwrap_or_default().to_string();
    let race = noms_du_client.and_then(|n| n.race(apparence.race as u32)).unwrap_or_default().to_string();
    let texte = |t: &str| substituer(t, &apparence.name, &classe, &race, apparence.gender == 1);

    let mut d = DialogueLua::default();
    let mut a_interroger: Option<(u32, u64, Vec<QuestRewardItem>)> = None;
    let ouvert = match &*fenetre {
        GossipWindow::Closed => None,
        GossipWindow::Menu(m) => {
            let (en_cours, proposees): (Vec<_>, Vec<_>) =
                m.quests.iter().cloned().partition(|q| a_rendre(q, dans_le_journal(q.quest_id)));
            d.etape = EtapeDialogue::Menu;
            d.texte_pnj = textes
                .0
                .get(&m.title_text_id)
                .map(|(masc, fem)| texte(if apparence.gender == 1 && !fem.is_empty() { fem } else { masc }))
                .unwrap_or_default();
            d.options = m
                .options
                .iter()
                .map(|o| (o.text.clone(), TYPES_D_OPTION.get(o.icon as usize).unwrap_or(&"gossip").to_string()))
                .collect();
            let q = |x: &GossipQuestItem, fini: bool| QueteDuMenu {
                titre: x.title.clone(),
                niveau: x.quest_level,
                triviale: matches!(x.quest_icon, 2..=4),
                repetable: x.is_repeatable != 0,
                terminee: fini,
            };
            d.quetes_proposees = proposees.iter().map(|x| q(x, false)).collect();
            d.quetes_en_cours = en_cours.iter().map(|x| q(x, matches!(x.quest_icon, 5 | 6 | 9 | 10))).collect();
            Some(Ouvert { npc: m.npc_guid, menu: Some(m.clone()), proposees, en_cours, quete: 0 })
        }
        GossipWindow::Details(q) => {
            d.etape = EtapeDialogue::Detail;
            d.quete = q.quest_id;
            d.titre = q.title.clone();
            d.texte = texte(&q.details);
            d.objectifs = texte(&q.objectives);
            d.groupe_suggere = q.suggested_players;
            d.choix = q.reward_choice_items.iter().map(|o| objet(o, &noms, icones)).collect();
            d.recompenses = q.reward_items.iter().map(|o| objet(o, &noms, icones)).collect();
            d.argent = q.reward_money;
            d.xp = q.reward_xp;
            a_interroger = Some((q.quest_id, q.npc_guid, [q.reward_choice_items.clone(), q.reward_items.clone()].concat()));
            Some(Ouvert { npc: q.npc_guid, menu: None, proposees: vec![], en_cours: vec![], quete: q.quest_id })
        }
        GossipWindow::RequestItems(q) => {
            d.etape = EtapeDialogue::Progression;
            d.quete = q.quest_id;
            d.titre = q.title.clone();
            d.texte = texte(&q.completion_text);
            d.terminable = q.completable;
            Some(Ouvert { npc: q.npc_guid, menu: None, proposees: vec![], en_cours: vec![], quete: q.quest_id })
        }
        GossipWindow::OfferReward(q) => {
            d.etape = EtapeDialogue::Recompense;
            d.quete = q.quest_id;
            d.titre = q.title.clone();
            d.texte = texte(&q.reward_text);
            d.choix = q.reward_choice_items.iter().map(|o| objet(o, &noms, icones)).collect();
            d.recompenses = q.reward_items.iter().map(|o| objet(o, &noms, icones)).collect();
            d.argent = q.reward_money;
            d.xp = q.reward_xp;
            a_interroger = Some((q.quest_id, q.npc_guid, [q.reward_choice_items.clone(), q.reward_items.clone()].concat()));
            Some(Ouvert { npc: q.npc_guid, menu: None, proposees: vec![], en_cours: vec![], quete: q.quest_id })
        }
    };

    // Noms des objets de recompense : demandes une fois par quete affichee.
    if let Some((quete, npc, objets)) = a_interroger {
        if etat.objets_demandes != Some(quete) {
            etat.objets_demandes = Some(quete);
            query_missing_reward_items(&objets, &noms, npc, &world_conn);
        }
    }

    // Texte d'accueil : demande une fois par menu.
    if let Some(m) = ouvert.as_ref().and_then(|o| o.menu.as_ref()) {
        if !textes.0.contains_key(&m.title_text_id) && etat.texte_demande != Some(m.title_text_id) {
            etat.texte_demande = Some(m.title_text_id);
            world_conn.send(WorldCommand::NpcTextQuery { text_id: m.title_text_id, npc_guid: m.npc_guid });
        }
    }

    // Gestes du joueur.
    let gestes = std::mem::take(&mut engine.state.write().intentions_dialogue);
    let mut fermer = false;
    if let Some(o) = ouvert.as_ref() {
        for geste in gestes {
            let commande = match geste {
                IntentionDialogue::Option(i) => {
                    o.menu.as_ref().and_then(|m| m.options.get(i as usize - 1).map(|opt| classify_option(opt, m.menu_id)))
                }
                IntentionDialogue::QueteProposee(i) => {
                    o.proposees.get(i as usize - 1).map(|q| GossipCommand::QueryQuest { quest_id: q.quest_id })
                }
                IntentionDialogue::QueteEnCours(i) => {
                    o.en_cours.get(i as usize - 1).map(|q| GossipCommand::CompleteActiveQuest { quest_id: q.quest_id })
                }
                IntentionDialogue::Accepter => Some(GossipCommand::AcceptQuest { quest_id: o.quete }),
                IntentionDialogue::Terminer => Some(GossipCommand::RequestReward { quest_id: o.quete }),
                IntentionDialogue::Recompense(choix) => {
                    Some(GossipCommand::ChooseReward { quest_id: o.quete, reward_index: choix.saturating_sub(1) })
                }
                IntentionDialogue::FermerMenu | IntentionDialogue::FermerQuete => None,
            };
            // Une fermeture ne vise que son genre de fenetre (cf. `FermerMenu`).
            let hors_sujet = match geste {
                IntentionDialogue::FermerMenu => o.menu.is_none(),
                IntentionDialogue::FermerQuete => o.menu.is_some(),
                _ => false,
            };
            if hors_sujet {
                continue;
            }
            // TSK-1000 : fermer la fenetre de quete le dit au serveur (`CMSG_QUESTGIVER_CANCEL`).
            if matches!(geste, IntentionDialogue::FermerQuete) {
                world_conn.send(WorldCommand::QuestgiverCancel);
            }
            if let Some(c) = commande {
                let paquet = crate::gossip_native::commande_reseau(c, o.npc);
                info!("[dialogue] geste {geste:?} (quete {}, PNJ {:#x})", o.quete.max(o.en_cours.first().map_or(0, |q| q.quest_id)), o.npc);
                world_conn.send(paquet);
            }
            // Le serveur rouvrira la fenetre suivante ; comme la fenetre
            // native, celle-ci se ferme a chaque geste.
            fermer = true;
        }
    }
    if fermer {
        *fenetre = GossipWindow::Closed;
        d = DialogueLua::default();
    }

    // Le texte d'une quete apparait par fondu (`UIFrameFadeIn`, avance par
    // l'`OnUpdate` du FrameXML) : l'arene exportee a l'evenement le tient a
    // alpha 0. Tant qu'un fondu court, et une fois a sa fin, on reexporte.
    let fondu = d.etape != EtapeDialogue::Aucun
        && engine.lua.load("return FADEFRAMES ~= nil and #FADEFRAMES > 0").eval::<bool>().unwrap_or(false);
    let fin_de_fondu = std::mem::replace(&mut etat.fondu, fondu);
    if d == etat.dernier {
        // Un geste (molette, barre) a fait defiler une fenetre du dialogue.
        let defilements = crate::gui_host::etat_des_defilements(&engine.lua, &gui_state, &UiFamily::Dialogue.root_frames());
        if fondu || fin_de_fondu || defilements != etat.defilements {
            reexporter(&engine, &windows, &mut gui_state);
            etat.defilements = crate::gui_host::etat_des_defilements(&engine.lua, &gui_state, &UiFamily::Dialogue.root_frames());
        }
        return;
    }
    let evenements: &[&str] = match d.etape {
        EtapeDialogue::Aucun => &["GOSSIP_CLOSED", "QUEST_FINISHED"],
        EtapeDialogue::Menu => &["GOSSIP_SHOW"],
        EtapeDialogue::Detail => &["QUEST_DETAIL"],
        EtapeDialogue::Progression => &["QUEST_PROGRESS"],
        EtapeDialogue::Recompense => &["QUEST_COMPLETE"],
    };
    // Passer du menu a une quete ferme le menu, comme le client.
    let quitte_le_menu = etat.dernier.etape == EtapeDialogue::Menu && d.etape != EtapeDialogue::Menu && d.etape != EtapeDialogue::Aucun;
    etat.dernier = d.clone();
    let interlocuteur = ouvert.as_ref().filter(|_| !fermer).map(|o| crate::gui_host::unite_distante(o.npc, &remote_query, &noms));
    {
        let mut st = engine.state.write();
        st.dialogue = d;
        st.interlocuteur = interlocuteur;
    }
    if quitte_le_menu {
        let _ = engine.fire_event("GOSSIP_CLOSED", &[]);
    }
    for e in evenements {
        info!("[dialogue] {e}");
        if let Err(err) = engine.fire_event(e, &[]) {
            warn!("[dialogue] {e} en echec : {err}");
        }
    }
    reexporter(&engine, &windows, &mut gui_state);
}

fn reexporter(engine: &quest3d_lua::LuaEngine, windows: &Query<&Window>, gui_state: &mut GuiState) {
    if let Ok(window) = windows.single() {
        let screen = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());
        let racines = UiFamily::Dialogue.root_frames();
        let sub = crate::gui_host::build_widget_arena_from_lua(&engine.lua, &racines);
        crate::gui_host::merge_lua_sub_arena_into_gui_state(gui_state, sub, &racines, screen);
        // La plage depend de la mise en page qu'on vient de faire ; si elle a
        // change, le FrameXML a pu montrer ou cacher la barre : une passe de plus.
        if crate::gui_host::mettre_a_jour_les_plages_de_defilement(&engine.lua, gui_state, &racines) {
            let sub = crate::gui_host::build_widget_arena_from_lua(&engine.lua, &racines);
            crate::gui_host::merge_lua_sub_arena_into_gui_state(gui_state, sub, &racines, screen);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_variables_du_texte_sont_remplacees() {
        assert_eq!(
            substituer("Salut $N, jeune $r $c.$B$GMonsieur:Madame;", "Locki", "Guerrier", "Humain", true),
            "Salut Locki, jeune Humain Guerrier.\nMadame"
        );
        assert_eq!(substituer("Prix : 5$", "", "", "", false), "Prix : 5$");
    }
}
