//! API de l'ecran de personnage : competences et reputations (TSK-542).
//!
//! Les listes vivent dans `LuaGameState` (`skills`, `factions`). Tant que le
//! moteur ne les alimente pas, elles sont vides : les onglets s'affichent
//! vides plutot que de montrer des lignes inventees.

use std::sync::Arc;
use parking_lot::RwLock;
use mlua::prelude::*;
use crate::state::{FactionRequest, LuaGameState};
use crate::events::EventDispatcher;

/// « Dismiss Pet » : renvoie un familier de chasseur sans le supprimer.
const SORT_RENVOYER_LE_FAMILIER: u32 = 2641;

pub fn register(
    lua: &Lua,
    state: Arc<RwLock<LuaGameState>>,
    dispatcher: Arc<RwLock<EventDispatcher>>,
) -> LuaResult<()> {
    let globals = lua.globals();

    // -- Competences ---------------------------------------------------------

    let st = state.clone();
    globals.set(
        "GetNumSkillLines",
        lua.create_function(move |_, ()| Ok(lignes_visibles(&st.read().skills).len() as u32))?,
    )?;

    // GetSkillLineInfo(index) -> nom, estEnTete, estDeployee, rang, pointsTemp,
    // modificateur, maxRang, estAbandonnable, coutDApprentissage, coutDeRang,
    // niveauMini, typeDeCout, description
    let st = state.clone();
    globals.set(
        "GetSkillLineInfo",
        lua.create_function(move |lua, index: usize| {
            let s = st.read();
            // TSK-542 palier C : `SkillFrame_UpdateSkills` finit par
            // `SkillDetailFrame_SetStatusBar(GetSelectedSkill())`, sans garde,
            // et la ligne suivante fait `skillRank + numTempPoints`. Ne rien
            // rendre pour un index hors liste interrompait donc tout le
            // rafraichissement -- y compris les lignes deja alimentees. On rend
            // la forme d'« aucune competence selectionnee » : un nom vide et
            // des zeros, que le detail affiche comme une barre vide.
            let vide = crate::state::SkillLineData::default();
            let visibles = lignes_visibles(&s.skills);
            let ligne = index
                .checked_sub(1)
                .and_then(|i| visibles.get(i))
                .and_then(|&reel| s.skills.get(reel))
                .unwrap_or(&vide);
            let valeurs: Vec<LuaValue> = vec![
                lua.create_string(&ligne.name)?.into_lua(lua)?,
                ligne.is_header.into_lua(lua)?,
                ligne.is_expanded.into_lua(lua)?,
                ligne.rank.into_lua(lua)?,
                0u32.into_lua(lua)?,
                ligne.modifier.into_lua(lua)?,
                ligne.max_rank.into_lua(lua)?,
                false.into_lua(lua)?,
                // TSK-627 : `nil`, pas zero, et c'est toute l'affaire du
                // « Learn <competence> ». `SkillFrame_SetStatusBar` branche
                // dans cet ordre :
                //
                //     if ( stepCost ) then        -- competence a acheter
                //         statusBarName:SetFormattedText(LEARN_SKILL_TEMPLATE, skillName)
                //     elseif ( rankCost or numTempPoints > 0 ) then
                //     else                        -- competence ordinaire
                //
                // Zero est *vrai* en Lua : la premiere branche gagnait
                // toujours, et chaque ligne de l'onglet s'intitulait « Learn
                // Dagues », rang efface, comme si rien n'etait connu. WoWee a
                // rencontre exactement ce defaut
                // (`lua_quest_api.cpp:lua_GetSkillLineInfo`).
                //
                // Aucun cout d'achat n'est suivi ici, et `nil` est la maniere
                // dont le client dit « pas de cout ».
                LuaValue::Nil, // 9 : coutDApprentissage
                LuaValue::Nil, // 10 : coutDeRang
                // Le niveau minimal est lu tel quel (`UnitLevel("player") <
                // minLevel`) : un `nil` ici comparerait un nombre a rien et
                // perdrait le rafraichissement.
                0u32.into_lua(lua)?,
                0u32.into_lua(lua)?,
                lua.create_string("")?.into_lua(lua)?,
            ];
            Ok(LuaMultiValue::from_vec(valeurs))
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetSelectedSkill",
        lua.create_function(move |_, ()| {
            // Le client selectionne toujours une ligne reelle des qu'il en
            // existe une : zero ne vaut que pour une liste vide (avant
            // connexion). Sans ce recadrage, la selection par defaut designait
            // une ligne inexistante alors que la liste etait pleine.
            let s = st.read();
            let visibles = lignes_visibles(&s.skills);
            let selection = s.selected_skill as usize;
            Ok(if selection >= 1 && selection <= visibles.len() {
                selection as u32
            } else if visibles.is_empty() {
                0
            } else {
                visibles
                    .iter()
                    .position(|&reel| !s.skills[reel].is_header)
                    .map_or(0, |i| i as u32 + 1)
            })
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "SetSelectedSkill",
        lua.create_function(move |_, index: u32| {
            st.write().selected_skill = index;
            Ok(())
        })?,
    )?;

    let st = state.clone();
    let disp = dispatcher.clone();
    globals.set(
        "ExpandSkillHeader",
        lua.create_function(move |lua, index: usize| {
            deplier_competences(&st, index, true);
            diffuser_evenement(lua, &disp, "SKILL_LINES_CHANGED");
            Ok(())
        })?,
    )?;

    let st = state.clone();
    let disp = dispatcher.clone();
    globals.set(
        "CollapseSkillHeader",
        lua.create_function(move |lua, index: usize| {
            deplier_competences(&st, index, false);
            diffuser_evenement(lua, &disp, "SKILL_LINES_CHANGED");
            Ok(())
        })?,
    )?;

    // Le total des points de competence gagnes au niveau courant. Rien ne
    // l'alimente encore ; `SkillFrame` ne s'en sert que pour decider s'il doit
    // se rafraichir.
    globals.set(
        "GetAdjustedSkillPoints",
        lua.create_function(|_, ()| Ok(0u32))?,
    )?;

    // UnitCharacterPoints(unit) -> pointsDeTalent, pointsDeCompetence
    //
    // `SkillFrame_Update` l'appelle a chaque rafraichissement. Rien n'alimente
    // encore les points de talent : zero est la reponse exacte pour « aucun
    // point a depenser », et laisse la mise a jour aller a son terme.
    globals.set(
        "UnitCharacterPoints",
        lua.create_function(|_, _unit: String| Ok((0u32, 0u32)))?,
    )?;

    // -- Compagnons (montures et mascottes) ----------------------------------
    //
    // `PetPaperDollFrame_OnLoad` parcourt les compagnons des son montage.
    // Rien ne les alimente encore : zero compagnon est la reponse exacte, et
    // l'onglet s'affiche vide au lieu d'interrompre le montage de la fiche.

    globals.set(
        "GetNumCompanions",
        lua.create_function(|_, _type_compagnon: String| Ok(0u32))?,
    )?;

    globals.set(
        "GetCompanionInfo",
        lua.create_function(|_, (_type_compagnon, _index): (String, u32)| {
            Ok(LuaMultiValue::new())
        })?,
    )?;

    // TSK-807 : le familier du serveur. Boutons bruts `id | type << 24` (AzerothCore
    // `MAKE_UNIT_ACTION_BUTTON`) : 0x07 commande, 0x06 posture, 0xC1/0x81 sort a lancement
    // automatique actif/inactif, 0x01 sort passif.
    let st = state.clone();
    globals.set(
        "HasPetUI",
        lua.create_function(move |_, ()| {
            let s = st.read();
            let a_un_familier = s.pet.as_ref().is_some_and(|u| u.exists);
            // Second retour : familier de chasseur (classe 3), le seul qui se met en ecurie.
            Ok((a_un_familier, a_un_familier && s.player.class_id == 3))
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "PetHasActionBar",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok(s.pet_barre && s.pet.as_ref().is_some_and(|u| u.exists))
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetPetActionInfo",
        lua.create_function(move |lua, i: u32| {
            let s = st.read();
            let b = match i.checked_sub(1).and_then(|k| s.pet_boutons.get(k as usize)) {
                Some(&b) if b != 0 => b,
                _ => return Ok(LuaMultiValue::new()),
            };
            let (id, tipo) = ((b & 0x00FF_FFFF), (b >> 24) as u8);
            let jeton = |nom: &str, texture: &str, actif: bool| -> LuaResult<LuaMultiValue> {
                Ok(LuaMultiValue::from_vec(vec![
                    LuaValue::String(lua.create_string(nom)?), LuaValue::Nil, LuaValue::String(lua.create_string(texture)?),
                    LuaValue::Boolean(true), LuaValue::Boolean(actif), LuaValue::Boolean(false), LuaValue::Boolean(false),
                ]))
            };
            match tipo {
                0x07 => match id {
                    0 => jeton("PET_ACTION_WAIT", "PET_WAIT_TEXTURE", s.pet_commande == 0),
                    1 => jeton("PET_ACTION_FOLLOW", "PET_FOLLOW_TEXTURE", s.pet_commande == 1),
                    2 => jeton("PET_ACTION_ATTACK", "PET_ATTACK_TEXTURE", s.pet_commande == 2),
                    _ => jeton("PET_ACTION_DISMISS", "PET_DISMISS_TEXTURE", false),
                },
                0x06 => match id {
                    0 => jeton("PET_MODE_PASSIVE", "PET_PASSIVE_TEXTURE", s.pet_posture == 0),
                    1 => jeton("PET_MODE_DEFENSIVE", "PET_DEFENSIVE_TEXTURE", s.pet_posture == 1),
                    _ => jeton("PET_MODE_AGGRESSIVE", "PET_AGGRESSIVE_TEXTURE", s.pet_posture == 2),
                },
                _ if id == 0 => Ok(LuaMultiValue::new()),
                _ => {
                    let (nom, rang, icone) = match s.spells_by_id.get(&id) {
                        Some(sp) => (sp.name.clone(), sp.rank.clone(), sp.icon.clone()),
                        None => (format!("Spell {id}"), String::new(), "Interface\\Icons\\INV_Misc_QuestionMark".to_string()),
                    };
                    Ok(LuaMultiValue::from_vec(vec![
                        LuaValue::String(lua.create_string(&nom)?), LuaValue::String(lua.create_string(&rang)?), LuaValue::String(lua.create_string(&icone)?),
                        LuaValue::Boolean(false), LuaValue::Boolean(false),
                        LuaValue::Boolean(tipo == 0xC1 || tipo == 0x81), LuaValue::Boolean(tipo == 0xC1),
                    ]))
                }
            }
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "IsPetAttackAction",
        lua.create_function(move |_, i: u32| {
            let s = st.read();
            Ok(i.checked_sub(1).and_then(|k| s.pet_boutons.get(k as usize)).is_some_and(|&b| b == 0x0700_0002))
        })?,
    )?;

    let st = state.clone();
    globals.set("GetPetActionCooldown", lua.create_function(move |_, i: u32| {
        let s = st.read();
        let sort = i.checked_sub(1).and_then(|k| s.pet_boutons.get(k as usize)).map_or(0, |b| b & 0x00FF_FFFF);
        Ok(match s.pet_recharges.get(&sort) {
            Some(&(debut, duree)) if debut + duree > s.current_time as f64 => (debut, duree, 1),
            _ => (0.0f64, 0.0f64, 1),
        })
    })?)?;
    globals.set("GetPetActionSlotUsable", lua.create_function(|_, _i: u32| Ok(true))?)?;
    globals.set("GetPetActionsUsable", lua.create_function(|_, ()| Ok(true))?)?;

    // Ordres : l'hote les envoie en `CMSG_PET_ACTION` (cible courante pour l'attaque et les sorts).
    for (nom, bouton) in [
        ("PetAttack", 0x0700_0002u32), ("PetFollow", 0x0700_0001), ("PetWait", 0x0700_0000), ("PetDismiss", 0x0700_0003),
        ("PetPassiveMode", 0x0600_0000), ("PetDefensiveMode", 0x0600_0001), ("PetAggressiveMode", 0x0600_0002),
    ] {
        let st = state.clone();
        globals.set(nom, lua.create_function(move |_, _: LuaMultiValue| {
            let mut s = st.write();
            // Pour un familier de chasseur, la commande 3 du serveur est `COMMAND_ABANDON` : il le SUPPRIME
            // (`PET_SAVE_AS_DELETED`). Le client d'origine le renvoie par le sort « Dismiss Pet » (2641) ;
            // `PetAbandon()` reste le seul geste qui abandonne.
            if bouton == 0x0700_0003 && s.player.class_id == 3 {
                s.pending_casts.push((SORT_RENVOYER_LE_FAMILIER, Some("player".to_string())));
                return Ok(());
            }
            s.ordonner_au_familier(bouton);
            Ok(())
        })?)?;
    }
    // TSK-997 : `PickupPetAction(i)` prend la case en main, un second appel sur une autre case les
    // echange (localement puis `CMSG_PET_SET_ACTION` avec les deux paires) ; `PetStopAttack()`.
    let st = state.clone();
    globals.set("PickupPetAction", lua.create_function(move |_, i: u32| {
        let mut s = st.write();
        let Some(k) = i.checked_sub(1).map(|k| k as usize).filter(|k| *k < 10) else { return Ok(()) };
        // Un sort pris au grimoire (`PickupSpell`, livre du familier ou du joueur) se pose sur la case ;
        // ce qu'elle contenait passe en main. Le serveur refuse un sort que le familier ne connait pas.
        if let Some(sort) = s.cursor_action.as_ref().filter(|a| a.action_type == "spell").map(|a| a.id) {
            s.cursor_action = None;
            let bouton = (sort & 0x00FF_FFFF) | (0xC1u32 << 24);
            let ancien = s.pet_boutons[k];
            s.pet_boutons[k] = bouton;
            s.pending_pet_set_actions.push((k as u32, bouton));
            s.pet_action_en_main = (ancien != 0).then_some((k, ancien));
            return Ok(());
        }
        match s.pet_action_en_main.take() {
            None => {
                if s.pet_boutons[k] != 0 {
                    s.pet_action_en_main = Some((k, s.pet_boutons[k]));
                }
            }
            Some((de, bouton)) if de != k => {
                let autre = s.pet_boutons[k];
                s.pet_boutons[k] = bouton;
                s.pet_boutons[de] = autre;
                s.pending_pet_set_actions.push((k as u32, bouton));
                s.pending_pet_set_actions.push((de as u32, autre));
            }
            Some(_) => {}
        }
        Ok(())
    })?)?;
    let st = state.clone();
    globals.set("GetCursorPetAction", lua.create_function(move |_, ()| Ok(st.read().pet_action_en_main.map(|(k, _)| k as u32 + 1)))?)?;
    let st = state.clone();
    globals.set("PetStopAttack", lua.create_function(move |_, ()| {
        st.write().pet_stop_attack = true;
        Ok(())
    })?)?;
    // Le serveur ne confirme pas : l'etat (0xC1 actif / 0x81 inactif) est tenu localement a l'envoi.
    let st = state.clone();
    globals.set(
        "TogglePetAutocast",
        lua.create_function(move |_, i: u32| {
            let mut s = st.write();
            if let Some(k) = i.checked_sub(1).map(|k| k as usize).filter(|&k| k < 10) {
                let b = s.pet_boutons[k];
                if matches!((b >> 24) as u8, 0xC1 | 0x81) {
                    let actif = (b >> 24) as u8 == 0x81;
                    s.pet_boutons[k] = (b & 0x00FF_FFFF) | ((if actif { 0xC1u32 } else { 0x81 }) << 24);
                    s.pending_pet_autocast.push((b & 0x00FF_FFFF, actif));
                }
            }
            Ok(())
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "CastPetAction",
        lua.create_function(move |_, (i, _cible): (u32, Option<String>)| {
            let mut s = st.write();
            if let Some(&b) = i.checked_sub(1).and_then(|k| s.pet_boutons.get(k as usize)) {
                if b != 0 {
                    s.ordonner_au_familier(b);
                }
            }
            Ok(())
        })?,
    )?;

    // -- Reputations ---------------------------------------------------------
    //
    // TSK-628 : comme l'onglet des competences, le FrameXML compte ici en
    // lignes *affichees*. Replier une en-tete retire ses lignes de la liste :
    // tout indice recu d'en haut passe donc par `lignes_visibles_factions`
    // avant de designer une entree de `factions`.

    let st = state.clone();
    globals.set(
        "GetNumFactions",
        lua.create_function(move |_, ()| {
            Ok(lignes_visibles_factions(&st.read().factions).len() as u32)
        })?,
    )?;

    // GetFactionInfo(index) -> nom, description, rang, barMin, barMax, barValeur,
    // enGuerre, peutBasculerGuerre, estEnTete, estRepliee, aUneReputation,
    // estSuivie, estEnfant
    //
    // Les treize valeurs dans cet ordre : `ReputationFrame_Update` les recoit
    // en bloc, et n'en rendre que onze faisait lire `isWatched` sur `hasRep` --
    // chaque ligne se dessinait alors comme suivie ou non au hasard de sa barre.
    let st = state.clone();
    globals.set(
        "GetFactionInfo",
        lua.create_function(move |lua, index: usize| {
            let s = st.read();
            let Some(f) = ligne_faction(&s, index) else {
                return Ok(LuaMultiValue::new());
            };
            let valeurs: Vec<LuaValue> = vec![
                lua.create_string(&f.name)?.into_lua(lua)?,
                lua.create_string(&f.description)?.into_lua(lua)?,
                f.standing_id.into_lua(lua)?,
                f.bar_min.into_lua(lua)?,
                f.bar_max.into_lua(lua)?,
                f.bar_value.into_lua(lua)?,
                f.at_war.into_lua(lua)?,
                f.can_toggle_at_war.into_lua(lua)?,
                f.is_header.into_lua(lua)?,
                f.is_collapsed.into_lua(lua)?,
                f.has_rep.into_lua(lua)?,
                f.is_watched.into_lua(lua)?,
                f.is_child.into_lua(lua)?,
            ];
            Ok(LuaMultiValue::from_vec(valeurs))
        })?,
    )?;

    // TSK-1356 : une faction par son identifiant, repliee ou non (nom, description, rang, seuils, valeur) ; sert
    // `C_Reputation.GetGuildFactionData` en Cata (faction de guilde 1168).
    let st = state.clone();
    globals.set(
        "__faction_par_id",
        lua.create_function(move |lua, id: u32| {
            let s = st.read();
            let Some(f) = s.factions.iter().find(|f| f.faction_id == id && !f.is_header) else { return Ok(LuaMultiValue::new()) };
            (f.name.clone(), f.description.clone(), f.standing_id, f.bar_min, f.bar_max, f.bar_value).into_lua_multi(lua)
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetSelectedFaction",
        lua.create_function(move |_, ()| Ok(st.read().selected_faction))?,
    )?;

    let st = state.clone();
    globals.set(
        "SetSelectedFaction",
        lua.create_function(move |_, index: u32| {
            st.write().selected_faction = index;
            Ok(())
        })?,
    )?;

    // GetWatchedFactionInfo() -> nom, rang, barMin, barMax, barValeur
    let st = state.clone();
    globals.set(
        "GetWatchedFactionInfo",
        lua.create_function(move |lua, ()| {
            let s = st.read();
            let Some(f) = s.factions.iter().find(|f| f.is_watched) else {
                return Ok(LuaMultiValue::new());
            };
            let valeurs: Vec<LuaValue> = vec![
                lua.create_string(&f.name)?.into_lua(lua)?,
                f.standing_id.into_lua(lua)?,
                f.bar_min.into_lua(lua)?,
                f.bar_max.into_lua(lua)?,
                f.bar_value.into_lua(lua)?,
            ];
            Ok(LuaMultiValue::from_vec(valeurs))
        })?,
    )?;

    let st = state.clone();
    let disp = dispatcher.clone();
    globals.set(
        "ExpandFactionHeader",
        lua.create_function(move |lua, index: usize| {
            plier_faction(&st, index, false);
            diffuser_evenement(lua, &disp, "UPDATE_FACTION");
            Ok(())
        })?,
    )?;

    let st = state.clone();
    let disp = dispatcher.clone();
    globals.set(
        "CollapseFactionHeader",
        lua.create_function(move |lua, index: usize| {
            plier_faction(&st, index, true);
            diffuser_evenement(lua, &disp, "UPDATE_FACTION");
            Ok(())
        })?,
    )?;

    // Basculer la guerre, la mise en sommeil ou la faction suivie ne change pas
    // que l'affichage : ces trois etats appartiennent au serveur. L'API les
    // applique tout de suite pour que la case coche a l'instant du clic, et
    // depose la demande ; le moteur la vide en paquet (`FactionRequest`). Sans
    // ce depart, la prochaine connexion dementirait l'ecran.
    let st = state.clone();
    let disp = dispatcher.clone();
    globals.set(
        "FactionToggleAtWar",
        lua.create_function(move |lua, index: usize| {
            {
                let mut s = st.write();
                let Some(reel) = index_reel_faction(&s, index) else { return Ok(()) };
                if !s.factions[reel].can_toggle_at_war {
                    return Ok(());
                }
                let at_war = !s.factions[reel].at_war;
                s.factions[reel].at_war = at_war;
                let rep_list_id = s.factions[reel].rep_list_id;
                s.pending_faction_requests
                    .push(FactionRequest::AtWar { rep_list_id, at_war });
            }
            diffuser_evenement(lua, &disp, "UPDATE_FACTION");
            Ok(())
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "IsFactionInactive",
        lua.create_function(move |_, index: usize| {
            let s = st.read();
            Ok(ligne_faction(&s, index).is_some_and(|f| f.is_inactive))
        })?,
    )?;

    let st = state.clone();
    let disp = dispatcher.clone();
    globals.set(
        "SetFactionInactive",
        lua.create_function(move |lua, index: usize| {
            mettre_en_sommeil(&st, index, true);
            diffuser_evenement(lua, &disp, "UPDATE_FACTION");
            Ok(())
        })?,
    )?;

    let st = state.clone();
    let disp = dispatcher.clone();
    globals.set(
        "SetFactionActive",
        lua.create_function(move |lua, index: usize| {
            mettre_en_sommeil(&st, index, false);
            diffuser_evenement(lua, &disp, "UPDATE_FACTION");
            Ok(())
        })?,
    )?;

    // SetWatchedFactionIndex(index) : 0 retire la barre de reputation de la
    // barre d'experience, et part au serveur en `-1`.
    let st = state.clone();
    let disp = dispatcher.clone();
    globals.set(
        "SetWatchedFactionIndex",
        lua.create_function(move |lua, index: usize| {
            {
                let mut s = st.write();
                let suivie = index_reel_faction(&s, index);
                for (i, f) in s.factions.iter_mut().enumerate() {
                    f.is_watched = Some(i) == suivie;
                }
                let rep_list_id = suivie
                    .map(|i| s.factions[i].rep_list_id)
                    .filter(|&id| id != u32::MAX);
                s.pending_faction_requests
                    .push(FactionRequest::Watched(rep_list_id));
            }
            diffuser_evenement(lua, &disp, "UPDATE_FACTION");
            Ok(())
        })?,
    )?;

    // L'extension du compte decide des factions affichables par
    // `ReputationFrame_OnLoad`. Ce client parle a un serveur 3.3.5a, donc
    // Wrath of the Lich King (2).
    globals.set(
        "GetAccountExpansionLevel",
        lua.create_function(|_, ()| Ok(2u32))?,
    )?;

    // -- Monnaies (TSK-629 / Blizzard_TokenUI) -------------------------------
    //
    // Comme les competences et les reputations, le FrameXML compte ici en
    // lignes *affichees*. Replier une en-tete retire ses devises de la liste.

    let st = state.clone();
    globals.set(
        "GetCurrencyListSize",
        lua.create_function(move |_, ()| {
            Ok(lignes_visibles_currencies(&st.read().currencies).len() as u32)
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetCurrencyListInfo",
        lua.create_function(move |lua, index: usize| {
            let s = st.read();
            let Some(c) = ligne_currency(&s, index) else {
                return Ok(LuaMultiValue::new());
            };
            let valeurs: Vec<LuaValue> = vec![
                lua.create_string(&c.name)?.into_lua(lua)?,
                c.is_header.into_lua(lua)?,
                c.is_expanded.into_lua(lua)?,
                c.is_unused.into_lua(lua)?,
                c.is_watched.into_lua(lua)?,
                c.count.into_lua(lua)?,
                c.extra_currency_type.into_lua(lua)?,
                lua.create_string(&c.icon)?.into_lua(lua)?,
                c.item_id.into_lua(lua)?,
            ];
            Ok(LuaMultiValue::from_vec(valeurs))
        })?,
    )?;

    let st = state.clone();
    let disp = dispatcher.clone();
    globals.set(
        "ExpandCurrencyList",
        lua.create_function(move |lua, (index, expand): (usize, Option<u32>)| {
            deplier_currencies(&st, index, expand.unwrap_or(1) != 0);
            diffuser_evenement(lua, &disp, "CURRENCY_DISPLAY_UPDATE");
            Ok(())
        })?,
    )?;

    let st = state.clone();
    let disp = dispatcher.clone();
    globals.set(
        "CollapseCurrencyHeader",
        lua.create_function(move |lua, index: usize| {
            deplier_currencies(&st, index, false);
            diffuser_evenement(lua, &disp, "CURRENCY_DISPLAY_UPDATE");
            Ok(())
        })?,
    )?;

    let st = state.clone();
    let disp = dispatcher.clone();
    globals.set(
        "SetCurrencyBackpack",
        lua.create_function(move |lua, (index, watched): (usize, u32)| {
            {
                let mut s = st.write();
                if let Some(reel) = index_reel_currency(&s, index) {
                    s.currencies[reel].is_watched = watched != 0;
                }
            }
            diffuser_evenement(lua, &disp, "CURRENCY_DISPLAY_UPDATE");
            Ok(())
        })?,
    )?;

    let st = state.clone();
    let disp = dispatcher.clone();
    globals.set(
        "SetCurrencyUnused",
        lua.create_function(move |lua, (index, unused): (usize, u32)| {
            {
                let mut s = st.write();
                if let Some(reel) = index_reel_currency(&s, index) {
                    s.currencies[reel].is_unused = unused != 0;
                }
            }
            diffuser_evenement(lua, &disp, "CURRENCY_DISPLAY_UPDATE");
            Ok(())
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetBackpackCurrencyInfo",
        lua.create_function(move |lua, index: usize| {
            let s = st.read();
            let suivies: Vec<&crate::state::CurrencyData> = s
                .currencies
                .iter()
                .filter(|c| !c.is_header && c.is_watched)
                .collect();
            let Some(c) = index.checked_sub(1).and_then(|i| suivies.get(i).copied()) else {
                return Ok(LuaMultiValue::new());
            };
            let valeurs: Vec<LuaValue> = vec![
                lua.create_string(&c.name)?.into_lua(lua)?,
                c.count.into_lua(lua)?,
                c.extra_currency_type.into_lua(lua)?,
                lua.create_string(&c.icon)?.into_lua(lua)?,
                c.item_id.into_lua(lua)?,
            ];
            Ok(LuaMultiValue::from_vec(valeurs))
        })?,
    )?;

    Ok(())
}

/// Deplie ou replie l'en-tete d'indice `index` (1-based) et ce qui la suit,
/// comme le fait le serveur : les lignes d'une section suivent son etat.
fn deplier_competences(state: &Arc<RwLock<LuaGameState>>, index: usize, deployee: bool) {
    let mut s = state.write();
    let Some(i) = index.checked_sub(1) else { return };
    // Le FrameXML compte en lignes **affichees** : replier la premiere en-tete
    // decale tout ce qui suit, et l'indice recu ensuite ne designe plus la
    // meme ligne de la liste complete.
    let Some(&reel) = lignes_visibles(&s.skills).get(i) else { return };
    if !s.skills[reel].is_header {
        return;
    }
    s.skills[reel].is_expanded = deployee;
}

/// Previent les cadres abonnes qu'une liste de l'ecran de personnage a change.
///
/// TSK-627 : dans le client, replier une categorie envoie une requete au
/// serveur, qui repond par `SKILL_LINES_CHANGED` ; c'est cet evenement, et lui
/// seul, qui redessine la liste. Ici l'etat change en memoire : sans cette
/// diffusion, le clic sur une en-tete changeait la liste sans que l'ecran ne
/// bouge jusqu'au prochain rafraichissement venu d'ailleurs. On appelle
/// l'evenement plutot que `SkillFrame_UpdateSkills` directement, pour ne pas
/// coder en dur dans l'API le nom d'un cadre du FrameXML.
///
/// Chaque `OnEvent` est independant dans le client : une erreur chez un abonne
/// ne prive pas les autres de l'evenement.
fn diffuser_evenement(lua: &Lua, dispatcher: &Arc<RwLock<EventDispatcher>>, evenement: &str) {
    let abonnes = dispatcher.read().get_subscribers(evenement);
    for nom in abonnes {
        let Ok(cadre) = lua.globals().get::<LuaTable>(nom.as_str()) else { continue };
        let Ok(scripts) = cadre.get::<LuaTable>("__scripts") else { continue };
        let Ok(on_event) = scripts.get::<LuaFunction>("OnEvent") else { continue };
        let _ = on_event.call::<()>((cadre.clone(), evenement));
    }
}

/// Indices, dans la liste complete, des lignes que l'onglet doit afficher.
///
/// TSK-627 : `CollapseSkillHeader` ne posait qu'un drapeau, et
/// `GetNumSkillLines` rendait toujours le total. Replier une categorie
/// changeait donc l'icone de l'en-tete (`UI-PlusButton-Up`) sans retirer une
/// seule ligne — le pliage n'existait qu'en apparence. Une en-tete reste
/// toujours visible ; une ligne ordinaire ne l'est que si l'en-tete qui la
/// precede est deployee.
fn lignes_visibles(skills: &[crate::state::SkillLineData]) -> Vec<usize> {
    let mut visibles = Vec::with_capacity(skills.len());
    let mut section_deployee = true;
    for (i, ligne) in skills.iter().enumerate() {
        if ligne.is_header {
            section_deployee = ligne.is_expanded;
            visibles.push(i);
        } else if section_deployee {
            visibles.push(i);
        }
    }
    visibles
}

/// Indices, dans la liste complete, des lignes de reputation affichees.
///
/// Une en-tete repliee cache tout ce qui descend d'elle, quelle que soit la
/// profondeur : l'arbre des factions a plus de deux etages (« Classique » porte
/// « Alliance », qui porte Hurlevent), et ne cacher que ses enfants directs
/// laissait les petits-enfants a l'ecran, sans leur titre.
fn lignes_visibles_factions(factions: &[crate::state::FactionData]) -> Vec<usize> {
    let mut visibles = Vec::with_capacity(factions.len());
    // Profondeur de l'en-tete repliee la plus haute qui nous cache encore.
    let mut cachees_sous: Option<u8> = None;
    for (i, ligne) in factions.iter().enumerate() {
        if cachees_sous.is_some_and(|profondeur| ligne.depth > profondeur) {
            continue;
        }
        cachees_sous = None;
        visibles.push(i);
        if ligne.is_header && ligne.is_collapsed {
            cachees_sous = Some(ligne.depth);
        }
    }
    visibles
}

/// L'indice reel de la `index`-ieme ligne affichee (1-based cote FrameXML).
fn index_reel_faction(state: &LuaGameState, index: usize) -> Option<usize> {
    let i = index.checked_sub(1)?;
    lignes_visibles_factions(&state.factions).get(i).copied()
}

fn ligne_faction(state: &LuaGameState, index: usize) -> Option<&crate::state::FactionData> {
    index_reel_faction(state, index).map(|reel| &state.factions[reel])
}

/// Replie ou deplie l'en-tete d'indice `index` (1-based, en lignes affichees).
fn plier_faction(state: &Arc<RwLock<LuaGameState>>, index: usize, repliee: bool) {
    let mut s = state.write();
    let Some(reel) = index_reel_faction(&s, index) else { return };
    if !s.factions[reel].is_header {
        return;
    }
    s.factions[reel].is_collapsed = repliee;
}

/// Met une faction en sommeil ou l'en sort, et previent le serveur.
///
/// Une faction en sommeil quitte la liste suivie par la barre d'experience ;
/// c'est le serveur qui tient ce drapeau d'une connexion a l'autre.
fn mettre_en_sommeil(state: &Arc<RwLock<LuaGameState>>, index: usize, inactive: bool) {
    let mut s = state.write();
    let Some(reel) = index_reel_faction(&s, index) else { return };
    if !s.factions[reel].has_rep {
        return;
    }
    s.factions[reel].is_inactive = inactive;
    let rep_list_id = s.factions[reel].rep_list_id;
    s.pending_faction_requests
        .push(FactionRequest::Inactive { rep_list_id, inactive });
}

/// Indices, dans la liste complete, des lignes de monnaies affichees.
fn lignes_visibles_currencies(currencies: &[crate::state::CurrencyData]) -> Vec<usize> {
    let mut visibles = Vec::with_capacity(currencies.len());
    let mut section_deployee = true;
    for (i, ligne) in currencies.iter().enumerate() {
        if ligne.is_header {
            section_deployee = ligne.is_expanded;
            visibles.push(i);
        } else if section_deployee {
            visibles.push(i);
        }
    }
    visibles
}

fn index_reel_currency(state: &LuaGameState, index: usize) -> Option<usize> {
    let i = index.checked_sub(1)?;
    lignes_visibles_currencies(&state.currencies).get(i).copied()
}

fn ligne_currency(state: &LuaGameState, index: usize) -> Option<&crate::state::CurrencyData> {
    index_reel_currency(state, index).map(|reel| &state.currencies[reel])
}

fn deplier_currencies(state: &Arc<RwLock<LuaGameState>>, index: usize, deployee: bool) {
    let mut s = state.write();
    let Some(reel) = index_reel_currency(&s, index) else { return };
    if !s.currencies[reel].is_header {
        return;
    }
    s.currencies[reel].is_expanded = deployee;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TSK-997 : `PickupPetAction` echange deux cases (localement et par deux paires a envoyer), `PetStopAttack` pose l'arret.
    #[test]
    fn la_barre_du_familier_s_echange_par_prise_en_main() {
        let lua = Lua::new();
        let state = Arc::new(RwLock::new(LuaGameState::default()));
        register(&lua, state.clone(), Arc::new(RwLock::new(crate::events::EventDispatcher::new()))).unwrap();
        state.write().pet_boutons[0] = 0x0700_0002;
        state.write().pet_boutons[3] = 0xC100_0C26;
        lua.load("PickupPetAction(4); PickupPetAction(5)").exec().unwrap();
        let s = state.read();
        assert_eq!((s.pet_boutons[3], s.pet_boutons[4]), (0, 0xC100_0C26));
        assert_eq!(s.pending_pet_set_actions, vec![(4, 0xC100_0C26), (3, 0)]);
        assert!(s.pet_action_en_main.is_none());
        drop(s);
        lua.load("PickupPetAction(7)").exec().unwrap();
        assert!(state.read().pet_action_en_main.is_none(), "une case vide ne se prend pas");
        lua.load("PetStopAttack()").exec().unwrap();
        assert!(state.read().pet_stop_attack);
        // TSK-997 suite : un sort pris au curseur se pose sur une case, l'ancien contenu passe en main.
        state.write().pending_pet_set_actions.clear();
        state.write().cursor_action = Some(crate::state::ActionSlotData { action_type: "spell".into(), id: 17253, ..Default::default() });
        lua.load("PickupPetAction(1)").exec().unwrap();
        let s = state.read();
        assert_eq!(s.pet_boutons[0], 17253 | (0xC1 << 24));
        assert_eq!(s.pending_pet_set_actions, vec![(0, 17253 | (0xC1 << 24))]);
        assert_eq!(s.pet_action_en_main, Some((0, 0x0700_0002)));
        assert!(s.cursor_action.is_none());
    }

    /// TSK-837 : `PetDismiss` d'un chasseur lance « Dismiss Pet » au lieu d'envoyer `COMMAND_ABANDON`, qui supprimerait le
    /// familier ; pour une autre classe, la commande reste celle du serveur.
    #[test]
    fn renvoyer_le_familier_d_un_chasseur_ne_l_abandonne_pas() {
        let lua = Lua::new();
        let state = Arc::new(RwLock::new(LuaGameState::default()));
        register(&lua, state.clone(), Arc::new(RwLock::new(crate::events::EventDispatcher::new()))).unwrap();
        state.write().player.class_id = 3;
        lua.load("PetDismiss()").exec().unwrap();
        assert_eq!(state.read().pending_casts, vec![(2641, Some("player".to_string()))]);
        assert!(state.read().pending_pet_actions.is_empty());
        state.write().pending_casts.clear();
        state.write().player.class_id = 9;
        lua.load("PetDismiss()").exec().unwrap();
        assert!(state.read().pending_casts.is_empty());
        assert_eq!(state.read().pending_pet_actions.len(), 1);
    }
}
