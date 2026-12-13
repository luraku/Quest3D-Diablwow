//! Bindings de l'API Blizzard Action* (GetActionInfo, GetActionTexture, UseAction, etc.)

use std::sync::Arc;
use parking_lot::RwLock;
use mlua::prelude::*;
use crate::state::LuaGameState;

#[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let globals = lua.globals();

    // HasAction(slot) -> boolean
    let st = state.clone();
    globals.set(
        "HasAction",
        lua.create_function(move |_, slot: u32| {
            let s = st.read();
            Ok(s.action_slots.get(&slot).map(|a| a.id > 0).unwrap_or(false))
        })?,
    )?;

    // GetActionInfo(slot) -> actionType, id, subType
    let st = state.clone();
    globals.set(
        "GetActionInfo",
        lua.create_function(move |_, slot: u32| {
            let s = st.read();
            if let Some(action) = s.action_slots.get(&slot) {
                Ok((
                    Some(action.action_type.clone()),
                    Some(action.id),
                    Some("".to_string()),
                ))
            } else {
                Ok((None, None, None))
            }
        })?,
    )?;

    // GetActionTexture(slot) -> texture
    let st = state.clone();
    globals.set(
        "GetActionTexture",
        lua.create_function(move |_, slot: u32| {
            let s = st.read();
            Ok(s.action_slots.get(&slot).map(|a| a.texture.clone()))
        })?,
    )?;

    // GetActionText(slot) -> text
    let st = state.clone();
    globals.set(
        "GetActionText",
        lua.create_function(move |_, slot: u32| {
            let s = st.read();
            // TSK-586 : dans le client, seule une macro porte un texte. `ActionButton_Update`
            // pose ce retour dans `ActionButtonNName` ; rendre le nom du sort y ecrivait
            // « Colere (Rang 1) » en travers de chaque bouton.
            Ok(s.action_slots
                .get(&slot)
                .filter(|a| a.action_type == "macro")
                .map(|a| a.name.clone()))
        })?,
    )?;

    // TSK-984 lot C : GetTotemInfo(slot) -> haveTotem, name, startTime, duration, icon ; GetTotemTimeLeft(slot).
    let st = state.clone();
    globals.set(
        "GetTotemInfo",
        lua.create_function(move |lua, slot: i32| {
            let s = st.read();
            match usize::try_from(slot - 1).ok().and_then(|i| s.totems.get(i)).and_then(|t| t.as_ref()) {
                Some(t) => (true, t.nom.clone(), t.debut, t.duree_s, t.icone.clone()).into_lua_multi(lua),
                None => (false, String::new(), 0.0f64, 0.0f64, String::new()).into_lua_multi(lua),
            }
        })?,
    )?;
    let st = state.clone();
    globals.set(
        "GetTotemTimeLeft",
        lua.create_function(move |_, slot: i32| {
            let s = st.read();
            Ok(usize::try_from(slot - 1)
                .ok()
                .and_then(|i| s.totems.get(i))
                .and_then(|t| t.as_ref())
                .map_or(0.0, |t| (t.debut + t.duree_s - f64::from(s.current_time)).max(0.0)))
        })?,
    )?;

    // GetActionCooldown(slot) -> start, duration, enable
    let st = state.clone();
    globals.set(
        "GetActionCooldown",
        lua.create_function(move |_, slot: u32| {
            let s = st.read();
            if let Some(a) = s.action_slots.get(&slot) {
                Ok((a.cooldown_start, a.cooldown_duration, 1))
            } else {
                Ok((0.0, 0.0, 1))
            }
        })?,
    )?;

    // IsActionInRange(slot, [unit]) -> boolean
    let st = state.clone();
    globals.set(
        "IsActionInRange",
        lua.create_function(move |_, (slot, _unit): (u32, Option<String>)| {
            let s = st.read();
            // nil quand la portee ne s'applique pas : le client d'origine cache alors l'indicateur.
            Ok(s.action_slots.get(&slot).filter(|a| !a.sans_portee).map(|a| if a.is_in_range { 1 } else { 0 }))
        })?,
    )?;

    // IsUsableAction(slot) -> isUsable, notEnoughMana
    let st = state.clone();
    globals.set(
        "IsUsableAction",
        lua.create_function(move |_, slot: u32| {
            let s = st.read();
            if let Some(a) = s.action_slots.get(&slot) {
                // TSK-813 C08 : sort refuse dans la forme actuelle : bouton grise.
                let forme_ok = a.action_type != "spell" || s.refus_de_forme(a.id).is_none();
                Ok((a.is_usable && forme_ok, false))
            } else {
                Ok((false, false))
            }
        })?,
    )?;

    // UseAction(slot, [unit/checkCursor], [button/onSelf])
    //
    // TSK-586 : `SECURE_ACTIONS.action` appelle `UseAction(action, unit, button)`
    // avec deux chaînes. La signature n'acceptait que des booléens, et le clic
    // se terminait en erreur de conversion avant d'atteindre l'état.
    let st = state.clone();
    globals.set(
        "UseAction",
        lua.create_function(move |_, (slot, _unit, _button): (u32, Option<LuaValue>, Option<LuaValue>)| {
            let mut s = st.write();
            if s.action_slots.contains_key(&slot) {
                s.pending_actions.push(slot);
                Ok(true)
            } else {
                Ok(false)
            }
        })?,
    )?;

    // PickupAction(slot)
    let st = state.clone();
    globals.set(
        "PickupAction",
        lua.create_function(move |lua, slot: u32| {
            let mut s = st.write();
            if let Some(action) = s.action_slots.remove(&slot) {
                s.cursor_action = Some(action);
                s.cursor_livre = None;
                s.pending_action_placements.push((slot, None));
            }
            drop(s);
            let _ = lua.load(format!(
                r#"
                local slot = {slot}
                if ActionButton_Update then
                    local btn = _G["ActionButton"..slot]
                    if btn then ActionButton_Update(btn) end
                end
                "#
            )).exec();
            Ok(())
        })?,
    )?;

    // PlaceAction(slot)
    let st = state.clone();
    globals.set(
        "PlaceAction",
        lua.create_function(move |lua, slot: u32| {
            let mut s = st.write();
            // TSK-591 : un objet tenu au curseur se pose aussi sur une barre, comme dans le
            // client : la case recoit l'objet (par son entree), l'objet reste dans son sac et
            // le curseur se vide. L'hote envoie le bouton d'objet au serveur (`gui_host`).
            let action = match s.cursor_action.take() {
                Some(a) => Some(a),
                None => match s.cursor_item.take() {
                    Some(objet) => {
                        s.cursor_bag_slot = None;
                        s.cursor_equipped_bag = None;
                        s.cursor_equipped_slot = None;
                        s.cursor_split_count = None;
                        Some(crate::state::ActionSlotData {
                            slot,
                            action_type: "item".into(),
                            id: objet.id,
                            name: objet.name,
                            texture: objet.icon,
                            is_usable: true,
                            is_in_range: true,
                            sans_portee: true,
                            ..Default::default()
                        })
                    }
                    None => None,
                },
            };
            s.cursor_livre = None;
            if let Some(mut action) = action {
                action.slot = slot;
                s.action_slots.insert(slot, action.clone());
                s.pending_action_placements.push((slot, Some(action)));
            }
            drop(s);
            let _ = lua.load(format!(
                r#"
                local slot = {slot}
                if ActionButton_Update then
                    local btn = _G["ActionButton"..slot]
                    if btn then ActionButton_Update(btn) end
                end
                "#
            )).exec();
            Ok(())
        })?,
    )?;

    // IsCurrentAction(slot) / IsAutoRepeatAction(slot) -> boolean
    //
    // TSK-586 : `ActionButton_UpdateState` et `ActionButton_UpdateFlash` les
    // appellent avant la pose de l'icône. Leur absence interrompait
    // `ActionButton_Update` a sa quatrieme ligne : les douze boutons restaient
    // sans texture en jeu, alors meme que `GetActionTexture` repondait.
    //
    // Quest3D ne suit pas d'action en cours ; le tir automatique (TSK-984 suite) vient de l'hote
    // (`tir_automatique`) et fait clignoter la case du sort qui se repete.
    globals.set(
        "IsCurrentAction",
        lua.create_function(|_, _slot: u32| Ok(false))?,
    )?;
    let st = state.clone();
    globals.set(
        "IsAutoRepeatAction",
        lua.create_function(move |_, slot: u32| {
            let s = st.read();
            Ok(s.tir_automatique.is_some_and(|sort| s.action_slots.get(&slot).is_some_and(|a| a.action_type == "spell" && a.id == sort)))
        })?,
    )?;

    // IsAttackAction(slot) -> boolean
    //
    // `ActionButton_UpdateFlash` s'en sert pour faire clignoter l'attaque
    // automatique. Quest3D ne place aucune attaque en barre d'action.
    globals.set(
        "IsAttackAction",
        lua.create_function(|_, _slot: u32| Ok(false))?,
    )?;

    // GetActionCount(slot) -> number
    //
    // Nombre de charges d'un consommable place en barre. Quest3D n'y met que
    // des sorts, qui n'en ont pas.
    let st = state.clone();
    globals.set(
        "GetActionCount",
        lua.create_function(move |_, slot: u32| {
            let _ = st.read().action_slots.get(&slot);
            Ok(0u32)
        })?,
    )?;

    // IsConsumableAction(slot) / IsStackableAction(slot) -> boolean
    //
    // TSK-586 : `ActionButton_Update` les interroge pour décider s'il affiche le
    // nom de l'action ou un compteur de charges. Les emplacements de Quest3D ne
    // contiennent que des sorts : ni consommable, ni empilable.
    globals.set(
        "IsConsumableAction",
        lua.create_function(|_, _slot: u32| Ok(false))?,
    )?;
    globals.set(
        "IsStackableAction",
        lua.create_function(|_, _slot: u32| Ok(false))?,
    )?;

    // IsEquippedAction(slot) -> boolean
    //
    // TSK-586 : `ActionButton_Update` s'en sert pour poser le liseré vert des
    // objets équipés. Quest3D ne met que des sorts dans ses emplacements
    // d'action, et ne lit pas l'équipement d'un objet placé en barre : aucun
    // emplacement n'est donc équipé, et le liseré reste absent.
    globals.set(
        "IsEquippedAction",
        lua.create_function(|_, _slot: u32| Ok(false))?,
    )?;

    // GetActionBarPage() / ChangeActionBarPage(page) -- TSK-794.
    //
    // La barre principale a six pages de douze cases (`ActionButton_CalculateAction`
    // : action = id + (page - 1) * 12). Changer de page note la page, met a jour
    // `CURRENT_ACTIONBAR_PAGE` et demande a l'hote d'annoncer
    // `ACTIONBAR_PAGE_CHANGED`, comme le client d'origine.
    let st = state.clone();
    globals.set(
        "GetActionBarPage",
        lua.create_function(move |_, ()| Ok(st.read().action_page.max(1)))?,
    )?;
    let st = state.clone();
    globals.set(
        "ChangeActionBarPage",
        lua.create_function(move |lua, page: Option<u32>| {
            let page = page.unwrap_or(1).clamp(1, 6);
            {
                let mut s = st.write();
                if s.action_page == page {
                    return Ok(());
                }
                s.action_page = page;
                s.page_changee = true;
            }
            lua.globals().set("CURRENT_ACTIONBAR_PAGE", page)?;
            Ok(())
        })?,
    )?;
    // TSK-795 -- Get/SetActionBarToggles : les quatre barres supplementaires du
    // menu d'interface. `MultiActionBar_Update` decide de leur affichage depuis
    // les globales `SHOW_MULTI_ACTIONBAR_1..4`, posees ici comme le client.
    let st = state.clone();
    globals.set(
        "GetActionBarToggles",
        lua.create_function(move |_, ()| {
            let b = st.read().barres_laterales;
            Ok((b[0], b[1], b[2], b[3]))
        })?,
    )?;
    let st = state.clone();
    globals.set(
        "SetActionBarToggles",
        lua.create_function(move |lua, (a, b, c, d, _toujours): (Option<LuaValue>, Option<LuaValue>, Option<LuaValue>, Option<LuaValue>, Option<LuaValue>)| {
            let vrai = |v: &Option<LuaValue>| match v {
                None | Some(LuaValue::Nil) | Some(LuaValue::Boolean(false)) => false,
                Some(LuaValue::String(s)) => s.to_str().map(|t| t == "1").unwrap_or(false),
                Some(LuaValue::Integer(0)) => false,
                Some(LuaValue::Number(n)) => *n != 0.0,
                _ => true,
            };
            let valeurs = [vrai(&a), vrai(&b), vrai(&c), vrai(&d)];
            {
                let mut s = st.write();
                if s.barres_laterales != valeurs {
                    s.barres_laterales = valeurs;
                    s.barres_a_sauver = true;
                }
            }
            let g = lua.globals();
            for (i, v) in valeurs.iter().enumerate() {
                g.set(format!("SHOW_MULTI_ACTIONBAR_{}", i + 1), if *v { LuaValue::Boolean(true) } else { LuaValue::Nil })?;
            }
            if let Ok(Some(maj)) = g.get::<Option<LuaFunction>>("MultiActionBar_Update") {
                let _ = maj.call::<()>(());
            }
            Ok(())
        })?,
    )?;
    // Pas de forme ni de posture suivie ici : jamais de barre « bonus ».
    // TSK-1069 : page de la forme du joueur (chat 1, ours 3...) : la barre principale bascule sur
    // les cases 73+ en forme, comme le client. Toujours 0 jusqu'ici : en forme feline, les sorts
    // de la forme humaine restaient sous les doigts et le serveur les refusait.
    let st = state.clone();
    globals.set("GetBonusBarOffset", lua.create_function(move |_, ()| {
        let s = st.read();
        Ok(s.barres_de_forme.get(&s.contexte_de_cout.forme).copied().unwrap_or(0))
    })?)?;

    // GetCursorInfo() -> type, ...
    let st = state.clone();
    globals.set(
        "GetCursorInfo",
        lua.create_function(move |_, ()| {
            let s = st.read();
            // TSK-997 suite : un sort pris au grimoire (du joueur ou du familier) se presente comme le
            // client 3.3.5 : `"spell", index, livre, id` ; une action prise sur une barre garde sa forme.
            if let (Some(action), Some((livre, index))) = (&s.cursor_action, &s.cursor_livre) {
                if action.action_type == "spell" {
                    return Ok((Some("spell".to_string()), Some(*index), Some(livre.clone()), Some(action.id)));
                }
            }
            if let Some(action) = &s.cursor_action {
                Ok((Some("action".to_string()), Some(action.id), Some(action.action_type.clone()), None))
            } else if let Some(item) = &s.cursor_item {
                Ok((Some("item".to_string()), Some(item.id), Some(item.name.clone()), None))
            } else {
                Ok((None, None, None, None))
            }
        })?,
    )?;

    // Journal du joueur (2026-10-04) : trois appels de FrameXML levaient « attempt
    // to call global ... (a nil value) » a chaque ouverture du grimoire, survol du
    // micro-menu ou clic sur le cadre du joueur. Les grilles des barres multiples
    // (`MultiActionBars.lua`, non charge) n'existent pas ici ; aucun addon ni
    // compteur memoire ; la selection d'un joueur est faite par le natif
    // (`combat_target`), le Lua n'a rien a y ajouter.
    // Auto-attaque demandee par le Lua (macros `/startattack`, `AttackTarget()`) : intention consommee par l'hote.
    for (nom, demarre) in [("AttackTarget", true), ("StartAttack", true), ("StopAttack", false)] {
        let st = state.clone();
        globals.set(nom, lua.create_function(move |_, _: LuaMultiValue| {
            st.write().pending_attaques.push(demarre);
            Ok(())
        })?)?;
    }

    for nom in [
        "MultiActionBar_ShowAllGrids",
        "MultiActionBar_HideAllGrids",
        "UpdateAddOnMemoryUsage",
        "UpdateAddOnCPUUsage",
        // Journal du joueur (2026-10-04, 2e lot) : menu du jeu et carte du monde.
        "SetUIVisibility",
    ] {
        if globals.get::<LuaValue>(nom)?.is_nil() {
            globals.set(nom, lua.create_function(|_, _: LuaMultiValue| Ok(()))?)?;
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::ActionSlotData;

    #[test]
    fn les_appels_de_framexml_absents_du_client_ne_levent_plus_d_erreur() {
        let lua = Lua::new();
        register(&lua, Arc::new(RwLock::new(LuaGameState::default()))).unwrap();
        lua.load("MultiActionBar_ShowAllGrids(); MultiActionBar_HideAllGrids(); UpdateAddOnMemoryUsage(); SetUIVisibility(true)")
            .exec()
            .expect("les quatre appels du journal du joueur doivent exister");
    }

    #[test]
    fn la_case_du_tir_automatique_clignote() {
        let lua = Lua::new();
        let state = Arc::new(RwLock::new(LuaGameState::default()));
        register(&lua, state.clone()).unwrap();
        state.write().action_slots.insert(1, ActionSlotData { slot: 1, action_type: "spell".into(), id: 75, name: "Tir automatique".into(), ..Default::default() });
        assert!(!lua.load("return IsAutoRepeatAction(1)").eval::<bool>().unwrap());
        state.write().tir_automatique = Some(75);
        assert!(lua.load("return IsAutoRepeatAction(1)").eval::<bool>().unwrap());
        assert!(!lua.load("return IsAutoRepeatAction(2)").eval::<bool>().unwrap());
    }

    #[test]
    fn les_totems_viennent_de_l_etat() {
        let lua = Lua::new();
        let state = Arc::new(RwLock::new(LuaGameState::default()));
        register(&lua, state.clone()).unwrap();
        let (present, nom): (bool, String) = lua.load("return GetTotemInfo(2)").eval().unwrap();
        assert!(!present && nom.is_empty());
        {
            let mut s = state.write();
            s.current_time = 100.0;
            s.totems[1] = Some(crate::state::TotemLua { guid: 9, spell_id: 3599, nom: "Totem incendiaire".into(), icone: "Interface\\Icons\\Spell_Fire_SearingTotem".into(), debut: 90.0, duree_s: 60.0 });
        }
        let (present, nom, debut, duree, icone): (bool, String, f64, f64, String) = lua.load("return GetTotemInfo(2)").eval().unwrap();
        assert!(present);
        assert_eq!((nom.as_str(), debut, duree), ("Totem incendiaire", 90.0, 60.0));
        assert!(icone.ends_with("SearingTotem"));
        assert_eq!(lua.load("return GetTotemTimeLeft(2)").eval::<f64>().unwrap(), 50.0);
    }

    #[test]
    fn test_place_and_pickup_action_records_pending_placements() {
        let lua = Lua::new();
        let state = Arc::new(RwLock::new(LuaGameState::default()));
        register(&lua, state.clone()).unwrap();

        // Poser un sort sur le curseur
        {
            let mut s = state.write();
            s.cursor_action = Some(ActionSlotData {
                slot: 0,
                action_type: "spell".into(),
                id: 1126,
                name: "Mark of the Wild".into(),
                texture: "Interface\\Icons\\Spell_Nature_Regeneration".into(),
                is_usable: true,
                ..Default::default()
            });
        }

        // PlaceAction(5)
        lua.load("PlaceAction(5)").exec().unwrap();
        {
            let s = state.read();
            assert!(s.cursor_action.is_none());
            assert_eq!(s.action_slots.get(&5).map(|a| a.id), Some(1126));
            assert_eq!(s.pending_action_placements.len(), 1);
            assert_eq!(s.pending_action_placements[0].0, 5);
            assert_eq!(s.pending_action_placements[0].1.as_ref().map(|a| a.id), Some(1126));
        }

        // PickupAction(5)
        lua.load("PickupAction(5)").exec().unwrap();
        {
            let s = state.read();
            assert_eq!(s.cursor_action.as_ref().map(|a| a.id), Some(1126));
            assert!(!s.action_slots.contains_key(&5));
            assert_eq!(s.pending_action_placements.len(), 2);
            assert_eq!(s.pending_action_placements[1].0, 5);
            assert!(s.pending_action_placements[1].1.is_none());
        }
    }

    /// TSK-591 : sort, action et objet passent tous par le même curseur pour
    /// atteindre une barre : `PickupSpell`/`PickupAction`/`PickupContainerItem`
    /// puis `PlaceAction`, et une seule intention par pose.
    #[test]
    fn tsk591_sort_action_et_objet_se_posent_par_le_curseur() {
        use crate::state::{ItemData, OngletGrimoire, SortDuGrimoire};
        let engine = crate::LuaEngine::new().unwrap();
        {
            let mut s = engine.state.write();
            s.grimoire = vec![OngletGrimoire { nom: "General".into(), icone: "g".into(), sorts: vec![6603, 78] }];
            s.grimoire_sorts.insert(78, SortDuGrimoire { nom: "Heroic Strike".into(), icone: "i78".into(), ..Default::default() });
            let mut sac = vec![None; 16];
            sac[0] = Some(ItemData { id: 6948, name: "Hearthstone".into(), icon: "INV_Misc_Rune_01".into(), quality: 1, count: 1, ..Default::default() });
            s.bags.insert(0, sac);
        }
        // Sort du grimoire -> case 5.
        engine.lua.load("PickupSpell(2, 'spell'); PlaceAction(5)").exec().unwrap();
        // Action de la case 5 -> case 7.
        engine.lua.load("PickupAction(5); PlaceAction(7)").exec().unwrap();
        // Objet du sac a dos -> case 6.
        engine.lua.load("PickupContainerItem(0, 1)").exec().unwrap();
        let (genre, id): (String, u32) = engine.lua.load("local t, id = GetCursorInfo() return t, id").eval().unwrap();
        assert_eq!((genre.as_str(), id), ("item", 6948));
        engine.lua.load("PlaceAction(6)").exec().unwrap();

        let s = engine.state.read();
        let poses: Vec<(u32, Option<(String, u32)>)> = s
            .pending_action_placements
            .iter()
            .map(|(case, a)| (*case, a.as_ref().map(|a| (a.action_type.clone(), a.id))))
            .collect();
        assert_eq!(
            poses,
            vec![
                (5, Some(("spell".into(), 78))),
                (5, None),
                (7, Some(("spell".into(), 78))),
                (6, Some(("item".into(), 6948))),
            ]
        );
        assert_eq!(s.action_slots.get(&6).map(|a| (a.action_type.as_str(), a.texture.as_str())), Some(("item", "INV_Misc_Rune_01")));
        assert!(s.cursor_item.is_none() && s.cursor_bag_slot.is_none() && s.cursor_action.is_none() && s.cursor_livre.is_none(), "curseur vide");
        assert!(s.pending_item_moves.is_empty(), "l'objet reste dans son sac");
        assert!(s.bags[&0][0].is_some(), "l'objet reste dans son sac");
    }
}

