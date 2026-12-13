//! API C de la boite aux lettres (`MailFrame`, `OpenMailFrame`, TSK-548).
//!
//! L'hote pose la liste (`SMSG_MAIL_LIST_RESULT`) et tire `MAIL_SHOW`,
//! `MAIL_INBOX_UPDATE`, `MAIL_CLOSED`, `MAIL_SEND_SUCCESS`, `MAIL_FAILED`.
//! Chaque geste part en `intentions_courrier` ; la liste ne change qu'a la
//! reponse du serveur.

use std::sync::Arc;

use mlua::prelude::*;
use parking_lot::RwLock;

use crate::state::{IntentionCourrier, LettreLua, LuaGameState};

/// Icone de papier a lettres par defaut (`Stationery.dbc`, papier ordinaire).
const PAPIER: &str = "Interface\\Icons\\INV_Misc_Note_01";

fn lettre(st: &Arc<RwLock<LuaGameState>>, i: usize) -> Option<LettreLua> {
    st.read().courriers.get(i.checked_sub(1)?).cloned()
}

fn pousser(st: &Arc<RwLock<LuaGameState>>, geste: IntentionCourrier) {
    st.write().intentions_courrier.push(geste);
}

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let g = lua.globals();

    // GetInboxNumItems() -> affiches, total
    let st = state.clone();
    g.set("GetInboxNumItems", lua.create_function(move |_, ()| {
        let n = st.read().courriers.len();
        Ok((n, n))
    })?)?;

    // GetInboxHeaderInfo(i) -> packageIcon, stationeryIcon, sender, subject,
    // money, CODAmount, daysLeft, itemCount, wasRead, wasReturned,
    // textCreated, canReply, isGM, firstItemQuantity
    let st = state.clone();
    g.set("GetInboxHeaderInfo", lua.create_function(move |lua, i: usize| {
        let Some(l) = lettre(&st, i) else { return Ok(LuaMultiValue::new()) };
        let paquet = l.objets.first().map(|o| o.1.clone());
        Ok(LuaMultiValue::from_vec(vec![
            paquet.map_or(Ok(LuaValue::Nil), |p| lua.create_string(&p).map(LuaValue::String))?,
            LuaValue::String(lua.create_string(PAPIER)?),
            LuaValue::String(lua.create_string(&l.expediteur)?),
            LuaValue::String(lua.create_string(&l.sujet)?),
            LuaValue::Integer(l.argent as mlua::Integer),
            LuaValue::Integer(l.contre_remboursement as mlua::Integer),
            LuaValue::Number(l.jours as f64),
            if l.objets.is_empty() { LuaValue::Nil } else { LuaValue::Integer(l.objets.len() as mlua::Integer) },
            LuaValue::Boolean(l.lue),
            LuaValue::Boolean(false),
            LuaValue::Boolean(false),
            LuaValue::Boolean(false),
            LuaValue::Boolean(false),
            l.objets.first().map_or(LuaValue::Nil, |o| LuaValue::Integer(o.2 as mlua::Integer)),
        ]))
    })?)?;

    // GetInboxText(i) -> corps, texture, prenable, facture. Lire un courrier
    // le marque lu aupres du serveur, comme le client.
    let st = state.clone();
    g.set("GetInboxText", lua.create_function(move |_, i: usize| {
        let Some(l) = lettre(&st, i) else { return Ok((None, None, false, false)) };
        if !l.lue {
            pousser(&st, IntentionCourrier::Lire { id: l.id });
        }
        Ok((Some(l.corps), None::<String>, false, false))
    })?)?;
    // GetInboxItem(i, n) -> nom, icone, nombre, qualite, utilisable
    let st = state.clone();
    g.set("GetInboxItem", lua.create_function(move |lua, (i, n): (usize, Option<usize>)| {
        let Some(o) = lettre(&st, i).and_then(|l| l.objets.get(n.unwrap_or(1).checked_sub(1)?).cloned()) else {
            return Ok(LuaMultiValue::new());
        };
        Ok(LuaMultiValue::from_vec(vec![
            LuaValue::String(lua.create_string(&o.0)?),
            LuaValue::String(lua.create_string(&o.1)?),
            LuaValue::Integer(o.2 as mlua::Integer),
            LuaValue::Integer(o.3 as mlua::Integer),
            LuaValue::Boolean(true),
        ]))
    })?)?;
    let st = state.clone();
    g.set("GetInboxItemLink", lua.create_function(move |_, (i, n): (usize, Option<usize>)| {
        Ok(lettre(&st, i).and_then(|l| l.objets.get(n.unwrap_or(1).checked_sub(1)?).cloned()).map(|o| format!("|cffffffff|Hitem:0:0:0:0:0:0:0:0:0|h[{}]|h|r", o.0)))
    })?)?;
    let st = state.clone();
    g.set("TakeInboxMoney", lua.create_function(move |_, i: usize| {
        if let Some(l) = lettre(&st, i).filter(|l| l.argent > 0) {
            pousser(&st, IntentionCourrier::PrendreArgent { id: l.id });
        }
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("TakeInboxItem", lua.create_function(move |_, (i, n): (usize, Option<usize>)| {
        if let Some(l) = lettre(&st, i) {
            if let Some(o) = l.objets.get(n.unwrap_or(1).saturating_sub(1)) {
                pousser(&st, IntentionCourrier::PrendreObjet { id: l.id, objet: o.4 });
            }
        }
        Ok(())
    })?)?;
    // TSK-999 : TakeInboxTextItem(i) -- le texte du courrier devient une lettre (`CMSG_MAIL_CREATE_TEXT_ITEM`).
    let st = state.clone();
    g.set("TakeInboxTextItem", lua.create_function(move |_, i: usize| {
        if let Some(l) = lettre(&st, i) {
            pousser(&st, IntentionCourrier::CreerLettre { id: l.id });
        }
        Ok(())
    })?)?;
    // Tout prendre : argent puis objets, un geste chacun.
    let st = state.clone();
    g.set("AutoLootMailItem", lua.create_function(move |_, i: usize| {
        if let Some(l) = lettre(&st, i) {
            if l.argent > 0 {
                pousser(&st, IntentionCourrier::PrendreArgent { id: l.id });
            }
            for o in &l.objets {
                pousser(&st, IntentionCourrier::PrendreObjet { id: l.id, objet: o.4 });
            }
        }
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("DeleteInboxItem", lua.create_function(move |_, i: usize| {
        if let Some(l) = lettre(&st, i) {
            pousser(&st, IntentionCourrier::Supprimer { id: l.id, modele: l.modele });
        }
        Ok(())
    })?)?;
    // TSK-548 : le retour est demande au serveur, qui seul decide (lettre deja lue, sans objet, etc.).
    let st = state.clone();
    g.set("ReturnInboxItem", lua.create_function(move |_, i: usize| {
        if let Some(l) = lettre(&st, i) {
            pousser(&st, IntentionCourrier::Retourner { id: l.id });
        }
        Ok(())
    })?)?;
    // Contre-remboursement : le montant (cuivre) se joint au prochain envoi, puis retombe a zero.
    let st = state.clone();
    g.set("SetSendMailCOD", lua.create_function(move |_, cuivre: Option<u32>| {
        st.write().courrier_cod = cuivre.unwrap_or(0);
        Ok(())
    })?)?;
    // Vide d'argent et d'objets : le client propose de supprimer.
    let st = state.clone();
    g.set("InboxItemCanDelete", lua.create_function(move |_, i: usize| {
        Ok(lettre(&st, i).is_some_and(|l| l.argent == 0 && l.objets.is_empty()))
    })?)?;
    for nom in ["InboxGetMoreMail", "InboxNextPage", "InboxPrevPage", "SetSendMailShowing", "RespondMailLockSendItem"] {
        g.set(nom, lua.create_function(|_, _: LuaMultiValue| Ok(()))?)?;
    }
    // TSK-1000 : plainte pour pourriel sur un courrier d'un joueur (`CMSG_COMPLAIN`).
    let st = state.clone();
    g.set("CanComplainInboxItem", lua.create_function(move |_, i: usize| Ok(lettre(&st, i).is_some_and(|l| l.modele == 0 && !l.expediteur.is_empty())))?)?;
    let st = state.clone();
    g.set("ComplainInboxItem", lua.create_function(move |_, i: usize| {
        if let Some(l) = lettre(&st, i).filter(|l| l.modele == 0 && !l.expediteur.is_empty()) {
            st.write().intentions_requete.push(crate::state::IntentionRequete::PlainteDeCourrier { expediteur: l.expediteur, courrier: l.id });
        }
        Ok(())
    })?)?;
    g.set("GetInboxInvoiceInfo", lua.create_function(|_, _: LuaMultiValue| Ok(LuaMultiValue::new()))?)?;
    g.set("CheckInbox", lua.create_function(|_, ()| Ok(()))?)?;
    let st = state.clone();
    g.set("CloseMail", lua.create_function(move |_, ()| {
        pousser(&st, IntentionCourrier::Fermer);
        Ok(())
    })?)?;

    // Envoi : pieces jointes prises au curseur, argent, prix du port.
    let st = state.clone();
    g.set("ClickSendMailItemButton", lua.create_function(move |_, (i, _vider): (Option<usize>, Option<bool>)| {
        let mut s = st.write();
        let case = s.cursor_bag_slot.take();
        s.cursor_item = None;
        let emplacement = i.map(|i| i.saturating_sub(1)).or_else(|| s.courrier_pieces.iter().position(Option::is_none));
        if let Some(e) = emplacement.filter(|e| *e < s.courrier_pieces.len()) {
            s.courrier_pieces[e] = case;
        }
        Ok(())
    })?)?;
    // Une piece jointe vide rend nil, nil, 0, nil : `SendMailFrame_Update`
    // compare le nombre a 1 sans verifier le nom.
    let vide = || LuaMultiValue::from_vec(vec![LuaValue::Nil, LuaValue::Nil, LuaValue::Integer(0), LuaValue::Nil]);
    let st = state.clone();
    g.set("GetSendMailItem", lua.create_function(move |lua, i: Option<usize>| {
        let s = st.read();
        let Some((sac, case)) = i.and_then(|i| s.courrier_pieces.get(i.checked_sub(1)?).copied().flatten()) else {
            return Ok(vide());
        };
        let Some(objet) = s.bags.get(&sac).and_then(|c| c.get(case.checked_sub(1)? as usize).cloned().flatten()) else {
            return Ok(vide());
        };
        Ok(LuaMultiValue::from_vec(vec![
            LuaValue::String(lua.create_string(&objet.name)?),
            LuaValue::String(lua.create_string(&objet.icon)?),
            LuaValue::Integer(objet.count as mlua::Integer),
            LuaValue::Integer(objet.quality as mlua::Integer),
        ]))
    })?)?;
    let st = state.clone();
    g.set("SetSendMailMoney", lua.create_function(move |_, argent: u32| {
        st.write().courrier_argent = argent;
        Ok(true)
    })?)?;
    // 30 cuivre par courrier et par piece jointe (3.3.5).
    let st = state.clone();
    g.set("GetSendMailPrice", lua.create_function(move |_, ()| {
        Ok(30 * st.read().courrier_pieces.iter().flatten().count().max(1) as u32)
    })?)?;
    // Piece de l'argent joint, selon le montant (textures de GlobalStrings,
    // comme WoWee `lua_GetCoinIcon`).
    g.set("GetCoinIcon", lua.create_function(|_, cuivre: Option<f64>| {
        let c = cuivre.unwrap_or(0.0);
        Ok(if c >= 10000.0 {
            "Interface\\MoneyFrame\\UI-GoldIcon"
        } else if c >= 100.0 {
            "Interface\\MoneyFrame\\UI-SilverIcon"
        } else {
            "Interface\\MoneyFrame\\UI-CopperIcon"
        })
    })?)?;
    // Papier a lettres : un seul, le papier ordinaire (`Stationery.dbc` non lu).
    g.set("GetNumStationeries", lua.create_function(|_, ()| Ok(0))?)?;
    g.set("GetStationeryInfo", lua.create_function(|_, _: LuaMultiValue| Ok(LuaMultiValue::new()))?)?;
    g.set("SelectStationery", lua.create_function(|_, _: LuaMultiValue| Ok(()))?)?;
    let st = state.clone();
    g.set("SendMail", lua.create_function(move |_, (destinataire, sujet, corps): (String, Option<String>, Option<String>)| {
        let mut s = st.write();
        let pieces: Vec<(u32, u32)> = s.courrier_pieces.iter().flatten().copied().collect();
        let argent = s.courrier_argent;
        let contre_remboursement = std::mem::take(&mut s.courrier_cod);
        s.courrier_pieces = vec![None; 12];
        s.courrier_argent = 0;
        s.intentions_courrier.push(IntentionCourrier::Envoyer {
            destinataire,
            sujet: sujet.unwrap_or_default(),
            corps: corps.unwrap_or_default(),
            argent,
            pieces,
            contre_remboursement,
        });
        Ok(())
    })?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::state::{IntentionCourrier, LettreLua};
    use crate::LuaEngine;

    /// TSK-1000 : une plainte sur un courrier d'un joueur, pas sur un courrier a modele.
    #[test]
    fn la_plainte_sur_un_courrier_part_en_intention() {
        let e = LuaEngine::new().unwrap();
        e.state.write().courriers = vec![LettreLua { id: 4, expediteur: "Spammer".into(), ..Default::default() }, LettreLua { id: 5, modele: 123, expediteur: "Auction".into(), ..Default::default() }];
        let (a, b): (bool, bool) = e.lua.load("return CanComplainInboxItem(1), CanComplainInboxItem(2)").eval().unwrap();
        assert!(a && !b);
        e.lua.load("ComplainInboxItem(1) ComplainInboxItem(2)").exec().unwrap();
        assert_eq!(e.state.read().intentions_requete, vec![crate::state::IntentionRequete::PlainteDeCourrier { expediteur: "Spammer".into(), courrier: 4 }]);
    }

    /// TSK-999 : `TakeInboxTextItem` demande une lettre du texte du courrier.
    #[test]
    fn le_texte_du_courrier_devient_une_lettre() {
        let e = LuaEngine::new().unwrap();
        e.state.write().courriers = vec![LettreLua { id: 7, corps: "Texte".into(), ..Default::default() }];
        e.lua.load("TakeInboxTextItem(1) TakeInboxTextItem(2)").exec().unwrap();
        assert_eq!(e.state.read().intentions_courrier, vec![IntentionCourrier::CreerLettre { id: 7 }]);
    }

    #[test]
    fn lecture_prise_et_envoi() {
        let e = LuaEngine::new().unwrap();
        e.state.write().courriers = vec![LettreLua {
            id: 3,
            expediteur: "Randal Hunter".into(),
            sujet: "Bienvenue".into(),
            corps: "Texte".into(),
            argent: 50,
            objets: vec![("Hearthstone".into(), "Interface\\Icons\\INV_Misc_Rune_01".into(), 1, 1, 77)],
            ..Default::default()
        }];
        let (exp, sujet, argent, n): (String, String, u32, u32) = e
            .lua
            .load("local _, _, exp, sujet, argent, _, _, n = GetInboxHeaderInfo(1) return exp, sujet, argent, n")
            .eval()
            .unwrap();
        assert_eq!((exp.as_str(), sujet.as_str(), argent, n), ("Randal Hunter", "Bienvenue", 50, 1));
        e.lua.load("GetInboxText(1) TakeInboxMoney(1) TakeInboxItem(1, 1) SetSendMailMoney(10) SendMail('Qatestefirru', 'Sujet', 'Corps')").exec().unwrap();
        assert_eq!(
            e.state.read().intentions_courrier,
            vec![
                IntentionCourrier::Lire { id: 3 },
                IntentionCourrier::PrendreArgent { id: 3 },
                IntentionCourrier::PrendreObjet { id: 3, objet: 77 },
                IntentionCourrier::Envoyer { destinataire: "Qatestefirru".into(), sujet: "Sujet".into(), corps: "Corps".into(), argent: 10, pieces: vec![], contre_remboursement: 0 },
            ]
        );
    }

    #[test]
    fn retour_a_l_expediteur_et_contre_remboursement() {
        let e = LuaEngine::new().unwrap();
        e.state.write().courriers = vec![LettreLua { id: 8, expediteur: "Toile".into(), ..Default::default() }];
        e.lua.load("ReturnInboxItem(1); ReturnInboxItem(9); SetSendMailCOD(2500); SendMail('Lutop', 'S', 'C'); SendMail('Lutop', 'S', 'C')").exec().unwrap();
        let v = std::mem::take(&mut e.state.write().intentions_courrier);
        assert_eq!(v[0], IntentionCourrier::Retourner { id: 8 });
        assert_eq!(v.len(), 3, "une lettre inconnue ne part pas");
        assert!(matches!(&v[1], IntentionCourrier::Envoyer { contre_remboursement: 2500, .. }));
        assert!(matches!(&v[2], IntentionCourrier::Envoyer { contre_remboursement: 0, .. }), "le COD ne se reporte pas");
    }
}
