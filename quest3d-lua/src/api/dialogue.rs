//! API C des dialogues avec les PNJ (`GossipFrame`, `QuestFrame`, TSK-544).
//!
//! L'hote tient `dialogue` a jour et tire `GOSSIP_SHOW`, `QUEST_DETAIL`,
//! `QUEST_PROGRESS`, `QUEST_COMPLETE`, `GOSSIP_CLOSED` et `QUEST_FINISHED` ;
//! chaque geste part en `intentions_dialogue`.

use std::sync::Arc;

use mlua::prelude::*;
use parking_lot::RwLock;

use crate::state::{IntentionDialogue, LuaGameState, ObjetDeQuete, QueteDuMenu};

fn pousser(lua: &Lua, state: &Arc<RwLock<LuaGameState>>, nom: &str, geste: fn(Option<u32>) -> IntentionDialogue) -> LuaResult<()> {
    let st = state.clone();
    lua.globals().set(nom, lua.create_function(move |_, i: Option<u32>| {
        st.write().intentions_dialogue.push(geste(i));
        Ok(())
    })?)
}

/// Lit une liste du dialogue sous le verrou.
fn lire<T>(state: &Arc<RwLock<LuaGameState>>, f: impl Fn(&crate::state::DialogueLua) -> T) -> T {
    f(&state.read().dialogue)
}

fn objets<'a>(d: &'a crate::state::DialogueLua, genre: &str) -> &'a [ObjetDeQuete] {
    match genre {
        "required" => &d.requis,
        "choice" => &d.choix,
        _ => &d.recompenses,
    }
}

fn quetes(lua: &Lua, liste: &[QueteDuMenu], proposees: bool) -> LuaResult<LuaMultiValue> {
    let mut v = Vec::new();
    for q in liste {
        v.push(LuaValue::String(lua.create_string(&q.titre)?));
        v.push(LuaValue::Integer(q.niveau as mlua::Integer));
        v.push(LuaValue::Boolean(q.triviale));
        if proposees {
            // isDaily, isRepeatable
            v.push(LuaValue::Boolean(false));
            v.push(LuaValue::Boolean(q.repetable));
        } else {
            v.push(LuaValue::Boolean(q.terminee));
        }
    }
    Ok(LuaMultiValue::from_vec(v))
}

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let g = lua.globals();

    // --- GossipFrame
    let st = state.clone();
    g.set("GetGossipText", lua.create_function(move |_, ()| Ok(lire(&st, |d| d.texte_pnj.clone())))?)?;
    let st = state.clone();
    g.set("GetNumGossipOptions", lua.create_function(move |_, ()| Ok(lire(&st, |d| d.options.len())))?)?;
    let st = state.clone();
    g.set("GetGossipOptions", lua.create_function(move |lua, ()| {
        let options = lire(&st, |d| d.options.clone());
        let mut v = Vec::new();
        for (texte, genre) in options {
            v.push(LuaValue::String(lua.create_string(&texte)?));
            v.push(LuaValue::String(lua.create_string(&genre)?));
        }
        Ok(LuaMultiValue::from_vec(v))
    })?)?;
    let st = state.clone();
    g.set("GetNumGossipAvailableQuests", lua.create_function(move |_, ()| Ok(lire(&st, |d| d.quetes_proposees.len())))?)?;
    let st = state.clone();
    g.set("GetGossipAvailableQuests", lua.create_function(move |lua, ()| quetes(lua, &lire(&st, |d| d.quetes_proposees.clone()), true))?)?;
    let st = state.clone();
    g.set("GetNumGossipActiveQuests", lua.create_function(move |_, ()| Ok(lire(&st, |d| d.quetes_en_cours.len())))?)?;
    let st = state.clone();
    g.set("GetGossipActiveQuests", lua.create_function(move |lua, ()| quetes(lua, &lire(&st, |d| d.quetes_en_cours.clone()), false))?)?;
    // Le client ne saute le menu a option unique que si le PNJ ne l'impose pas.
    g.set("ForceGossip", lua.create_function(|_, ()| Ok(false))?)?;
    pousser(lua, &state, "SelectGossipOption", |i| IntentionDialogue::Option(i.unwrap_or(1)))?;
    pousser(lua, &state, "SelectGossipAvailableQuest", |i| IntentionDialogue::QueteProposee(i.unwrap_or(1)))?;
    pousser(lua, &state, "SelectGossipActiveQuest", |i| IntentionDialogue::QueteEnCours(i.unwrap_or(1)))?;
    pousser(lua, &state, "CloseGossip", |_| IntentionDialogue::FermerMenu)?;

    // --- Accueil de QuestFrame : memes listes que le menu de dialogue.
    let st = state.clone();
    g.set("GetGreetingText", lua.create_function(move |_, ()| Ok(lire(&st, |d| d.texte_pnj.clone())))?)?;
    let st = state.clone();
    g.set("GetNumAvailableQuests", lua.create_function(move |_, ()| Ok(lire(&st, |d| d.quetes_proposees.len())))?)?;
    let st = state.clone();
    g.set("GetNumActiveQuests", lua.create_function(move |_, ()| Ok(lire(&st, |d| d.quetes_en_cours.len())))?)?;
    let st = state.clone();
    g.set("GetAvailableTitle", lua.create_function(move |_, i: usize| {
        Ok(lire(&st, |d| d.quetes_proposees.get(i.wrapping_sub(1)).map(|q| q.titre.clone())))
    })?)?;
    let st = state.clone();
    g.set("GetActiveTitle", lua.create_function(move |_, i: usize| {
        Ok(lire(&st, |d| d.quetes_en_cours.get(i.wrapping_sub(1)).map(|q| q.titre.clone())))
    })?)?;
    let st = state.clone();
    g.set("GetAvailableQuestInfo", lua.create_function(move |_, i: usize| {
        let q = lire(&st, |d| d.quetes_proposees.get(i.wrapping_sub(1)).cloned()).unwrap_or_default();
        Ok((q.triviale, false, q.repetable))
    })?)?;
    let st = state.clone();
    g.set("IsActiveQuestTrivial", lua.create_function(move |_, i: usize| {
        Ok(lire(&st, |d| d.quetes_en_cours.get(i.wrapping_sub(1)).is_some_and(|q| q.triviale)))
    })?)?;
    pousser(lua, &state, "SelectAvailableQuest", |i| IntentionDialogue::QueteProposee(i.unwrap_or(1)))?;
    pousser(lua, &state, "SelectActiveQuest", |i| IntentionDialogue::QueteEnCours(i.unwrap_or(1)))?;

    // --- QuestFrame : detail, progression, recompense.
    for (nom, champ) in [
        ("GetTitleText", 0u8),
        ("GetQuestText", 1),
        ("GetObjectiveText", 2),
        ("GetProgressText", 1),
        ("GetRewardText", 1),
    ] {
        let st = state.clone();
        g.set(nom, lua.create_function(move |_, ()| {
            Ok(lire(&st, |d| match champ {
                0 => d.titre.clone(),
                1 => d.texte.clone(),
                _ => d.objectifs.clone(),
            }))
        })?)?;
    }
    // TSK-1150 : `GetQuestID()` (API 4.x+, que les addons Classic/Forever appellent) : la quete du
    // QuestFrame ouvert, 0 sinon. Absente du client 3.3.5a d'origine, donc additive.
    let st = state.clone();
    g.set("GetQuestID", lua.create_function(move |_, ()| Ok(lire(&st, |d| d.quete)))?)?;
    let st = state.clone();
    g.set("GetSuggestedGroupNum", lua.create_function(move |_, ()| Ok(lire(&st, |d| d.groupe_suggere)))?)?;
    for (nom, genre) in [("GetNumQuestRewards", "reward"), ("GetNumQuestChoices", "choice"), ("GetNumQuestItems", "required")] {
        let st = state.clone();
        g.set(nom, lua.create_function(move |_, ()| Ok(lire(&st, |d| objets(d, genre).len())))?)?;
    }
    // name, texture, numItems, quality, isUsable
    let st = state.clone();
    g.set("GetQuestItemInfo", lua.create_function(move |_, (genre, i): (String, usize)| {
        let objet = lire(&st, |d| objets(d, &genre).get(i.wrapping_sub(1)).cloned());
        Ok(match objet {
            Some(o) => (Some(o.nom), Some(o.icone), o.nombre, o.qualite, true),
            None => (None, None, 0, 0, false),
        })
    })?)?;
    g.set("GetQuestItemLink", lua.create_function(|_, _: LuaMultiValue| Ok(LuaValue::Nil))?)?;
    let st = state.clone();
    g.set("GetRewardMoney", lua.create_function(move |_, ()| Ok(lire(&st, |d| d.argent)))?)?;
    let st = state.clone();
    g.set("GetRewardXP", lua.create_function(move |_, ()| Ok(lire(&st, |d| d.xp)))?)?;
    let st = state.clone();
    g.set("IsQuestCompletable", lua.create_function(move |_, ()| Ok(lire(&st, |d| d.terminable)))?)?;
    // Recompenses que le serveur n'envoie pas ici : aucune.
    for nom in ["GetRewardHonor", "GetRewardTalents", "GetRewardArenaPoints", "GetQuestMoneyToGet"] {
        g.set(nom, lua.create_function(|_, ()| Ok(0))?)?;
    }
    for nom in ["GetRewardSpell", "GetRewardTitle", "GetQuestBackgroundMaterial"] {
        g.set(nom, lua.create_function(|_, ()| Ok(LuaValue::Nil))?)?;
    }
    for nom in ["QuestFlagsPVP", "QuestGetAutoAccept", "IsCurrentQuestFailed"] {
        g.set(nom, lua.create_function(|_, ()| Ok(false))?)?;
    }
    g.set("QuestChooseRewardError", lua.create_function(|_, ()| Ok(()))?)?;
    pousser(lua, &state, "AcceptQuest", |_| IntentionDialogue::Accepter)?;
    pousser(lua, &state, "DeclineQuest", |_| IntentionDialogue::FermerQuete)?;
    pousser(lua, &state, "CloseQuest", |_| IntentionDialogue::FermerQuete)?;
    pousser(lua, &state, "CompleteQuest", |_| IntentionDialogue::Terminer)?;
    pousser(lua, &state, "GetQuestReward", |i| IntentionDialogue::Recompense(i.unwrap_or(0)))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::state::{DialogueLua, EtapeDialogue, IntentionDialogue, ObjetDeQuete, QueteDuMenu};
    use crate::LuaEngine;

    #[test]
    fn le_menu_se_lit_comme_dans_le_client() {
        let e = LuaEngine::new().unwrap();
        e.state.write().dialogue = DialogueLua {
            etape: EtapeDialogue::Menu,
            texte_pnj: "Bonjour.".into(),
            options: vec![("Je voudrais acheter.".into(), "vendor".into())],
            quetes_proposees: vec![QueteDuMenu { titre: "Loups".into(), niveau: 2, ..Default::default() }],
            quetes_en_cours: vec![QueteDuMenu { titre: "Kobolds".into(), niveau: 3, terminee: true, ..Default::default() }],
            ..Default::default()
        };
        let (t, o, ty, q, a): (String, String, String, String, bool) = e
            .lua
            .load("local o, ty = GetGossipOptions() local q = GetGossipAvailableQuests() local _, _, _, fini = GetGossipActiveQuests() return GetGossipText(), o, ty, q, fini")
            .eval()
            .unwrap();
        assert_eq!((t.as_str(), o.as_str(), ty.as_str(), q.as_str(), a), ("Bonjour.", "Je voudrais acheter.", "vendor", "Loups", true));
        e.lua.load("SelectGossipAvailableQuest(1) AcceptQuest() GetQuestReward(2) CloseGossip()").exec().unwrap();
        assert_eq!(
            e.state.read().intentions_dialogue,
            vec![IntentionDialogue::QueteProposee(1), IntentionDialogue::Accepter, IntentionDialogue::Recompense(2), IntentionDialogue::FermerMenu]
        );
    }

    #[test]
    fn tsk1150_get_quest_id_suit_la_quete_affichee() {
        let e = LuaEngine::new().unwrap();
        assert_eq!(e.lua.load("return GetQuestID()").eval::<u32>().unwrap(), 0);
        e.state.write().dialogue = DialogueLua { etape: EtapeDialogue::Detail, quete: 783, ..Default::default() };
        assert_eq!(e.lua.load("return GetQuestID()").eval::<u32>().unwrap(), 783);
    }

    #[test]
    fn les_objets_de_recompense_se_lisent_par_genre() {
        let e = LuaEngine::new().unwrap();
        e.state.write().dialogue.choix = vec![
            ObjetDeQuete { nom: "Epee".into(), icone: "I".into(), nombre: 1, qualite: 2 },
            ObjetDeQuete { nom: "Bouclier".into(), icone: "J".into(), nombre: 1, qualite: 2 },
        ];
        let (n, nom, q): (u32, String, i32) = e
            .lua
            .load("local nom, _, _, q = GetQuestItemInfo('choice', 2) return GetNumQuestChoices(), nom, q")
            .eval()
            .unwrap();
        assert_eq!((n, nom.as_str(), q), (2, "Bouclier", 2));
    }
}
