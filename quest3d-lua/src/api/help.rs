//! API C de la fenetre d'aide (`HelpFrame`, TSK-660) : tickets MJ ; et ce
//! qu'Echap defait avant le menu de jeu (TSK-616).
//!
//! Les gestes partent en `intentions_ticket` ; l'hote les envoie et tire
//! `UPDATE_TICKET` / `UPDATE_GM_STATUS` a la reponse du serveur.
//!
//! La base de connaissances (`KB*`) n'existe pas sur un serveur prive : ses
//! fonctions repondent « charge, vide », ce que `KnowledgeBaseFrame` affiche
//! comme une recherche sans resultat.

use std::sync::Arc;

use mlua::prelude::*;
use parking_lot::RwLock;

use crate::state::IntentionTutoriel;
use crate::state::{IntentionTicket, LuaGameState};

const KB_ZERO: &[&str] = &[
    "KBSetup_GetArticleHeaderCount", "KBSetup_GetCategoryCount", "KBSetup_GetSubCategoryCount",
    "KBSetup_GetTotalArticleCount", "KBQuery_GetArticleHeaderCount", "KBQuery_GetTotalArticleCount",
];
const KB_NIL: &[&str] = &[
    "KBSetup_GetCategoryData", "KBSetup_GetSubCategoryData", "KBArticle_GetData",
    "KBSystem_GetMOTD", "KBSystem_GetServerNotice", "KBSetup_GetArticleHeaderData",
    "KBQuery_GetArticleHeaderData",
];
const KB_RIEN: &[&str] = &[
    "KBSetup_BeginLoading", "KBQuery_BeginLoading", "KBArticle_BeginLoading",
];

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let g = lua.globals();
    for nom in KB_ZERO {
        g.set(*nom, lua.create_function(|_, _: LuaMultiValue| Ok(0u32))?)?;
    }
    for nom in KB_NIL {
        g.set(*nom, lua.create_function(|_, _: LuaMultiValue| Ok(LuaValue::Nil))?)?;
    }
    for nom in KB_RIEN {
        g.set(*nom, lua.create_function(|_, _: LuaMultiValue| Ok(()))?)?;
    }
    // TSK-1000 : rapports de retard et de bogue (`CMSG_GM_REPORT_LAG`, `CMSG_BUG`).
    let st = state.clone();
    g.set("GMReportLag", lua.create_function(move |_, genre: Option<u32>| {
        st.write().intentions_requete.push(crate::state::IntentionRequete::RetardSignale(genre.unwrap_or(0)));
        Ok(())
    })?)?;
    for (nom, suggestion) in [("ReportBug", false), ("ReportSuggestion", true)] {
        let st = state.clone();
        g.set(nom, lua.create_function(move |_, texte: Option<String>| {
            if let Some(texte) = texte.map(|t| t.trim().to_string()).filter(|t| !t.is_empty()) {
                st.write().intentions_requete.push(crate::state::IntentionRequete::Bogue { suggestion, texte });
            }
            Ok(())
        })?)?;
    }
    g.set("KBSetup_IsLoaded", lua.create_function(|_, ()| Ok(true))?)?;

    let pousser = |intention: fn(Option<String>) -> Option<IntentionTicket>| {
        let st = state.clone();
        lua.create_function(move |_, texte: Option<String>| {
            if let Some(i) = intention(texte) {
                st.write().intentions_ticket.push(i);
            }
            Ok(())
        })
    };
    g.set("GetGMTicket", pousser(|_| Some(IntentionTicket::Demander))?)?;
    g.set("GetGMStatus", pousser(|_| Some(IntentionTicket::DemanderStatut))?)?;
    g.set("DeleteGMTicket", pousser(|_| Some(IntentionTicket::Supprimer))?)?;
    g.set("NewGMTicket", pousser(|t| t.filter(|t| !t.trim().is_empty()).map(IntentionTicket::Creer))?)?;
    g.set("UpdateGMTicket", pousser(|t| t.filter(|t| !t.trim().is_empty()).map(IntentionTicket::MettreAJour))?)?;
    // Redemander de l'aide sur une reponse recue : un nouveau ticket.
    g.set("GMResponseNeedMoreHelp", pousser(|t| t.filter(|t| !t.trim().is_empty()).map(IntentionTicket::Creer))?)?;
    g.set("GMResponseResolve", pousser(|_| Some(IntentionTicket::Resoudre))?)?;
    // TSK-993 suite 2 : l'enquete de satisfaction (`GMSurveyFrame`) : les reponses s'accumulent
    // par question, le commentaire a part, `GMSurveySubmit` envoie le tout.
    let st = state.clone();
    g.set("GMSurveyAnswerSubmit", lua.create_function(move |_, (question, note, commentaire): (u32, u8, Option<String>)| {
        let mut s = st.write();
        let reponses = &mut s.enquete_mj.1;
        match reponses.iter_mut().find(|r| r.0 == question) {
            Some(r) => { r.1 = note; r.2 = commentaire.unwrap_or_default(); }
            None => reponses.push((question, note, commentaire.unwrap_or_default())),
        }
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("GMSurveyCommentSubmit", lua.create_function(move |_, commentaire: Option<String>| {
        st.write().enquete_mj.2 = commentaire.unwrap_or_default();
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("GMSurveySubmit", lua.create_function(move |_, ()| {
        let mut s = st.write();
        let (enquete, reponses, commentaire) = std::mem::take(&mut s.enquete_mj);
        s.intentions_ticket.push(IntentionTicket::Enquete { enquete, reponses, commentaire });
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("GMSurveyPrompt", lua.create_function(move |_, ()| Ok((st.read().enquete_mj.0 != 0).then_some("Merci de noter l'aide recue.".to_string())))?)?;
    g.set("GMSurveyQuestion", lua.create_function(|_, _: u32| Ok(LuaValue::Nil))?)?;
    // TSK-993 : la reponse du MJ (`GMResponseFrame`), l'heure du serveur, les tutoriels.
    let st = state.clone();
    g.set("GetGMResponse", lua.create_function(move |_, ()| {
        let s = st.read();
        Ok(match s.reponse_du_mj.clone() {
            Some((t, r)) => (Some(t), Some(r)),
            None => (None, None),
        })
    })?)?;
    let st = state.clone();
    g.set("GetQuestResetTime", lua.create_function(move |_, ()| Ok(st.read().prochaine_remise_quotidienne))?)?;
    let st = state.clone();
    g.set("GetServerTime", lua.create_function(move |_, ()| Ok(st.read().heure_du_serveur_unix))?)?;
    let st = state.clone();
    g.set("IsTutorialFlagged", lua.create_function(move |_, indice: u32| {
        let s = st.read();
        Ok(indice < 256 && s.tutoriels[(indice / 32) as usize] & (1 << (indice % 32)) != 0)
    })?)?;
    let st = state.clone();
    g.set("FlagTutorial", lua.create_function(move |_, indice: u32| {
        let mut s = st.write();
        if indice < 256 {
            s.tutoriels[(indice / 32) as usize] |= 1 << (indice % 32);
            s.intentions_tutoriel.push(IntentionTutoriel::Voir(indice));
        }
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("ClearTutorials", lua.create_function(move |_, ()| {
        let mut s = st.write();
        s.tutoriels = [0; 8];
        s.intentions_tutoriel.push(IntentionTutoriel::Effacer);
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("ResetTutorials", lua.create_function(move |_, ()| {
        let mut s = st.write();
        s.tutoriels = [0; 8];
        s.intentions_tutoriel.push(IntentionTutoriel::Remettre);
        Ok(())
    })?)?;

    // TSK-616 : ce qu'Echap defait avant d'ouvrir le menu (`ToggleGameMenu`).
    // Chacune rend vrai seulement si elle a agi : sinon Echap passe a l'etape
    // suivante. Le ciblage au sol n'existe pas cote Lua : rien a arreter.
    let st = state.clone();
    g.set("SpellStopCasting", lua.create_function(move |_, ()| {
        let mut s = st.write();
        let en_cours = s.player.casting.is_some() || s.player.channeling.is_some();
        if en_cours {
            s.annuler_incantation = true;
        }
        Ok(en_cours)
    })?)?;
    let st = state.clone();
    g.set("SpellStopTargeting", lua.create_function(move |_, ()| {
        Ok(std::mem::replace(&mut st.write().nourrissage_attendu, false))
    })?)?;
    let st = state.clone();
    g.set("ClearTarget", lua.create_function(move |_, ()| {
        let mut s = st.write();
        let avait = s.target.is_some();
        if avait {
            s.effacer_cible = true;
        }
        Ok(avait)
    })?)?;
    // TSK-1112 : l'hote applique la selection (etat local et CMSG_SET_SELECTION).
    let st = state.clone();
    g.set("TargetUnit", lua.create_function(move |_, unit: Option<String>| {
        let mut s = st.write();
        if let Some(u) = unit.as_deref().and_then(|u| crate::api::unit::resolve_unit(&s, u)).filter(|u| u.guid != 0).cloned() {
            // TSK-938 : la cible change tout de suite, comme dans le client (`/target X` puis `/cast`,
            // `InitiateTrade('target')` juste apres) ; l'hote envoie la selection a l'image suivante.
            s.cible_demandee = Some(u.guid);
            s.target = Some(u);
        }
        Ok(())
    })?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::state::IntentionTicket;
    use crate::LuaEngine;

    /// TSK-938 : apres `TargetUnit`, 'target' designe deja l'unite (l'echange partait vers le GUID 0).
    #[test]
    fn target_unit_change_la_cible_tout_de_suite() {
        let e = LuaEngine::new().unwrap();
        {
            let mut s = e.state.write();
            s.player.exists = true;
            s.player.guid = 7;
            s.player.name = "Moi".into();
        }
        assert_eq!(e.lua.load("TargetUnit('player') return UnitName('target')").eval::<String>().unwrap(), "Moi");
        assert_eq!(e.state.read().cible_demandee, Some(7));
    }

    #[test]
    fn un_ticket_part_en_intention() {
        let e = LuaEngine::new().unwrap();
        e.lua.load("NewGMTicket('je suis coince', 1) NewGMTicket('  ') GetGMTicket()").exec().unwrap();
        assert_eq!(
            e.state.read().intentions_ticket,
            vec![IntentionTicket::Creer("je suis coince".into()), IntentionTicket::Demander]
        );
    }

    /// Echap defait une chose a la fois : l'incantation d'abord, puis la
    /// cible ; sans rien a defaire, les deux rendent faux.
    #[test]
    fn echap_annule_l_incantation_puis_la_cible() {
        let e = LuaEngine::new().unwrap();
        let (a, b): (bool, bool) = e.lua.load("return SpellStopCasting(), ClearTarget()").eval().unwrap();
        assert_eq!((a, b), (false, false));
        e.state.write().player.casting = Some(Default::default());
        e.state.write().target = Some(Default::default());
        let (a, b): (bool, bool) = e.lua.load("return SpellStopCasting(), ClearTarget()").eval().unwrap();
        assert_eq!((a, b), (true, true));
        let s = e.state.read();
        assert!(s.annuler_incantation && s.effacer_cible, "l'hote doit etre prevenu");
    }

    /// TSK-1112 : TargetUnit demande la selection du GUID resolu ; un jeton inconnu ne change rien.
    #[test]
    fn target_unit_demande_la_cible_resolue() {
        let e = LuaEngine::new().unwrap();
        e.lua.load("TargetUnit('player') TargetUnit('party9') TargetUnit(nil)").exec().unwrap();
        assert_eq!(e.state.read().cible_demandee, None, "joueur absent : rien");
        { let mut s = e.state.write(); s.player.exists = true; s.player.guid = 0x42; }
        e.lua.load("TargetUnit('player')").exec().unwrap();
        assert_eq!(e.state.read().cible_demandee, Some(0x42));
        e.state.write().cible_demandee = None;
        e.lua.load("TargetUnit('party9')").exec().unwrap();
        assert_eq!(e.state.read().cible_demandee, None);
    }
}
