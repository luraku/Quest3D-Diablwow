//! API C du marchand (`MerchantFrame`, TSK-546).
//!
//! L'hote pose le catalogue (`SMSG_LIST_INVENTORY`) et tire `MERCHANT_SHOW`,
//! `MERCHANT_UPDATE`, `MERCHANT_CLOSED`. Achats et ventes partent en
//! `intentions_marchand` ; l'argent et les sacs ne bougent qu'a la reponse du
//! serveur.

use std::sync::Arc;

use mlua::prelude::*;
use parking_lot::RwLock;

use crate::state::{ArticleDeMarchand, IntentionMarchand, LuaGameState};

fn article(st: &Arc<RwLock<LuaGameState>>, index: usize) -> Option<ArticleDeMarchand> {
    st.read().marchand.get(index.checked_sub(1)?).cloned()
}

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let g = lua.globals();

    let st = state.clone();
    g.set("GetMerchantNumItems", lua.create_function(move |_, ()| Ok(st.read().marchand.len()))?)?;

    // GetMerchantItemInfo(i) -> name, texture, price, quantity, numAvailable,
    // isUsable, extendedCost
    let st = state.clone();
    g.set("GetMerchantItemInfo", lua.create_function(move |lua, i: usize| {
        let Some(a) = article(&st, i) else { return Ok(LuaMultiValue::new()) };
        Ok(LuaMultiValue::from_vec(vec![
            LuaValue::String(lua.create_string(&a.nom)?),
            LuaValue::String(lua.create_string(&a.icone)?),
            LuaValue::Integer(a.prix as mlua::Integer),
            LuaValue::Integer(a.lot as mlua::Integer),
            LuaValue::Integer(a.disponible as mlua::Integer),
            LuaValue::Boolean(true),
            LuaValue::Boolean(a.cout_etendu),
        ]))
    })?)?;
    let st = state.clone();
    g.set("GetMerchantItemLink", lua.create_function(move |_, i: usize| {
        Ok(article(&st, i).map(|a| format!("|cffffffff|Hitem:{}:0:0:0:0:0:0:0:0|h[{}]|h|r", a.entree, a.nom)))
    })?)?;
    // Combien on peut acheter d'un coup : le stock s'il est limite, sinon
    // la pile par defaut du client.
    let st = state.clone();
    g.set("GetMerchantItemMaxStack", lua.create_function(move |_, i: usize| {
        Ok(article(&st, i).map_or(0, |a| if a.disponible > 0 { a.disponible as u32 } else { 20 }))
    })?)?;
    let st = state.clone();
    g.set("BuyMerchantItem", lua.create_function(move |_, (i, quantite): (u32, Option<u32>)| {
        st.write().intentions_marchand.push(IntentionMarchand::Acheter { index: i, quantite: quantite.unwrap_or(1).max(1) });
        Ok(())
    })?)?;
    // Comme dans le client : si le curseur tient un objet de sac, le deposer
    // sur la fenetre ou sur un article le vend (`MerchantFrame` OnMouseUp /
    // OnReceiveDrag, `MerchantItemButton_OnClick`) ; sinon, prendre un
    // article (index 1..) l'achete. Un clic sur un article, objet en main,
    // achetait cet article au lieu de vendre l'objet.
    let st = state.clone();
    g.set("PickupMerchantItem", lua.create_function(move |_, i: u32| {
        let mut s = st.write();
        if let Some((sac, case)) = s.cursor_bag_slot.filter(|(sac, _)| *sac != crate::state::SAC_BANQUE) {
            s.intentions_marchand.push(IntentionMarchand::Vendre { sac, case });
            s.cursor_item = None;
            s.cursor_bag_slot = None;
            s.cursor_split_count = None;
        } else if i > 0 {
            s.intentions_marchand.push(IntentionMarchand::Acheter { index: i, quantite: 1 });
        }
        Ok(())
    })?)?;
    // Curseur de vente au survol d'un objet de sac (`GameTooltip_OnUpdate`) :
    // le curseur est dessine par l'hote, rien a changer ici.
    g.set("ShowContainerSellCursor", lua.create_function(|_, _: LuaMultiValue| Ok(()))?)?;
    let st = state.clone();
    g.set("CloseMerchant", lua.create_function(move |_, ()| {
        st.write().intentions_marchand.push(IntentionMarchand::Fermer);
        Ok(())
    })?)?;

    // Rachat (TSK-723) : les lignes viennent de l'anneau de rachat du joueur
    // (`PLAYER_FIELD_VENDORBUYBACK_SLOT_1`, lu par l'hote). Reparation et
    // monnaies alternatives ne sont pas portees : reponses d'un marchand qui
    // n'en propose pas.
    let st = state.clone();
    g.set("GetNumBuybackItems", lua.create_function(move |_, ()| Ok(st.read().rachat.len() as u32))?)?;
    // GetBuybackItemInfo(i) -> nom, icone, prix, quantite, disponible, utilisable
    let st = state.clone();
    g.set("GetBuybackItemInfo", lua.create_function(move |lua, i: u32| {
        let s = st.read();
        let Some(a) = s.rachat.get(i.saturating_sub(1) as usize) else {
            return Ok(LuaMultiValue::new());
        };
        Ok(LuaMultiValue::from_vec(vec![
            LuaValue::String(lua.create_string(&a.nom)?),
            LuaValue::String(lua.create_string(&a.icone)?),
            LuaValue::Integer(a.prix as mlua::Integer),
            LuaValue::Integer(a.lot as mlua::Integer),
            LuaValue::Integer(-1),
            LuaValue::Boolean(true),
        ]))
    })?)?;
    let st = state.clone();
    g.set("BuybackItem", lua.create_function(move |_, i: u32| {
        st.write().intentions_marchand.push(IntentionMarchand::Racheter { index: i });
        Ok(())
    })?)?;
    for nom in ["GetBuybackItemLink", "GetMerchantItemCostItem"] {
        g.set(nom, lua.create_function(|_, _: LuaMultiValue| Ok(LuaMultiValue::new()))?)?;
    }
    g.set("GetMerchantItemCostInfo", lua.create_function(|_, _: LuaMultiValue| Ok((0, 0, 0)))?)?;
    // Remboursement d'un achat en monnaie alternative (`ContainerFrame_GetExtendedPriceString`,
    // appelee a chaque vente) : aucun objet de ce client n'en porte.
    // TSK-994 : infos connues par entree ; sinon elles sont demandees une fois (`CMSG_ITEM_REFUND_INFO`).
    let st = state.clone();
    g.set("GetContainerItemPurchaseInfo", lua.create_function(move |_, (sac, case): (i32, u32)| {
        let mut s = st.write();
        let bag = crate::state::cle_de_sac(sac);
        let entree = s.bags.get(&bag).and_then(|b| b.get(case.saturating_sub(1) as usize)).and_then(|c| c.as_ref()).map(|i| i.id);
        let Some(entree) = entree else { return Ok((None, None, None, None, None)) };
        match s.remboursements.get(&entree).cloned() {
            Some(r) => Ok((Some(r.argent), Some(r.objets.len() as u32), Some(r.secondes), Some(r.honneur + r.arene), Some(false))),
            None => {
                if s.remboursements_demandes.insert(entree) {
                    s.intentions_marchand.push(IntentionMarchand::DemanderRemboursement { sac: sac as u32, case });
                }
                Ok((None, None, None, None, None))
            }
        }
    })?)?;
    let st = state.clone();
    g.set("ContainerRefundItemPurchase", lua.create_function(move |_, (sac, case): (i32, u32)| {
        st.write().intentions_marchand.push(IntentionMarchand::Rembourser { sac: sac as u32, case });
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("GetContainerItemPurchaseItem", lua.create_function(move |_, (sac, case, indice): (i32, u32, u32)| {
        let s = st.read();
        let bag = crate::state::cle_de_sac(sac);
        let entree = s.bags.get(&bag).and_then(|b| b.get(case.saturating_sub(1) as usize)).and_then(|c| c.as_ref()).map(|i| i.id);
        let objet = entree.and_then(|e| s.remboursements.get(&e)).and_then(|r| r.objets.get(indice.saturating_sub(1) as usize).copied());
        Ok(match objet {
            Some((e, n)) => (Some(format!("item:{e}")), Some(n)),
            None => (None, None),
        })
    })?)?;
    g.set("CanGuildBankRepair", lua.create_function(|_, ()| Ok(false))?)?;
    // `CanMerchantRepair`, `RepairAllItems` et `GetRepairAllCost` : `api/services.rs` (TSK-955).
    for nom in ["ShowRepairCursor", "HideRepairCursor", "ShowBuybackSellCursor", "ShowMerchantSellCursor"] {
        g.set(nom, lua.create_function(|_, _: LuaMultiValue| Ok(()))?)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::state::{ArticleDeMarchand, IntentionMarchand};
    use crate::LuaEngine;

    /// TSK-723 : l'onglet Rachat lit les objets vendus, et un clic devient une
    /// intention portant la ligne demandee.
    #[test]
    fn rachat_lit_les_objets_vendus_et_emet_l_intention() {
        let e = LuaEngine::new().unwrap();
        assert_eq!(e.lua.load("return GetNumBuybackItems()").eval::<u32>().unwrap(), 0);
        e.state.write().rachat = vec![ArticleDeMarchand {
            emplacement: 75,
            entree: 2589,
            nom: "Linen Cloth".into(),
            icone: "Interface\\Icons\\INV_Fabric_Linen_01".into(),
            prix: 26,
            lot: 2,
            disponible: -1,
            cout_etendu: false,
        }];
        let (n, nom, prix, quantite): (u32, String, u32, u32) = e
            .lua
            .load("local nom, _, prix, quantite = GetBuybackItemInfo(1) return GetNumBuybackItems(), nom, prix, quantite")
            .eval()
            .unwrap();
        assert_eq!((n, nom.as_str(), prix, quantite), (1, "Linen Cloth", 26, 2));
        assert!(e.lua.load("return select('#', GetBuybackItemInfo(2))").eval::<u32>().unwrap() == 0);
        e.lua.load("BuybackItem(1)").exec().unwrap();
        assert_eq!(e.state.read().intentions_marchand, vec![IntentionMarchand::Racheter { index: 1 }]);
    }

    /// Catalogue lu comme le client ; un achat et une vente deviennent des
    /// intentions, la vente seulement tant que le marchand est ouvert.
    #[test]
    fn catalogue_achat_et_vente() {
        let e = LuaEngine::new().unwrap();
        {
            let mut s = e.state.write();
            s.marchand = vec![ArticleDeMarchand {
                emplacement: 1,
                entree: 159,
                nom: "Refreshing Spring Water".into(),
                icone: "Interface\\Icons\\INV_Drink_07".into(),
                prix: 25,
                lot: 1,
                disponible: -1,
                cout_etendu: false,
            }];
        }
        let (n, nom, prix, dispo): (u32, String, u32, i32) = e
            .lua
            .load("local nom, _, prix, _, dispo = GetMerchantItemInfo(1) return GetMerchantNumItems(), nom, prix, dispo")
            .eval()
            .unwrap();
        assert_eq!((n, nom.as_str(), prix, dispo), (1, "Refreshing Spring Water", 25, -1));
        e.lua.load("BuyMerchantItem(1, 5) UseContainerItem(0, 1)").exec().unwrap();
        assert_eq!(e.state.read().intentions_marchand, vec![IntentionMarchand::Acheter { index: 1, quantite: 5 }]);
        e.state.write().marchand_ouvert = true;
        e.lua.load("UseContainerItem(0, 3)").exec().unwrap();
        assert_eq!(e.state.read().intentions_marchand.last(), Some(&IntentionMarchand::Vendre { sac: 0, case: 3 }));

        // Deposer sur un article l'objet tenu par le curseur le vend, sans
        // acheter l'article.
        e.state.write().cursor_bag_slot = Some((0, 5));
        e.lua.load("PickupMerchantItem(8)").exec().unwrap();
        assert_eq!(e.state.read().intentions_marchand.last(), Some(&IntentionMarchand::Vendre { sac: 0, case: 5 }));
        assert_eq!(e.state.read().cursor_bag_slot, None);
    }
}
