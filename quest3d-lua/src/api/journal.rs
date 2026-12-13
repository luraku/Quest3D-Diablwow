//! API C du journal des quetes (`QuestLogFrame`, `QuestInfo` en mode journal,
//! TSK-544 palier 2).
//!
//! L'hote tient `journal` a jour (une entree par quete, dans l'ordre des
//! emplacements du serveur) et tire `QUEST_LOG_UPDATE`. Les index que le
//! FrameXML manipule sont des *lignes* affichees, en-tetes de zone compris
//! (`LuaGameState::lignes_du_journal`), comme dans le client.

use std::sync::Arc;

use mlua::prelude::*;
use parking_lot::RwLock;

use crate::state::{IntentionJournal, LigneDuJournal, LuaGameState, ObjetDeQuete, QueteDuJournal};

/// La quete d'une ligne, ou de la selection si l'index est absent.
fn quete(st: &LuaGameState, index: Option<usize>) -> Option<QueteDuJournal> {
    st.quete_de_la_ligne(index.unwrap_or(st.journal_selection)).cloned()
}

fn objet(lua: &Lua, o: Option<&ObjetDeQuete>) -> LuaResult<LuaMultiValue> {
    let Some(o) = o else { return Ok(LuaMultiValue::new()) };
    Ok(LuaMultiValue::from_vec(vec![
        LuaValue::String(lua.create_string(&o.nom)?),
        LuaValue::String(lua.create_string(&o.icone)?),
        LuaValue::Integer(o.nombre as mlua::Integer),
        LuaValue::Integer(o.qualite as mlua::Integer),
        LuaValue::Boolean(true),
    ]))
}

fn quetes_de_la_zone(s: &LuaGameState) -> Vec<u32> {
    let zone = &s.zone_courante.zone;
    s.journal.iter().filter(|q| !zone.is_empty() && &q.zone == zone).map(|q| q.quest_id).collect()
}

fn ecart_vert(niveau: i32) -> i32 {
    let gris = match niveau {
        ..=5 => 0,
        6..=39 => niveau - 5 - niveau / 10,
        40..=59 => niveau - 1 - niveau / 5,
        _ => niveau - 9,
    };
    niveau - gris
}

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let g = lua.globals();

    // GetNumQuestLogEntries() -> lignes affichees, quetes tenues
    let st = state.clone();
    g.set("GetNumQuestLogEntries", lua.create_function(move |_, ()| {
        let s = st.read();
        let total = if s.journal_onglet == 2 {
            s.journal_terminees.len()
        } else {
            s.journal.len()
        };
        Ok((s.lignes_du_journal().len(), total))
    })?)?;

    // GetQuestLogTitle(ligne) -> title, level, questTag, suggestedGroup,
    // isHeader, isCollapsed, isComplete, isDaily, questID
    let st = state.clone();
    g.set("GetQuestLogTitle", lua.create_function(move |lua, ligne: usize| {
        let s = st.read();
        let lignes = s.lignes_du_journal();
        let Some(l) = ligne.checked_sub(1).and_then(|i| lignes.get(i)) else {
            return Ok(LuaMultiValue::new());
        };
        let liste = if s.journal_onglet == 2 {
            &s.journal_terminees
        } else {
            &s.journal
        };
        let v = match *l {
            LigneDuJournal::Entete { groupe, index_de_quete } => vec![
                LuaValue::String(lua.create_string(liste.get(index_de_quete).map_or("", |q| q.entete.as_str()))?),
                LuaValue::Nil,
                LuaValue::Nil,
                LuaValue::Integer(0),
                LuaValue::Boolean(true),
                LuaValue::Boolean(s.journal_replies.contains(&groupe)),
                LuaValue::Nil,
                LuaValue::Nil,
                LuaValue::Nil,
            ],
            LigneDuJournal::Quete(i) => {
                let Some(q) = liste.get(i) else { return Ok(LuaMultiValue::new()) };
                // isComplete : 1 terminee, -1 echouee, nil sinon.
                let etat = if q.echouee {
                    LuaValue::Integer(-1)
                } else if q.terminee {
                    LuaValue::Integer(1)
                } else {
                    LuaValue::Nil
                };
                vec![
                    LuaValue::String(lua.create_string(&q.titre)?),
                    LuaValue::Integer(q.niveau as mlua::Integer),
                    LuaValue::Nil,
                    LuaValue::Integer(q.groupe_suggere as mlua::Integer),
                    LuaValue::Boolean(false),
                    LuaValue::Nil,
                    etat,
                    LuaValue::Nil,
                    LuaValue::Integer(q.quest_id as mlua::Integer),
                ]
            }
        };
        Ok(LuaMultiValue::from_vec(v))
    })?)?;

    let st = state.clone();
    g.set("GetQuestLogSelection", lua.create_function(move |_, ()| Ok(st.read().journal_selection))?)?;
    let st = state.clone();
    g.set("SelectQuestLogEntry", lua.create_function(move |_, ligne: usize| {
        st.write().journal_selection = ligne;
        Ok(())
    })?)?;

    // GetQuestLogQuestText() -> description, objectifs (selection)
    let st = state.clone();
    g.set("GetQuestLogQuestText", lua.create_function(move |_, ()| {
        let q = quete(&st.read(), None).unwrap_or_default();
        Ok((q.description, q.objectifs))
    })?)?;

    // GetNumQuestLeaderBoards([ligne]) / GetQuestLogLeaderBoard(i, [ligne])
    // -> texte, type, fini
    let st = state.clone();
    g.set("GetNumQuestLeaderBoards", lua.create_function(move |_, ligne: Option<usize>| {
        Ok(quete(&st.read(), ligne).map_or(0, |q| q.tableaux.len()))
    })?)?;
    let st = state.clone();
    g.set("GetQuestLogLeaderBoard", lua.create_function(move |lua, (i, ligne): (usize, Option<usize>)| {
        let Some(o) = quete(&st.read(), ligne).and_then(|q| i.checked_sub(1).and_then(|i| q.tableaux.get(i).cloned())) else {
            return Ok(LuaMultiValue::new());
        };
        Ok(LuaMultiValue::from_vec(vec![
            LuaValue::String(lua.create_string(&o.texte)?),
            LuaValue::String(lua.create_string(&o.genre)?),
            LuaValue::Boolean(o.fini),
        ]))
    })?)?;

    // Ce que la quete selectionnee rapporte.
    let st = state.clone();
    g.set("GetQuestLogGroupNum", lua.create_function(move |_, ()| Ok(quete(&st.read(), None).map_or(0, |q| q.groupe_suggere)))?)?;
    let st = state.clone();
    g.set("IsCurrentQuestFailed", lua.create_function(move |_, ()| Ok(quete(&st.read(), None).is_some_and(|q| q.echouee)))?)?;
    let st = state.clone();
    g.set("GetQuestLogRewardXP", lua.create_function(move |_, ()| Ok(quete(&st.read(), None).map_or(0, |q| q.xp)))?)?;
    let st = state.clone();
    g.set("GetQuestLogRewardMoney", lua.create_function(move |_, ()| Ok(quete(&st.read(), None).map_or(0, |q| q.argent.max(0))))?)?;
    let st = state.clone();
    g.set("GetQuestLogRequiredMoney", lua.create_function(move |_, ()| Ok(quete(&st.read(), None).map_or(0, |q| (-q.argent).max(0))))?)?;
    let st = state.clone();
    g.set("GetNumQuestLogRewards", lua.create_function(move |_, ()| Ok(quete(&st.read(), None).map_or(0, |q| q.recompenses.len())))?)?;
    let st = state.clone();
    g.set("GetNumQuestLogChoices", lua.create_function(move |_, ()| Ok(quete(&st.read(), None).map_or(0, |q| q.choix.len())))?)?;
    let st = state.clone();
    g.set("GetQuestLogRewardInfo", lua.create_function(move |lua, i: usize| {
        let q = quete(&st.read(), None).unwrap_or_default();
        objet(lua, i.checked_sub(1).and_then(|i| q.recompenses.get(i)))
    })?)?;
    let st = state.clone();
    g.set("GetQuestLogChoiceInfo", lua.create_function(move |lua, i: usize| {
        let q = quete(&st.read(), None).unwrap_or_default();
        objet(lua, i.checked_sub(1).and_then(|i| q.choix.get(i)))
    })?)?;
    // Recompenses que ce journal ne porte pas : sort, titre, talents, honneur,
    // arene, reputation. Le serveur ne les envoie pas au journal ou le client
    // ne les affiche qu'en mode dialogue ; zero et nil sont les reponses
    // exactes d'une quete qui n'en a pas.
    for nom in ["GetQuestLogRewardTalents", "GetQuestLogRewardHonor", "GetQuestLogRewardArenaPoints", "GetNumQuestLogRewardFactions"] {
        g.set(nom, lua.create_function(|_, _: LuaMultiValue| Ok(0))?)?;
    }
    for nom in [
        "GetQuestLogRewardSpell", "GetQuestLogRewardTitle", "GetQuestLogRewardFactionInfo",
        "GetQuestLogTimeLeft", "GetQuestLogSpellLink", "GetQuestLogItemLink", "GetQuestLink",
    ] {
        g.set(nom, lua.create_function(|_, _: LuaMultiValue| Ok(LuaValue::Nil))?)?;
    }
    // Partage avec le groupe : le serveur tranche (motifs rendus par `MSG_QUEST_PUSH_RESULT`),
    // le bouton n'est actif que dans un groupe, sur une quete selectionnee.
    let st = state.clone();
    g.set("GetQuestLogPushable", lua.create_function(move |_, _: LuaMultiValue| {
        let s = st.read();
        Ok(!s.groupe.is_empty() && quete(&s, None).is_some())
    })?)?;
    let st = state.clone();
    g.set("QuestLogPushQuest", lua.create_function(move |_, ligne: Option<usize>| {
        let mut s = st.write();
        if let Some(q) = quete(&s, ligne) {
            s.intentions_sociales.push(crate::state::IntentionSociale::PartagerQuete(q.quest_id));
        }
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("ConfirmAcceptQuest", lua.create_function(move |_, _: LuaMultiValue| {
        let mut s = st.write();
        let id = std::mem::take(&mut s.quete_proposee);
        if id != 0 {
            s.intentions_sociales.push(crate::state::IntentionSociale::ConfirmerQuete(id));
        }
        Ok(())
    })?)?;
    for (nom, accepte) in [("ConfirmSummon", true), ("CancelSummon", false)] {
        let st = state.clone();
        g.set(nom, lua.create_function(move |_, _: LuaMultiValue| {
            let mut s = st.write();
            if let Some((invocateur, ..)) = s.invocation_proposee.take() {
                s.intentions_sociales.push(crate::state::IntentionSociale::RepondreInvocation { invocateur, accepte });
            }
            Ok(())
        })?)?;
    }
    let st = state.clone();
    g.set("GetSummonConfirmSummoner", lua.create_function(move |_, _: LuaMultiValue| {
        Ok(st.read().invocation_proposee.as_ref().map(|i| i.1.clone()))
    })?)?;
    let st = state.clone();
    g.set("GetSummonConfirmAreaName", lua.create_function(move |_, _: LuaMultiValue| {
        Ok(st.read().invocation_proposee.as_ref().map(|i| i.2.clone()))
    })?)?;
    let st = state.clone();
    g.set("GetSummonConfirmTimeLeft", lua.create_function(move |_, _: LuaMultiValue| {
        let s = st.read();
        Ok(s.invocation_proposee.as_ref().map_or(0.0, |i| (i.3 + i.4 - f64::from(s.current_time)).max(0.0)))
    })?)?;
    g.set("IsUnitOnQuest", lua.create_function(|_, _: LuaMultiValue| Ok(false))?)?;

    // En-tetes : 0 replie ou deplie tout, comme le client.
    let st = state.clone();
    g.set("CollapseQuestHeader", lua.create_function(move |_, ligne: usize| {
        let mut s = st.write();
        let groupes: Vec<i32> = match ligne {
            0 => s.journal.iter().map(|q| q.groupe).collect(),
            n => match s.lignes_du_journal().get(n - 1) {
                Some(LigneDuJournal::Entete { groupe, .. }) => vec![*groupe],
                _ => vec![],
            },
        };
        s.journal_replies.extend(groupes);
        s.journal_a_annoncer = true;
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("ExpandQuestHeader", lua.create_function(move |_, ligne: usize| {
        let mut s = st.write();
        match ligne {
            0 => s.journal_replies.clear(),
            n => {
                if let Some(LigneDuJournal::Entete { groupe, .. }) = s.lignes_du_journal().get(n - 1).copied() {
                    s.journal_replies.remove(&groupe);
                }
            }
        }
        s.journal_a_annoncer = true;
        Ok(())
    })?)?;

    // Abandon : `SetAbandonQuest` retient la selection, `AbandonQuest` part
    // au serveur par l'hote.
    let st = state.clone();
    g.set("SetAbandonQuest", lua.create_function(move |_, ()| {
        let mut s = st.write();
        s.journal_a_abandonner = quete(&s, None).map(|q| q.quest_id);
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("GetAbandonQuestName", lua.create_function(move |_, ()| {
        let s = st.read();
        Ok(s.journal_a_abandonner.and_then(|id| s.journal.iter().find(|q| q.quest_id == id)).map(|q| q.titre.clone()))
    })?)?;
    g.set("GetAbandonQuestItems", lua.create_function(|_, ()| Ok(LuaValue::Nil))?)?;
    let st = state.clone();
    g.set("AbandonQuest", lua.create_function(move |_, ()| {
        let mut s = st.write();
        let Some(id) = s.journal_a_abandonner.take() else { return Ok(()) };
        if let Some(emplacement) = s.journal.iter().find(|q| q.quest_id == id).map(|q| q.emplacement) {
            s.intentions_journal.push(IntentionJournal::Abandonner { emplacement, quest_id: id });
        }
        Ok(())
    })?)?;

    // Suivi (WatchFrame, palier 3) : la liste est tenue ici, par quete.
    let st = state.clone();
    g.set("IsQuestWatched", lua.create_function(move |_, ligne: usize| {
        let s = st.read();
        Ok(s.quete_de_la_ligne(ligne).is_some_and(|q| s.journal_suivies.contains(&q.quest_id)))
    })?)?;
    let st = state.clone();
    g.set("AddQuestWatch", lua.create_function(move |_, ligne: usize| {
        let mut s = st.write();
        if let Some(id) = s.quete_de_la_ligne(ligne).map(|q| q.quest_id) {
            if !s.journal_suivies.contains(&id) {
                s.journal_suivies.push(id);
            }
        }
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("RemoveQuestWatch", lua.create_function(move |_, ligne: usize| {
        let mut s = st.write();
        if let Some(id) = s.quete_de_la_ligne(ligne).map(|q| q.quest_id) {
            s.journal_suivies.retain(|q| *q != id);
        }
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("GetNumQuestWatches", lua.create_function(move |_, ()| Ok(st.read().journal_suivies.len()))?)?;

    // Ce que `WatchFrame` et `QuestLogFrame` lisent encore du client.
    let st = state.clone();
    g.set("GetQuestLogCompletionText", lua.create_function(move |_, ligne: Option<usize>| {
        Ok(quete(&st.read(), ligne).map(|q| q.texte_de_fin).filter(|t| !t.is_empty()))
    })?)?;
    // Quetes journalieres : ce client n'en suit pas le compte ; 25 est le
    // plafond de 3.3.5 (`GetMaxDailyQuests`).
    g.set("GetDailyQuestsCompleted", lua.create_function(|_, ()| Ok(0))?)?;
    g.set("GetMaxDailyQuests", lua.create_function(|_, ()| Ok(25))?)?;
    // Suivi : index de ligne de la n-ieme quete suivie, et l'inverse.
    let st = state.clone();
    g.set("GetQuestIndexForWatch", lua.create_function(move |_, n: usize| {
        let s = st.read();
        let Some(id) = n.checked_sub(1).and_then(|i| s.journal_suivies.get(i)).copied() else { return Ok(None) };
        Ok(s.lignes_du_journal().iter().position(|l| matches!(l, LigneDuJournal::Quete(i) if s.journal[*i].quest_id == id)).map(|p| p + 1))
    })?)?;
    let st = state.clone();
    g.set("GetQuestWatchIndex", lua.create_function(move |_, ligne: usize| {
        let s = st.read();
        let Some(id) = s.quete_de_la_ligne(ligne).map(|q| q.quest_id) else { return Ok(None) };
        Ok(s.journal_suivies.iter().position(|q| *q == id).map(|p| p + 1))
    })?)?;
    // Ligne de l'en-tete sous lequel se range la quete d'une ligne.
    let st = state.clone();
    g.set("GetQuestSortIndex", lua.create_function(move |_, ligne: Option<usize>| {
        let s = st.read();
        let Some(groupe) = ligne.and_then(|l| s.quete_de_la_ligne(l)).map(|q| q.groupe) else { return Ok(0) };
        Ok(s.lignes_du_journal()
            .iter()
            .position(|l| matches!(l, LigneDuJournal::Entete { groupe: g, .. } if *g == groupe))
            .map_or(0, |p| p + 1))
    })?)?;
    let st = state.clone();
    g.set("ShiftQuestWatches", lua.create_function(move |_, (a, b): (usize, usize)| {
        let mut s = st.write();
        let n = s.journal_suivies.len();
        if (1..=n).contains(&a) && (1..=n).contains(&b) {
            s.journal_suivies.swap(a - 1, b - 1);
        }
        Ok(())
    })?)?;
    // Tri par proximite : sans position des objectifs, l'ordre reste celui
    // du joueur.
    g.set("SortQuestWatches", lua.create_function(|_, ()| Ok(()))?)?;
    // Minuteries et objets de quete utilisables : aucune quete de ce journal
    // n'en porte tant que le serveur ne les envoie pas.
    for nom in ["GetQuestTimers", "GetQuestLogSpecialItemInfo", "GetQuestLogSpecialItemCooldown", "IsQuestLogSpecialItemInRange"] {
        g.set(nom, lua.create_function(|_, _: LuaMultiValue| Ok(LuaMultiValue::new()))?)?;
    }
    for nom in ["UseQuestLogSpecialItem", "ProcessQuestLogRewardFactions"] {
        g.set(nom, lua.create_function(|_, _: LuaMultiValue| Ok(()))?)?;
    }
    // Carte et hauts faits : definis ici seulement si aucune autre famille ne
    // l'a fait. Sans carte ouverte, aucun point d'interet de quete ; sans haut
    // fait suivi, rien a lister.
    let absent = |nom: &str| g.get::<LuaValue>(nom).map(|v| v.is_nil()).unwrap_or(true);
    // Quetes de la carte courante : celles du journal rangees sous l'en-tete
    // de la zone ou se tient le joueur -- la reponse que WoWee compose en
    // remplacant `WatchFrame_GetCurrentMapQuests`, donnee ici au niveau de
    // l'API pour laisser le FrameXML intact. Le suivi n'affiche que ces
    // quetes tant que « autres zones » n'est pas coche (`trackerFilter`).
    let st = state.clone();
    g.set("QuestMapUpdateAllQuests", lua.create_function(move |_, ()| {
        // TSK-951 : la carte demande aussi les points d'interet du journal au serveur.
        let mut s = st.write();
        s.demande_de_pois = true;
        Ok(quetes_de_la_zone(&s).len())
    })?)?;
    let st = state.clone();
    g.set("QuestPOIGetQuestIDByVisibleIndex", lua.create_function(move |_, i: usize| {
        Ok(i.checked_sub(1).and_then(|i| quetes_de_la_zone(&st.read()).get(i).copied()))
    })?)?;
    for (nom, zero) in [("GetCurrentMapZone", true), ("GetCurrentMapDungeonLevel", true), ("GetMapInfo", false), ("GetTrackedAchievements", false), ("GetFactionInfoByID", false)] {
        if absent(nom) {
            if zero {
                g.set(nom, lua.create_function(|_, _: LuaMultiValue| Ok(0))?)?;
            } else {
                g.set(nom, lua.create_function(|_, _: LuaMultiValue| Ok(LuaMultiValue::new()))?)?;
            }
        }
    }
    for nom in ["SetMapToCurrentZone", "RemoveTrackedAchievement"] {
        if absent(nom) {
            g.set(nom, lua.create_function(|_, _: LuaMultiValue| Ok(()))?)?;
        }
    }

    // Ecart de niveau sous lequel une quete est grise : la distance du niveau
    // du joueur au niveau gris d'AzerothCore (`Formulas.h`, `GetGrayLevel`),
    // comme WoWee.
    let st = state.clone();
    g.set("GetQuestGreenRange", lua.create_function(move |_, ()| Ok(ecart_vert(st.read().player.level as i32)))?)?;

    // TSK-744 : Historique des quêtes complétées (AzerothCore 0x500/0x501).
    let st = state.clone();
    g.set("QueryQuestsCompleted", lua.create_function(move |_, ()| {
        let mut s = st.write();
        s.intentions_journal.push(IntentionJournal::InterrogerQuetesTerminees);
        Ok(())
    })?)?;

    let st = state.clone();
    g.set("GetQuestsCompleted", lua.create_function(move |lua, table: Option<LuaTable>| {
        let s = st.read();
        let t = match table {
            Some(existing) => existing,
            None => lua.create_table()?,
        };
        for &id in &s.quetes_terminees {
            t.set(id, true)?;
        }
        Ok(t)
    })?)?;

    let st = state.clone();
    g.set("IsQuestFlaggedCompleted", lua.create_function(move |_, quest_id: u32| {
        let s = st.read();
        Ok(s.quetes_terminees.contains(&quest_id))
    })?)?;

    // TSK-744 : Commutateur d'onglets du journal (1 = en cours, 2 = terminées).
    let st = state.clone();
    g.set("SetQuestLogTab", lua.create_function(move |_, tab: u8| {
        let mut s = st.write();
        s.journal_onglet = if tab == 2 { 2 } else { 1 };
        s.journal_selection = 0;
        s.journal_a_annoncer = true;
        Ok(())
    })?)?;

    let st = state.clone();
    g.set("GetQuestLogTab", lua.create_function(move |_, ()| {
        Ok(st.read().journal_onglet)
    })?)?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LuaEngine;

    fn quete_test(id: u32, groupe: i32, entete: &str) -> QueteDuJournal {
        QueteDuJournal {
            quest_id: id,
            emplacement: id as u8,
            titre: format!("Q{id}"),
            niveau: 5,
            groupe,
            entete: entete.into(),
            ..Default::default()
        }
    }

    /// Partager une quete : bouton actif seulement en groupe, intention portant le numero de la
    /// quete choisie, confirmation d'une quete proposee consommee une seule fois.
    #[test]
    fn le_partage_de_quete_suit_le_groupe_et_la_selection() {
        use crate::state::IntentionSociale as I;
        let e = LuaEngine::new().unwrap();
        e.state.write().journal = vec![quete_test(7, 9, "Northshire"), quete_test(18, 9, "Northshire")];
        let pushable = |e: &LuaEngine| -> bool { e.lua.load("SelectQuestLogEntry(3); return GetQuestLogPushable()").eval().unwrap() };
        assert!(!pushable(&e), "pas de groupe : bouton inactif");
        e.state.write().groupe = vec![crate::state::UnitData::default()];
        assert!(pushable(&e));
        e.lua.load("SelectQuestLogEntry(3); QuestLogPushQuest()").exec().unwrap();
        e.lua.load("ConfirmAcceptQuest()").exec().unwrap();
        assert!(e.state.read().intentions_sociales.iter().all(|i| !matches!(i, I::ConfirmerQuete(_))), "rien a confirmer");
        e.state.write().quete_proposee = 26;
        e.lua.load("ConfirmAcceptQuest() ConfirmAcceptQuest()").exec().unwrap();
        let intentions = e.state.read().intentions_sociales.clone();
        assert!(matches!(intentions.as_slice(), [I::PartagerQuete(18), I::ConfirmerQuete(26)]), "{intentions:?}");
    }

    /// Les lignes du client : un en-tete par zone (ordre alphabetique), ses
    /// quetes dessous ; un en-tete replie cache ses quetes mais reste.
    #[test]
    fn les_lignes_comptent_les_en_tetes_et_respectent_le_repli() {
        let e = LuaEngine::new().unwrap();
        e.state.write().journal = vec![quete_test(7, 9, "Northshire"), quete_test(18, 9, "Northshire"), quete_test(33, 12, "Elwynn")];
        let lire = |e: &LuaEngine| -> String {
            e.lua
                .load(r#"
                    local t = {}
                    local n = GetNumQuestLogEntries()
                    for i = 1, n do
                        local titre, _, _, _, entete, replie = GetQuestLogTitle(i)
                        t[#t+1] = (entete and "[" .. titre .. (replie and "+" or "") .. "]") or titre
                    end
                    return table.concat(t, " ")
                "#)
                .eval()
                .unwrap()
        };
        assert_eq!(lire(&e), "[Elwynn] Q33 [Northshire] Q7 Q18");
        e.lua.load("CollapseQuestHeader(3)").exec().unwrap();
        assert_eq!(lire(&e), "[Elwynn] Q33 [Northshire+]");
        // La liste a change : l'hote doit annoncer `QUEST_LOG_UPDATE`.
        assert!(std::mem::take(&mut e.state.write().journal_a_annoncer));
        let (lignes, quetes): (usize, usize) = e.lua.load("return GetNumQuestLogEntries()").eval().unwrap();
        assert_eq!((lignes, quetes), (3, 3));
        e.lua.load("ExpandQuestHeader(0)").exec().unwrap();
        assert_eq!(lire(&e), "[Elwynn] Q33 [Northshire] Q7 Q18");
        assert!(e.state.read().journal_a_annoncer);
    }

    /// Niveaux gris d'AzerothCore (`Formulas.h`) : 0 jusqu'au niveau 5,
    /// 13 au niveau 20, 8 au niveau 80.
    #[test]
    fn l_ecart_vert_suit_la_formule_du_serveur() {
        assert_eq!(ecart_vert(4), 4);
        assert_eq!(ecart_vert(20), 7);
        assert_eq!(ecart_vert(45), 10);
        assert_eq!(ecart_vert(80), 9);
    }

    /// L'abandon vise la quete selectionnee et part avec son emplacement ;
    /// un en-tete selectionne n'abandonne rien.
    #[test]
    fn l_abandon_vise_la_quete_selectionnee() {
        let e = LuaEngine::new().unwrap();
        e.state.write().journal = vec![quete_test(7, 9, "Northshire"), quete_test(18, 9, "Northshire")];
        e.lua.load("SelectQuestLogEntry(1) SetAbandonQuest() AbandonQuest()").exec().unwrap();
        assert!(e.state.read().intentions_journal.is_empty(), "en-tete : rien a abandonner");
        let nom: String = e.lua.load("SelectQuestLogEntry(3) SetAbandonQuest() return GetAbandonQuestName()").eval().unwrap();
        assert_eq!(nom, "Q18");
        e.lua.load("AbandonQuest()").exec().unwrap();
        assert_eq!(e.state.read().intentions_journal, vec![IntentionJournal::Abandonner { emplacement: 18, quest_id: 18 }]);
    }

    /// TSK-744 : Les API Blizzard d'historique des quêtes complétées.
    #[test]
    fn quetes_terminees_api_blizzard() {
        let e = LuaEngine::new().unwrap();
        e.state.write().quetes_terminees.insert(18);
        e.state.write().quetes_terminees.insert(54);

        // 1. IsQuestFlaggedCompleted
        let est_18: bool = e.lua.load("return IsQuestFlaggedCompleted(18)").eval().unwrap();
        let est_99: bool = e.lua.load("return IsQuestFlaggedCompleted(99)").eval().unwrap();
        assert!(est_18);
        assert!(!est_99);

        // 2. GetQuestsCompleted sans table
        let table_neuve: bool = e.lua.load("local t = GetQuestsCompleted() return t[18] == true and t[54] == true and t[99] == nil").eval().unwrap();
        assert!(table_neuve);

        // 3. GetQuestsCompleted avec table existante
        let table_remplie: bool = e.lua.load(r#"
            local ex = { [999] = "deja_la" }
            GetQuestsCompleted(ex)
            return ex[999] == "deja_la" and ex[18] == true and ex[54] == true
        "#).eval().unwrap();
        assert!(table_remplie);

        // 4. QueryQuestsCompleted génère une intention
        e.lua.load("QueryQuestsCompleted()").exec().unwrap();
        assert_eq!(e.state.read().intentions_journal, vec![IntentionJournal::InterrogerQuetesTerminees]);
    }

    /// TSK-744 : Commutation d'onglet Actif / Terminé et affichage des lignes.
    #[test]
    fn onglets_du_journal_commutent_les_quetes() {
        let e = LuaEngine::new().unwrap();
        e.state.write().journal = vec![quete_test(10, 1, "ZoneActive")];
        e.state.write().journal_terminees = vec![quete_test(20, 2, "ZoneTerminee")];

        // Onglet 1 par défaut
        let tab: u8 = e.lua.load("return GetQuestLogTab()").eval().unwrap();
        assert_eq!(tab, 1);
        let n: usize = e.lua.load("local n, q = GetNumQuestLogEntries() return q").eval().unwrap();
        assert_eq!(n, 1);
        let titre: String = e.lua.load("local t = GetQuestLogTitle(2) return t").eval().unwrap();
        assert_eq!(titre, "Q10");

        // Bascule vers onglet 2
        e.lua.load("SetQuestLogTab(2)").exec().unwrap();
        let tab: u8 = e.lua.load("return GetQuestLogTab()").eval().unwrap();
        assert_eq!(tab, 2);
        let n: usize = e.lua.load("local n, q = GetNumQuestLogEntries() return q").eval().unwrap();
        assert_eq!(n, 1);
        let titre_terminee: String = e.lua.load("local t = GetQuestLogTitle(2) return t").eval().unwrap();
        assert_eq!(titre_terminee, "Q20");
    }
}

