//! API C du grimoire (TSK-444), pour `SpellBookFrame.lua` du FrameXML 3.3.5a.
//!
//! Le grimoire designe un sort par son emplacement : un indice global, 1-based,
//! qui court d'onglet en onglet (General d'abord). Seul le rang le plus haut
//! de chaque sort est range, comme le client avec `ShowAllSpellRanks` a son
//! defaut : les deux jeux d'indices de `GetSpellTabInfo` sont donc les memes,
//! et `GetKnownSlotFromHighestRankSlot` rend l'emplacement tel quel.
//!
//! Le familier (`BOOKTYPE_PET`) n'est pas gere : `HasPetSpells` rend nil, et
//! le FrameXML masque alors l'onglet du familier.

use std::sync::Arc;

use mlua::prelude::*;
use parking_lot::RwLock;

use crate::state::{ActionSlotData, LuaGameState};

/// Le sort a l'emplacement `slot` (1-based), s'il existe.
pub fn sort_a_l_emplacement(st: &LuaGameState, slot: u32) -> Option<u32> {
    let mut reste = slot.checked_sub(1)? as usize;
    for onglet in &st.grimoire {
        if reste < onglet.sorts.len() {
            return Some(onglet.sorts[reste]);
        }
        reste -= onglet.sorts.len();
    }
    None
}

/// `nil` quand le livre demande est celui du familier.
fn livre_du_joueur(livre: &Option<String>) -> bool {
    !matches!(livre.as_deref(), Some("pet"))
}

/// TSK-997 suite : le sort a l'emplacement `slot` du livre demande (`pet` : grimoire du familier).
fn sort_du_livre(st: &LuaGameState, slot: u32, livre: &Option<String>) -> Option<u32> {
    if livre_du_joueur(livre) {
        sort_a_l_emplacement(st, slot)
    } else {
        st.pet_sorts.get(slot.checked_sub(1)? as usize).copied()
    }
}

/// Nom, rang et icone d'un sort du familier (grimoire du joueur, puis table des sorts, puis repli).
fn fiche_du_familier(st: &LuaGameState, id: u32) -> (String, String, String) {
    if let Some(f) = st.grimoire_sorts.get(&id) {
        return (f.nom.clone(), f.rang.clone(), f.icone.clone());
    }
    match st.spells_by_id.get(&id) {
        Some(sp) => (sp.name.clone(), sp.rank.clone(), sp.icon.clone()),
        None => (format!("Spell {id}"), String::new(), "Interface\\Icons\\INV_Misc_QuestionMark".to_string()),
    }
}

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let g = lua.globals();

    let st = state.clone();
    g.set("GetNumSpellTabs", lua.create_function(move |_, ()| Ok(st.read().grimoire.len()))?)?;

    // Six valeurs : `SpellBook_GetTabInfo` garde la seconde paire quand
    // `ShowAllSpellRanks` est faux, et un onglet absent rend des zeros plutot
    // que nil, faute de quoi la division par la taille de page leve une
    // erreur des l'`OnLoad` (meme constat chez WoWee, `lua_GetSpellTabInfo`).
    // Les formes que le joueur sait prendre (barre de formes, TSK-813).
    let st = state.clone();
    g.set("GetNumShapeshiftForms", lua.create_function(move |_, ()| Ok(st.read().formes_connues.len()))?)?;

    // `icone, nom, actif, utilisable` ; une forme absente rend nil.
    let st = state.clone();
    g.set("GetShapeshiftFormInfo", lua.create_function(move |_, index: usize| {
        let s = st.read();
        let Some(f) = index.checked_sub(1).and_then(|i| s.formes_connues.get(i)) else {
            return Ok((None, None, None, None));
        };
        // Forme 0 : présence ou aura, allumée quand le joueur porte l'aura du sort (TSK-814).
        let actif = if f.forme == 0 {
            s.player.auras.iter().any(|a| a.spell_id == f.sort)
        } else {
            s.contexte_de_cout.forme == f.forme
        };
        Ok((Some(f.icone.clone()), Some(f.nom.clone()), Some(actif), Some(true)))
    })?)?;

    // TSK-1067 : recharge d'une forme (`ShapeshiftBar_UpdateState`) : debut, duree, active. La
    // recharge globale suffit ici : les formes n'ont pas de recharge propre en 3.3.5a.
    let st = state.clone();
    g.set("GetShapeshiftFormCooldown", lua.create_function(move |_, _index: usize| {
        let s = st.read();
        let (debut, duree) = s.recharge_globale.unwrap_or((0.0, 0.0));
        Ok((debut, duree, 1))
    })?)?;
    // Barre de possession (controle d'une creature) : pas encore geree.
    g.set("IsPossessBarVisible", lua.create_function(|_, ()| Ok(false))?)?;
    g.set("GetPossessInfo", lua.create_function(|_, _i: LuaValue| Ok(LuaMultiValue::new()))?)?;

    // Quitter la forme : le serveur retire l'aura du sort de forme (`CMSG_CANCEL_AURA`).
    let st = state.clone();
    g.set("CancelShapeshiftForm", lua.create_function(move |_, ()| {
        let mut s = st.write();
        let active = s.contexte_de_cout.forme;
        if let Some(sort) = s.formes_connues.iter().find(|f| active != 0 && f.forme == active).map(|f| f.sort) {
            s.auras_a_annuler.push(sort);
        }
        Ok(())
    })?)?;

    let st = state.clone();
    g.set("GetSpellTabInfo", lua.create_function(move |_, index: usize| {
        let s = st.read();
        let Some(onglet) = index.checked_sub(1).and_then(|i| s.grimoire.get(i)) else {
            return Ok((String::new(), String::new(), 0usize, 0usize, 0usize, 0usize));
        };
        let decalage: usize = s.grimoire[..index - 1].iter().map(|o| o.sorts.len()).sum();
        let n = onglet.sorts.len();
        Ok((onglet.nom.clone(), onglet.icone.clone(), decalage, n, decalage, n))
    })?)?;

    // TSK-1176 : `IsSpellKnown(id[, familier])` (absent : les addons et les macros le lisent). Familier : faux.
    let st = state.clone();
    g.set("IsSpellKnown", lua.create_function(move |_, (id, familier): (u32, Option<bool>)| {
        let s = st.read();
        Ok(!familier.unwrap_or(false) && s.grimoire.iter().any(|o| o.sorts.contains(&id)))
    })?)?;

    let st = state.clone();
    g.set("GetSpellName", lua.create_function(move |_, (slot, livre): (u32, Option<String>)| {
        let s = st.read();
        if !livre_du_joueur(&livre) {
            return Ok(sort_du_livre(&s, slot, &livre).map(|id| fiche_du_familier(&s, id)).map_or((None, None), |(n, r, _)| (Some(n), Some(r))));
        }
        let Some(fiche) = sort_a_l_emplacement(&s, slot).and_then(|id| s.grimoire_sorts.get(&id)) else {
            return Ok((None, None));
        };
        Ok((Some(fiche.nom.clone()), Some(fiche.rang.clone())))
    })?)?;

    let st = state.clone();
    g.set("GetSpellTexture", lua.create_function(move |_, (slot, livre): (u32, Option<String>)| {
        let s = st.read();
        if !livre_du_joueur(&livre) {
            return Ok(sort_du_livre(&s, slot, &livre).map(|id| fiche_du_familier(&s, id).2));
        }
        Ok(sort_a_l_emplacement(&s, slot).and_then(|id| s.grimoire_sorts.get(&id)).map(|f| f.icone.clone()))
    })?)?;

    let st = state.clone();
    g.set("IsPassiveSpell", lua.create_function(move |_, (slot, _livre): (u32, Option<String>)| {
        let s = st.read();
        Ok(sort_a_l_emplacement(&s, slot).and_then(|id| s.grimoire_sorts.get(&id)).is_some_and(|f| f.passif))
    })?)?;

    let st = state.clone();
    g.set("GetSpellLink", lua.create_function(move |_, (slot, _livre): (u32, Option<String>)| {
        let s = st.read();
        Ok(sort_a_l_emplacement(&s, slot).and_then(|id| {
            s.grimoire_sorts.get(&id).map(|f| format!("|cff71d5ff|Hspell:{id}|h[{}]|h|r", f.nom))
        }))
    })?)?;

    // Lancer depuis le grimoire passe par la meme file que la barre d'action.
    let st = state.clone();
    g.set("CastSpell", lua.create_function(move |_, (slot, livre): (u32, Option<String>)| {
        let mut s = st.write();
        if !livre_du_joueur(&livre) {
            return Ok(());
        }
        if let Some(id) = sort_a_l_emplacement(&s, slot) {
            if !s.grimoire_sorts.get(&id).is_some_and(|f| f.passif) {
                s.pending_casts.push((id, None));
            }
        }
        Ok(())
    })?)?;

    // Prendre un sort sur le curseur, pour le poser sur une barre d'action
    // (`PlaceAction`, `api/action.rs`).
    let st = state.clone();
    g.set("PickupSpell", lua.create_function(move |_, (slot, livre): (u32, Option<String>)| {
        let mut s = st.write();
        // TSK-997 suite : un sort du grimoire du familier se prend aussi, pour sa barre (`PickupPetAction`).
        if !livre_du_joueur(&livre) {
            let Some(id) = sort_du_livre(&s, slot, &livre) else { return Ok(()) };
            let (nom, _, icone) = fiche_du_familier(&s, id);
            s.cursor_action = Some(ActionSlotData { slot: 0, action_type: "spell".into(), id, name: nom, texture: icone, is_usable: true, is_in_range: true, ..Default::default() });
            s.cursor_livre = Some(("pet".into(), slot));
            return Ok(());
        }
        let Some(id) = sort_a_l_emplacement(&s, slot) else { return Ok(()) };
        let Some(fiche) = s.grimoire_sorts.get(&id).cloned() else { return Ok(()) };
        if fiche.passif {
            return Ok(());
        }
        s.cursor_action = Some(ActionSlotData {
            slot: 0,
            action_type: "spell".into(),
            id,
            name: fiche.nom,
            texture: fiche.icone,
            is_usable: true,
            is_in_range: true,
            ..Default::default()
        });
        s.cursor_livre = Some(("spell".into(), slot));
        Ok(())
    })?)?;

    g.set("GetKnownSlotFromHighestRankSlot", lua.create_function(|_, slot: u32| Ok(slot))?)?;
    // TSK-997 suite : nombre de sorts du familier et jeton de son grimoire (`PET` chasseur, `DEMON` demoniste).
    let st = state.clone();
    g.set("HasPetSpells", lua.create_function(move |_, ()| {
        let s = st.read();
        if s.pet_sorts.is_empty() {
            return Ok((None, None));
        }
        Ok((Some(s.pet_sorts.len() as u32), Some(if s.player.class_id == 9 { "DEMON" } else { "PET" }.to_string())))
    })?)?;
    // Dans le client, `UpdateSpells` fait partir `SPELLS_CHANGED`, sur lequel
    // chaque `SpellButton` se redessine. Sans lui, changer d'onglet laissait
    // les sorts de l'onglet precedent. L'hote tire l'evenement a l'image
    // suivante (`grimoire::sync_lua_grimoire_system`).
    let st = state.clone();
    g.set("UpdateSpells", lua.create_function(move |_, ()| {
        st.write().grimoire_a_rafraichir = true;
        Ok(())
    })?)?;
    g.set("IsSelectedSpell", lua.create_function(|_, _: LuaMultiValue| Ok(false))?)?;
    g.set("GetSpellAutocast", lua.create_function(|_, _: LuaMultiValue| Ok(LuaValue::Nil))?)?;
    g.set("ToggleSpellAutocast", lua.create_function(|_, _: LuaMultiValue| Ok(()))?)?;

    // `SpellButton_OnEnter` : `GameTooltip:SetSpell(slot, livre)`.
    if let Ok(infobulle) = g.get::<LuaTable>("GameTooltip") {
        let st = state.clone();
        infobulle.set("SetSpell", lua.create_function(move |_, (this, slot, _livre): (LuaTable, u32, Option<String>)| {
            let lignes = {
                let s = st.read();
                sort_a_l_emplacement(&s, slot)
                    .and_then(|id| s.grimoire_sorts.get(&id))
                    .map(|f| (f.nom.clone(), f.rang.clone(), f.description.clone()))
            };
            let vider: LuaFunction = this.get("ClearLines")?;
            vider.call::<()>(this.clone())?;
            if let Some((nom, rang, description)) = lignes {
                let ajouter: LuaFunction = this.get("AddLine")?;
                ajouter.call::<()>((this.clone(), nom, 1.0f32, 1.0f32, 1.0f32))?;
                if !rang.is_empty() {
                    ajouter.call::<()>((this.clone(), rang, 0.5f32, 0.5f32, 0.5f32))?;
                }
                // TSK-513 : la description, nombres modifies par les talents du joueur, en or comme le client.
                if !description.is_empty() {
                    ajouter.call::<()>((this.clone(), description, 1.0f32, 0.82f32, 0.0f32))?;
                }
            }
            Ok(())
        })?)?;
        // TSK-837 : `PetActionButton_OnEnter` des sorts du familier : `GameTooltip:SetPetAction(case)`.
        let st = state.clone();
        infobulle.set("SetPetAction", lua.create_function(move |_, (this, case): (LuaTable, u32)| {
            let (nom, texte, auto) = {
                let s = st.read();
                let sort = case.checked_sub(1).and_then(|k| s.pet_boutons.get(k as usize)).map_or(0, |b| b & 0x00FF_FFFF);
                let donnees = s.spells_by_id.get(&sort);
                (
                    donnees.map(|d| d.name.clone()).filter(|n| !n.is_empty()),
                    donnees.map(|d| (d.rank.clone(), d.cast_time_ms, d.cost, d.max_range)),
                    case.checked_sub(1).and_then(|k| s.pet_boutons.get(k as usize)).is_some_and(|b| b >> 24 == 0xC1),
                )
            };
            let vider: LuaFunction = this.get("ClearLines")?;
            vider.call::<()>(this.clone())?;
            let Some(nom) = nom else { return Ok(()) };
            let show: LuaFunction = this.get("Show")?;
            let ajouter: LuaFunction = this.get("AddLine")?;
            show.call::<()>(this.clone())?;
            ajouter.call::<()>((this.clone(), nom, 1.0f32, 1.0f32, 1.0f32))?;
            if let Some((rang, incantation, cout, portee)) = texte {
                if !rang.is_empty() {
                    ajouter.call::<()>((this.clone(), rang, 0.5f32, 0.5f32, 0.5f32))?;
                }
                if cout > 0 {
                    ajouter.call::<()>((this.clone(), format!("{cout} Focus"), 1.0f32, 1.0f32, 1.0f32))?;
                }
                if portee > 0.0 {
                    ajouter.call::<()>((this.clone(), format!("{portee:.0} yd range"), 1.0f32, 1.0f32, 1.0f32))?;
                }
                ajouter.call::<()>((this.clone(), if incantation == 0 { "Instant cast".to_string() } else { format!("{:.1} sec cast", incantation as f32 / 1000.0) }, 1.0f32, 1.0f32, 1.0f32))?;
            }
            if auto {
                ajouter.call::<()>((this.clone(), "Autocast: on".to_string(), 0.1f32, 1.0f32, 0.1f32))?;
            }
            Ok(())
        })?)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::state::{OngletGrimoire, SortDuGrimoire};
    use crate::LuaEngine;

    fn moteur() -> LuaEngine {
        let engine = LuaEngine::new().unwrap();
        {
            let mut s = engine.state.write();
            s.grimoire = vec![
                OngletGrimoire { nom: "General".into(), icone: "g".into(), sorts: vec![6603, 8690] },
                OngletGrimoire { nom: "Arms".into(), icone: "a".into(), sorts: vec![78, 12294] },
            ];
            for (id, nom, rang, passif) in [
                (6603, "Attack", "", false),
                (8690, "Hearthstone", "", false),
                (78, "Heroic Strike", "Rank 3", false),
                (12294, "Mortal Strike", "Passive", true),
            ] {
                s.grimoire_sorts.insert(id, SortDuGrimoire { nom: nom.into(), rang: rang.into(), icone: format!("i{id}"), passif, ..Default::default() });
            }
        }
        engine
    }

    /// TSK-513 : l'infobulle du grimoire ecrit la description (deja modifiee par les talents) en or.
    #[test]
    fn tsk513_l_infobulle_du_grimoire_montre_la_description() {
        let e = moteur();
        e.state.write().grimoire_sorts.get_mut(&78).unwrap().description = "A strike that causes 33 damage.".into();
        let (n, texte, g): (u32, String, f32) = e
            .lua
            .load("GameTooltip:SetSpell(3, 'spell') local n = GameTooltip:NumLines() return n, GameTooltip.lines[n].text, GameTooltip.lines[n].g")
            .eval()
            .unwrap();
        assert_eq!((n, texte.as_str()), (3, "A strike that causes 33 damage."));
        assert!((g - 0.82).abs() < 1e-6);
    }

    /// TSK-1176 : `IsSpellKnown` existait pas (sonde du run `2026-11-11-c03b`).
    #[test]
    fn is_spell_known_lit_le_grimoire() {
        let e = moteur();
        assert!(e.lua.load("return IsSpellKnown(78) and not IsSpellKnown(72) and not IsSpellKnown(78, true)").eval::<bool>().unwrap());
    }

    /// TSK-997 suite : le livre `pet` lit le grimoire du familier ; `PickupSpell(i, "pet")` met le sort au curseur.
    #[test]
    fn le_grimoire_du_familier_se_lit_et_se_prend() {
        let engine = moteur();
        engine.state.write().pet_sorts = vec![17253, 2649];
        engine.state.write().grimoire_sorts.insert(17253, SortDuGrimoire { nom: "Bite".into(), rang: "Rank 1".into(), icone: "ibite".into(), ..Default::default() });
        let (n, jeton): (u32, String) = engine.lua.load("return HasPetSpells()").eval().unwrap();
        assert_eq!((n, jeton.as_str()), (2, "PET"));
        let (nom, rang): (String, String) = engine.lua.load("return GetSpellName(1, 'pet')").eval().unwrap();
        assert_eq!((nom.as_str(), rang.as_str()), ("Bite", "Rank 1"));
        let icone: String = engine.lua.load("return GetSpellTexture(1, 'pet')").eval().unwrap();
        assert_eq!(icone, "ibite");
        let nom: String = engine.lua.load("return GetSpellName(2, 'pet')").eval().unwrap();
        assert_eq!(nom, "Spell 2649");
        engine.lua.load("PickupSpell(1, 'pet')").exec().unwrap();
        let curseur = engine.state.read().cursor_action.clone().unwrap();
        assert_eq!((curseur.action_type.as_str(), curseur.id, curseur.name.as_str()), ("spell", 17253, "Bite"));
        let (genre, index, livre, id): (String, u32, String, u32) = engine.lua.load("return GetCursorInfo()").eval().unwrap();
        assert_eq!((genre.as_str(), index, livre.as_str(), id), ("spell", 1, "pet", 17253));
        engine.lua.load("PickupSpell(3)").exec().unwrap();
        let (genre, index, livre, id): (String, u32, String, u32) = engine.lua.load("return GetCursorInfo()").eval().unwrap();
        assert_eq!((genre.as_str(), index, livre.as_str(), id), ("spell", 3, "spell", 78));
        engine.state.write().pet_sorts.clear();
        let rien: Option<u32> = engine.lua.load("return HasPetSpells()").eval().unwrap();
        assert!(rien.is_none());
    }

    /// Les emplacements courent d'onglet en onglet ; le second onglet commence
    /// apres les sorts du premier.
    #[test]
    fn les_emplacements_courent_d_onglet_en_onglet() {
        let e = moteur();
        let (nom, _, decalage, n, haut_decalage, haut_n): (String, String, u32, u32, u32, u32) =
            e.lua.load("return GetSpellTabInfo(2)").eval().unwrap();
        assert_eq!((nom.as_str(), decalage, n, haut_decalage, haut_n), ("Arms", 2, 2, 2, 2));
        let (nom, rang): (String, String) = e.lua.load("return GetSpellName(3, 'spell')").eval().unwrap();
        assert_eq!((nom.as_str(), rang.as_str()), ("Heroic Strike", "Rank 3"));
        let hors: Option<String> = e.lua.load("return GetSpellName(9, 'spell')").eval().unwrap();
        assert_eq!(hors, None);
    }

    /// Un onglet absent rend six zeros, pas nil : le FrameXML divise dessus.
    #[test]
    fn un_onglet_absent_rend_des_zeros() {
        let e = moteur();
        let n: u32 = e.lua.load("return select(4, GetSpellTabInfo(7))").eval().unwrap();
        assert_eq!(n, 0);
    }

    /// Lancer un sort actif le met en file ; un passif, jamais.
    #[test]
    fn lancer_depuis_le_grimoire_passe_par_la_file_des_sorts() {
        let e = moteur();
        e.lua.load("CastSpell(3, 'spell') CastSpell(4, 'spell')").exec().unwrap();
        let file = e.state.read().pending_casts.clone();
        assert_eq!(file, vec![(78, None)]);
        e.lua.load("PickupSpell(3, 'spell')").exec().unwrap();
        assert_eq!(e.state.read().cursor_action.as_ref().map(|a| a.id), Some(78));
    }

    /// TSK-813 : la barre de formes liste les formes connues et marque celle du serveur.
    #[test]
    fn tsk813_les_formes_connues_et_la_forme_active() {
        let engine = moteur();
        {
            let mut s = engine.state.write();
            s.formes_connues = vec![
                crate::state::FormeConnue { sort: 5487, forme: 5, nom: "Bear Form".into(), icone: "ours".into() },
                crate::state::FormeConnue { sort: 768, forme: 1, nom: "Cat Form".into(), icone: "chat".into() },
            ];
            s.contexte_de_cout.forme = 1;
        }
        let r: String = engine
            .lua
            .load(r#"local i1,n1,a1 = GetShapeshiftFormInfo(1); local i2,n2,a2 = GetShapeshiftFormInfo(2); return GetNumShapeshiftForms()..n1..tostring(a1)..n2..tostring(a2)..tostring(GetShapeshiftFormInfo(3))"#)
            .eval()
            .unwrap();
        assert_eq!(r, "2Bear Formfalse" .to_string() + "Cat Formtruenil");
        engine.lua.load("CancelShapeshiftForm()").exec().unwrap();
        assert_eq!(engine.state.read().auras_a_annuler, vec![768], "le sort de la forme active part au serveur");
    }

    /// TSK-814 : une présence (forme 0) est allumée par l'aura du joueur, pas par la forme active.
    #[test]
    fn tsk814_une_presence_est_active_quand_le_joueur_porte_son_aura() {
        let engine = LuaEngine::new().unwrap();
        {
            let mut s = engine.state.write();
            s.formes_connues = vec![crate::state::FormeConnue { sort: 48266, forme: 0, nom: "Blood Presence".into(), icone: "sang".into() }];
        }
        let actif = |e: &LuaEngine| e.lua.load("local _, _, a = GetShapeshiftFormInfo(1) return a").eval::<bool>().unwrap();
        assert!(!actif(&engine));
        engine.state.write().player.auras.push(crate::state::AuraLua { spell_id: 48266, ..Default::default() });
        assert!(actif(&engine));
    }
}
