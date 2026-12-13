//! TSK-662 -- API des Maîtres de vol et Trajets Aériens (`TaxiFrame`).
//!
//! Expose l'ensemble des fonctions globales WoW 3.3.5a nécessaires au bon
//! fonctionnement de la carte de vol, des trajets aériens et de la prise de taxi.

use std::sync::Arc;
use parking_lot::RwLock;
use mlua::prelude::*;
use crate::state::LuaGameState;

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let globals = lua.globals();

    // TSK-1130 : `UnitOnTaxi(unit)`, connu pour le joueur.
    let st = state.clone();
    globals.set("UnitOnTaxi", lua.create_function(move |_, unit: Option<String>| {
        Ok(unit.is_some_and(|u| u.eq_ignore_ascii_case("player")) && st.read().sur_un_taxi)
    })?)?;
    // NumTaxiNodes() -> int
    let st = state.clone();
    globals.set(
        "NumTaxiNodes",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok(s.taxi_nodes.len() as u32)
        })?,
    )?;

    // TaxiNodeName(index) -> string
    let st = state.clone();
    globals.set(
        "TaxiNodeName",
        lua.create_function(move |_, index: usize| {
            let s = st.read();
            if index > 0 && index <= s.taxi_nodes.len() {
                Ok(s.taxi_nodes[index - 1].name.clone())
            } else {
                Ok("".to_string())
            }
        })?,
    )?;

    // TaxiNodePosition(index) -> x, y (0.0 .. 1.0)
    let st = state.clone();
    globals.set(
        "TaxiNodePosition",
        lua.create_function(move |_, index: usize| {
            let s = st.read();
            if index > 0 && index <= s.taxi_nodes.len() {
                let node = &s.taxi_nodes[index - 1];
                Ok((node.x, node.y))
            } else {
                Ok((0.0f32, 0.0f32))
            }
        })?,
    )?;

    // TaxiNodeCost(index) -> int (en cuivre)
    let st = state.clone();
    globals.set(
        "TaxiNodeCost",
        lua.create_function(move |_, index: usize| {
            let s = st.read();
            if index > 0 && index <= s.taxi_nodes.len() {
                Ok(s.taxi_nodes[index - 1].cost)
            } else {
                Ok(0u32)
            }
        })?,
    )?;

    // TaxiNodeGetType(index) -> "CURRENT" | "REACHABLE" | "DISTANT" | "NONE"
    let st = state.clone();
    globals.set(
        "TaxiNodeGetType",
        lua.create_function(move |_, index: usize| {
            let s = st.read();
            if index > 0 && index <= s.taxi_nodes.len() {
                Ok(s.taxi_nodes[index - 1].node_type.clone())
            } else {
                Ok("NONE".to_string())
            }
        })?,
    )?;

    // TakeTaxiNode(index) -> void
    let st = state.clone();
    globals.set(
        "TakeTaxiNode",
        lua.create_function(move |lua, index: usize| {
            {
                let mut s = st.write();
                if index > 0 && index <= s.taxi_nodes.len() {
                    let node_id = s.taxi_nodes[index - 1].id;
                    if let Some(npc_guid) = s.current_taxi_npc_guid {
                        s.pending_take_taxi = Some((npc_guid, node_id));
                    }
                }
            }
            // TSK-1130 : verrou relache avant `Hide` : `TaxiFrame_OnHide` appelle `CloseTaxiMap`, qui le reprend
            // (interblocage : le client restait fige).
            // Déclenche la fermeture de la fenêtre
            if let Ok(taxi_frame) = lua.globals().get::<LuaTable>("TaxiFrame") {
                let _ = taxi_frame.call_method::<()>("Hide", ());
            }
            Ok(())
        })?,
    )?;

    // CloseTaxiMap() -> void
    let st = state.clone();
    globals.set(
        "CloseTaxiMap",
        lua.create_function(move |_, ()| {
            let mut s = st.write();
            s.current_taxi_npc_guid = None;
            Ok(())
        })?,
    )?;

    // TaxiNodeSetCurrent(index) -> void : la destination survolee, dont la carte dessine la route
    // (`TaxiNodeOnButtonEnter`). TSK-1187 : elle remplacait le point de DEPART (`current_taxi_node_id`,
    // pose par SMSG_SHOWTAXINODES) : au clic, CMSG_ACTIVATETAXI partait d'Auberdine vers Auberdine et le
    // serveur refusait. Les routes sont deja par noeud (`routes`), rien a retenir ici (comme WoWee).
    globals.set("TaxiNodeSetCurrent", lua.create_function(|_, _index: usize| Ok(()))?)?;

    // GetNumRoutes(index) -> int
    let st = state.clone();
    globals.set(
        "GetNumRoutes",
        lua.create_function(move |_, index: usize| {
            let s = st.read();
            if index > 0 && index <= s.taxi_nodes.len() {
                Ok(s.taxi_nodes[index - 1].routes.len() as u32)
            } else {
                Ok(0u32)
            }
        })?,
    )?;

    // TaxiGetSrcX(index, routeIndex) -> float
    let st = state.clone();
    globals.set(
        "TaxiGetSrcX",
        lua.create_function(move |_, (index, route_index): (usize, usize)| {
            let s = st.read();
            if index > 0 && index <= s.taxi_nodes.len() {
                let node = &s.taxi_nodes[index - 1];
                if route_index > 0 && route_index <= node.routes.len() {
                    return Ok(node.routes[route_index - 1].0);
                }
            }
            Ok(0.0f32)
        })?,
    )?;

    // TaxiGetSrcY(index, routeIndex) -> float
    let st = state.clone();
    globals.set(
        "TaxiGetSrcY",
        lua.create_function(move |_, (index, route_index): (usize, usize)| {
            let s = st.read();
            if index > 0 && index <= s.taxi_nodes.len() {
                let node = &s.taxi_nodes[index - 1];
                if route_index > 0 && route_index <= node.routes.len() {
                    return Ok(node.routes[route_index - 1].1);
                }
            }
            Ok(0.0f32)
        })?,
    )?;

    // TaxiGetDestX(index, routeIndex) -> float
    let st = state.clone();
    globals.set(
        "TaxiGetDestX",
        lua.create_function(move |_, (index, route_index): (usize, usize)| {
            let s = st.read();
            if index > 0 && index <= s.taxi_nodes.len() {
                let node = &s.taxi_nodes[index - 1];
                if route_index > 0 && route_index <= node.routes.len() {
                    return Ok(node.routes[route_index - 1].2);
                }
            }
            Ok(0.0f32)
        })?,
    )?;

    // TaxiGetDestY(index, routeIndex) -> float
    let st = state.clone();
    globals.set(
        "TaxiGetDestY",
        lua.create_function(move |_, (index, route_index): (usize, usize)| {
            let s = st.read();
            if index > 0 && index <= s.taxi_nodes.len() {
                let node = &s.taxi_nodes[index - 1];
                if route_index > 0 && route_index <= node.routes.len() {
                    return Ok(node.routes[route_index - 1].3);
                }
            }
            Ok(0.0f32)
        })?,
    )?;

    // SetTaxiMap(texture) -> void
    globals.set(
        "SetTaxiMap",
        lua.create_function(|_, texture_frame: LuaValue| {
            if let LuaValue::Table(tbl) = texture_frame {
                let _ = tbl.call_method::<()>("SetTexture", "Interface\\TaxiFrame\\TAXIMAP0");
            }
            Ok(())
        })?,
    )?;

    // TaxiGetNodeSlot(nodeId) -> 1-based index or 0
    let st = state.clone();
    globals.set(
        "TaxiGetNodeSlot",
        lua.create_function(move |_, node_id: u32| {
            let s = st.read();
            for (idx, node) in s.taxi_nodes.iter().enumerate() {
                if node.id == node_id {
                    return Ok((idx + 1) as u32);
                }
            }
            Ok(0u32)
        })?,
    )?;

    // SetTooltipMoney(tooltip, money, type)
    globals.set(
        "SetTooltipMoney",
        lua.create_function(|_lua, (tooltip, money): (LuaValue, u32)| {
            if let LuaValue::Table(tt) = tooltip {
                let gold = money / 10000;
                let silver = (money % 10000) / 100;
                let copper = money % 100;
                let mut parts = Vec::new();
                if gold > 0 {
                    parts.push(format!("{gold} po"));
                }
                if silver > 0 || gold > 0 {
                    parts.push(format!("{silver} pa"));
                }
                parts.push(format!("{copper} pc"));
                let money_str = parts.join(" ");

                let text = format!("Prix : {money_str}");
                let _ = tt.call_method::<()>("AddLine", (text, 1.0f32, 1.0f32, 1.0f32));
            }
            Ok(())
        })?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::TaxiNodeLua;

    #[test]
    fn test_taxi_api_registration_and_calls() {
        let lua = Lua::new();
        let state = Arc::new(RwLock::new(LuaGameState::default()));
        {
            let mut s = state.write();
            s.current_taxi_npc_guid = Some(0xDEADBEEF);
            s.taxi_nodes = vec![
                TaxiNodeLua {
                    id: 1,
                    name: "Comté-de-l'Or, Forêt d'Elwynn".into(),
                    x: 0.5,
                    y: 0.6,
                    cost: 0,
                    node_type: "CURRENT".into(),
                    routes: vec![],
                chemin: Vec::new(),
                },
                TaxiNodeLua {
                    id: 2,
                    name: "Hurlevent".into(),
                    x: 0.48,
                    y: 0.65,
                    cost: 150, // 1 pa 50 pc
                    node_type: "REACHABLE".into(),
                    routes: vec![(0.5, 0.6, 0.48, 0.65)],
                chemin: Vec::new(),
                },
            ];
        }

        register(&lua, state.clone()).expect("taxi api registration");

        let num_nodes: u32 = lua.load("return NumTaxiNodes()").eval().unwrap();
        assert_eq!(num_nodes, 2);

        let name: String = lua.load("return TaxiNodeName(1)").eval().unwrap();
        assert_eq!(name, "Comté-de-l'Or, Forêt d'Elwynn");

        let (x, y): (f32, f32) = lua.load("return TaxiNodePosition(2)").eval().unwrap();
        assert_eq!(x, 0.48);
        assert_eq!(y, 0.65);

        let cost: u32 = lua.load("return TaxiNodeCost(2)").eval().unwrap();
        assert_eq!(cost, 150);

        let ntype: String = lua.load("return TaxiNodeGetType(2)").eval().unwrap();
        assert_eq!(ntype, "REACHABLE");

        let routes: u32 = lua.load("return GetNumRoutes(2)").eval().unwrap();
        assert_eq!(routes, 1);

        let sx: f32 = lua.load("return TaxiGetSrcX(2, 1)").eval().unwrap();
        assert_eq!(sx, 0.5);

        lua.load("TakeTaxiNode(2)").exec().unwrap();
        assert_eq!(state.read().pending_take_taxi, Some((0xDEADBEEF, 2)));
    }
}

#[cfg(test)]
mod tests_tsk1130 {
    use crate::LuaEngine;

    /// `TakeTaxiNode` ferme `TaxiFrame`, dont l'`OnHide` appelle `CloseTaxiMap` : pas d'interblocage, et le vol part.
    #[test]
    fn prendre_un_vol_ferme_la_carte_sans_se_bloquer() {
        let engine = LuaEngine::new().unwrap();
        {
            let mut s = engine.state.write();
            s.current_taxi_npc_guid = Some(9);
            s.taxi_nodes = vec![crate::state::TaxiNodeLua { id: 244, name: "Wintergarde".into(), ..Default::default() }];
        }
        engine.execute("TaxiFrame = CreateFrame('Frame', 'TaxiFrame', UIParent) TaxiFrame:SetScript('OnHide', function() CloseTaxiMap() end) TaxiFrame:Show() TakeTaxiNode(1)").unwrap();
        assert_eq!(engine.state.read().pending_take_taxi, Some((9, 244)));
    }

    /// TSK-1187 : survoler une destination ne change pas le point de depart du vol.
    #[test]
    fn survoler_une_destination_garde_le_point_de_depart() {
        let engine = LuaEngine::new().unwrap();
        {
            let mut s = engine.state.write();
            s.current_taxi_node_id = Some(27);
            s.current_taxi_npc_guid = Some(9);
            s.taxi_nodes = vec![
                crate::state::TaxiNodeLua { id: 26, name: "Auberdine".into(), node_type: "REACHABLE".into(), ..Default::default() },
                crate::state::TaxiNodeLua { id: 27, name: "Rut'theran".into(), node_type: "CURRENT".into(), ..Default::default() },
            ];
        }
        engine.execute("TaxiNodeSetCurrent(1) TakeTaxiNode(1)").unwrap();
        let s = engine.state.read();
        assert_eq!(s.current_taxi_node_id, Some(27));
        assert_eq!(s.pending_take_taxi, Some((9, 26)));
    }
}
