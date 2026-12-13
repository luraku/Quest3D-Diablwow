//! TSK-664 -- API du Système d'Échange Sécurisé entre Joueurs (`TradeFrame`).
//!
//! Expose l'ensemble des fonctions globales WoW 3.3.5a nécessaires au fonctionnement
//! de la fenêtre de commerce :
//! - Initiation et acceptation (`InitiateTrade`, `AcceptTrade`, `CancelTradeAccept`, `CloseTrade`)
//! - Gestion des pièces de monnaie (`SetTradeMoney`, `GetPlayerTradeMoney`, `GetTargetTradeMoney`, `AddTradeMoney`)
//! - Manipulation des objets échangés (`ClickTradeButton`, `ClickTargetTradeButton`, `GetTradePlayerItemInfo`, `GetTradePlayerItemLink`, `GetTradeTargetItemInfo`, `GetTradeTargetItemLink`)
//! - Primitives de curseur et d'infobulle associées

use std::sync::Arc;
use parking_lot::RwLock;
use mlua::prelude::*;
use crate::state::{LuaGameState, TradeItemLua};

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let globals = lua.globals();

    // -------------------------------------------------------------------------
    // Initiation & Contrôle du cycle de vie de l'échange
    // -------------------------------------------------------------------------

    // InitiateTrade(unit)
    let st = state.clone();
    globals.set(
        "InitiateTrade",
        lua.create_function(move |_, unit: Option<String>| {
            let mut s = st.write();
            let target_guid = if let Some(ref u) = unit {
                if u == "target" {
                    s.target.as_ref().map(|t| t.guid).unwrap_or(0)
                } else {
                    0
                }
            } else {
                s.target.as_ref().map(|t| t.guid).unwrap_or(0)
            };
            s.pending_initiate_trade = Some(target_guid);
            Ok(())
        })?,
    )?;

    // BeginTrade() : la reponse « oui » de la fenetre `TRADE` (StaticPopup) a une proposition d'echange.
    let st = state.clone();
    globals.set(
        "BeginTrade",
        lua.create_function(move |_, ()| {
            st.write().pending_begin_trade = true;
            Ok(())
        })?,
    )?;

    // AcceptTrade()
    let st = state.clone();
    globals.set(
        "AcceptTrade",
        lua.create_function(move |_, ()| {
            let mut s = st.write();
            s.trade.player_accepted = true;
            s.pending_accept_trade = true;
            Ok(())
        })?,
    )?;

    // CancelTradeAccept()
    let st = state.clone();
    globals.set(
        "CancelTradeAccept",
        lua.create_function(move |_, ()| {
            let mut s = st.write();
            s.trade.player_accepted = false;
            // TSK-664 : l'annulation partait seulement en local ; le serveur gardait l'acceptation.
            s.pending_unaccept_trade = true;
            Ok(())
        })?,
    )?;

    // CloseTrade()
    let st = state.clone();
    globals.set(
        "CloseTrade",
        lua.create_function(move |_, ()| {
            let mut s = st.write();
            s.trade.is_open = false;
            s.trade.player_accepted = false;
            s.trade.target_accepted = false;
            s.pending_cancel_trade = true;
            Ok(())
        })?,
    )?;

    // -------------------------------------------------------------------------
    // Monnaie / Pièces échangées
    // -------------------------------------------------------------------------

    // SetTradeMoney(copper)
    let st = state.clone();
    globals.set(
        "SetTradeMoney",
        lua.create_function(move |_, copper: u32| {
            let mut s = st.write();
            s.trade.player_money = copper;
            s.pending_set_trade_gold = Some(copper);
            Ok(())
        })?,
    )?;

    // GetPlayerTradeMoney() -> int
    let st = state.clone();
    globals.set(
        "GetPlayerTradeMoney",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok(s.trade.player_money)
        })?,
    )?;

    // GetTargetTradeMoney() -> int
    let st = state.clone();
    globals.set(
        "GetTargetTradeMoney",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok(s.trade.target_money)
        })?,
    )?;

    // AddTradeMoney()
    globals.set(
        "AddTradeMoney",
        lua.create_function(|_, ()| {
            // Ajoute l'argent tenu au curseur à la transaction
            Ok(())
        })?,
    )?;

    // -------------------------------------------------------------------------
    // Objets & Emplacements d'échange (Slots 1..7)
    // -------------------------------------------------------------------------

    // ClickTradeButton(buttonIndex, isRightClick)
    let st = state.clone();
    globals.set(
        "ClickTradeButton",
        lua.create_function(move |_, (button_index, _is_right): (usize, Option<bool>)| {
            let mut s = st.write();
            if (1..=7).contains(&button_index) {
                let slot_idx = button_index - 1;
                // Si le joueur tient un objet au curseur depuis son sac
                if let Some((bag, bag_slot)) = s.cursor_bag_slot {
                    s.pending_set_trade_item = Some((slot_idx as u8, bag as u8, bag_slot as u8));
                    s.cursor_bag_slot = None;
                    // TSK-664 : le serveur n'envoie que la vue du partenaire (AzerothCore `TradeData::Update`) ;
                    // la case du joueur se remplit ici, comme dans le client.
                    if let Some(o) = s.cursor_item.take() {
                        s.trade.player_items[slot_idx] = Some(TradeItemLua {
                            item_link: format!("|Hitem:{}:0:0:0:0:0:0:0|h[{}]|h", o.id, o.name),
                            name: o.name,
                            texture: o.icon,
                            num_items: o.count.max(1),
                            quality: o.quality,
                            is_usable: true,
                            enchantment: None,
                            bag: bag as u8,
                            slot: bag_slot as u8,
                        });
                    }
                } else if s.trade.player_items[slot_idx].is_some() {
                    // Retirer l'objet du slot
                    s.trade.player_items[slot_idx] = None;
                    s.pending_clear_trade_item = Some(slot_idx as u8);
                }
            }
            Ok(())
        })?,
    )?;

    // ClickTargetTradeButton(buttonIndex)
    globals.set(
        "ClickTargetTradeButton",
        lua.create_function(|_, _button_index: usize| {
            Ok(())
        })?,
    )?;

    // GetTradePlayerItemInfo(slot) -> name, texture, numItems, isUsable, enchantment
    let st = state.clone();
    globals.set(
        "GetTradePlayerItemInfo",
        lua.create_function(move |_, slot: usize| {
            let s = st.read();
            if (1..=7).contains(&slot) {
                if let Some(ref item) = s.trade.player_items[slot - 1] {
                    return Ok((
                        Some(item.name.clone()),
                        Some(item.texture.clone()),
                        item.num_items,
                        item.is_usable,
                        item.enchantment.clone(),
                    ));
                }
            }
            Ok((None, None, 0, false, None))
        })?,
    )?;

    // GetTradePlayerItemLink(slot) -> itemLink
    let st = state.clone();
    globals.set(
        "GetTradePlayerItemLink",
        lua.create_function(move |_, slot: usize| {
            let s = st.read();
            if (1..=7).contains(&slot) {
                if let Some(ref item) = s.trade.player_items[slot - 1] {
                    return Ok(Some(item.item_link.clone()));
                }
            }
            Ok(None)
        })?,
    )?;

    // GetTradeTargetItemInfo(slot) -> name, texture, numItems, quality, isUsable, enchantment
    let st = state.clone();
    globals.set(
        "GetTradeTargetItemInfo",
        lua.create_function(move |_, slot: usize| {
            let s = st.read();
            if (1..=7).contains(&slot) {
                if let Some(ref item) = s.trade.target_items[slot - 1] {
                    return Ok((
                        Some(item.name.clone()),
                        Some(item.texture.clone()),
                        item.num_items,
                        item.quality,
                        item.is_usable,
                        item.enchantment.clone(),
                    ));
                }
            }
            Ok((None, None, 0, 0, false, None))
        })?,
    )?;

    // GetTradeTargetItemLink(slot) -> itemLink
    let st = state.clone();
    globals.set(
        "GetTradeTargetItemLink",
        lua.create_function(move |_, slot: usize| {
            let s = st.read();
            if (1..=7).contains(&slot) {
                if let Some(ref item) = s.trade.target_items[slot - 1] {
                    return Ok(Some(item.item_link.clone()));
                }
            }
            Ok(None)
        })?,
    )?;

    // -------------------------------------------------------------------------
    // Utilitaires de curseur & infobulle spécifiques
    // -------------------------------------------------------------------------

    globals.set(
        "RaiseFrameLevelByTwo",
        lua.create_function(|_, frame: LuaTable| {
            let level: i32 = frame.call_method("GetFrameLevel", ()).unwrap_or(1);
            let _ = frame.call_method::<()>("SetFrameLevel", level + 2);
            Ok(())
        })?,
    )?;

    globals.set(
        "CursorUpdate",
        lua.create_function(|_, _frame: Option<LuaTable>| {
            Ok(())
        })?,
    )?;

    globals.set(
        "CursorOnUpdate",
        lua.create_function(|_, _frame: Option<LuaTable>| {
            Ok(())
        })?,
    )?;

    globals.set(
        "ResetCursor",
        lua.create_function(|_, ()| {
            Ok(())
        })?,
    )?;

    globals.set(
        "HandleModifiedItemClick",
        lua.create_function(|_, _link: Option<String>| {
            Ok(())
        })?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::TradeItemLua;

    #[test]
    fn test_trade_api_registration_and_calls() {
        let lua = Lua::new();
        let state = Arc::new(RwLock::new(LuaGameState::default()));
        register(&lua, state.clone()).expect("Enregistrement API Trade");

        // Test SetTradeMoney & GetPlayerTradeMoney
        lua.load("SetTradeMoney(50000)").exec().unwrap();
        let money: u32 = lua.load("GetPlayerTradeMoney()").eval().unwrap();
        assert_eq!(money, 50000);
        assert_eq!(state.read().pending_set_trade_gold, Some(50000));

        // Test AcceptTrade & CancelTradeAccept
        lua.load("AcceptTrade()").exec().unwrap();
        assert!(state.read().trade.player_accepted);
        assert!(state.read().pending_accept_trade);

        lua.load("CancelTradeAccept()").exec().unwrap();
        assert!(!state.read().trade.player_accepted);
        assert!(state.read().pending_unaccept_trade, "l'annulation doit partir vers le serveur");

        // Test Objets échangés
        {
            let mut s = state.write();
            s.trade.player_items[0] = Some(TradeItemLua {
                name: "Épée en cuivre".to_string(),
                texture: "Interface\\Icons\\INV_Sword_04".to_string(),
                num_items: 1,
                quality: 1,
                is_usable: true,
                enchantment: None,
                item_link: "|Hitem:1234|h[Épée en cuivre]|h".to_string(),
                bag: 255,
                slot: 0,
            });
        }

        let (name, texture, count, is_usable, _): (Option<String>, Option<String>, u32, bool, Option<String>) =
            lua.load("GetTradePlayerItemInfo(1)").eval().unwrap();
        assert_eq!(name, Some("Épée en cuivre".to_string()));
        assert_eq!(texture, Some("Interface\\Icons\\INV_Sword_04".to_string()));
        assert_eq!(count, 1);
        assert!(is_usable);

        let link: Option<String> = lua.load("GetTradePlayerItemLink(1)").eval().unwrap();
        assert_eq!(link, Some("|Hitem:1234|h[Épée en cuivre]|h".to_string()));

        // Test CloseTrade
        lua.load("CloseTrade()").exec().unwrap();
        assert!(!state.read().trade.is_open);
        assert!(state.read().pending_cancel_trade);
    }

    /// TSK-664 : l'objet pose depuis le curseur apparait dans la case du joueur sans attendre le
    /// serveur (qui n'envoie que la vue du partenaire) ; constate vide en jeu le 2026-11-11.
    #[test]
    fn l_objet_pose_remplit_la_case_du_joueur() {
        let state = Arc::new(RwLock::new(LuaGameState::default()));
        let lua = Lua::new();
        register(&lua, state.clone()).unwrap();
        {
            let mut s = state.write();
            s.cursor_bag_slot = Some((0, 1));
            s.cursor_item = Some(crate::state::ItemData { id: 117, name: "Tough Jerky".into(), icon: "INV_Misc_Food_16".into(), count: 5, ..Default::default() });
        }
        let (nom, n): (Option<String>, u32) = lua.load("local n,_,c = GetTradePlayerItemInfo(1) ClickTradeButton(1) n,_,c = GetTradePlayerItemInfo(1) return n, c").eval().unwrap();
        assert_eq!((nom.as_deref(), n), (Some("Tough Jerky"), 5));
        assert_eq!(state.read().pending_set_trade_item, Some((0, 0, 1)));
    }
}
