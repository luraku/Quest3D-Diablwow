//! TSK-645 -- API des talents (`Blizzard_TalentUI`, `TalentFrameBase`).
//!
//! Le FrameXML ne connait les arbres que par ces fonctions : il demande le
//! nombre d'onglets, puis chaque talent par ses coordonnees, et dessine la
//! grille avec ce qu'on lui rend. Tout ce qu'elles lisent vient de
//! `LuaGameState::talent_tabs`, que l'hote remplit depuis `Talent.dbc` et les
//! rangs connus du serveur.
//!
//! Les arguments `inspect` et `isPet` de l'API d'origine sont acceptes et
//! ignores : on ne rend que les talents du joueur. Inspecter une cible et les
//! talents de familier demandent chacun leur propre source de donnees.

use std::sync::Arc;
use parking_lot::RwLock;
use mlua::prelude::*;
use crate::state::LuaGameState;

/// Index 1-based venant du Lua -> index de vecteur, avec le garde-fou qu'il
/// faut : le FrameXML boucle souvent au-dela du dernier element.
fn index(valeur: u32) -> Option<usize> {
    (valeur >= 1).then(|| valeur as usize - 1)
}

/// L'argument `isPet` d'une fonction de talents (sa position change d'une fonction a l'autre).
/// TSK-1362 : rangs du groupe demande (argument `talentGroup` a la position `pos`, 1-based) s'il n'est pas le groupe
/// actif ; `None` : groupe actif (rangs portes par les talents), inspection ou familier.
fn rangs_du_groupe_demande<'a>(s: &'a crate::state::LuaGameState, args: &LuaMultiValue, pos: usize) -> Option<&'a std::collections::HashMap<u32, u32>> {
    let groupe = args.get(pos).and_then(|v| v.as_u32()).filter(|&g| g >= 1)?;
    (groupe != s.active_talent_group).then(|| s.rangs_des_groupes.get(groupe as usize - 1)).flatten()
}

/// TSK-1362 : points depenses dans un arbre selon des rangs donnes.
fn points_de_l_arbre(arbre: &crate::state::TalentTabData, rangs: &std::collections::HashMap<u32, u32>) -> u32 {
    arbre.talents.iter().map(|t| rangs.get(&t.id).copied().unwrap_or(0)).sum()
}

fn est_familier(args: &LuaMultiValue, position: usize) -> bool {
    args.get(position).and_then(|v| v.as_boolean()).unwrap_or(false)
}

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let globals = lua.globals();

    // Remise a zero : la boite `CONFIRM_TALENT_WIPE` appelle `ConfirmTalentWipe` a l'acceptation et
    // `CheckTalentMasterDist` pour se fermer quand on s'eloigne du maitre.
    let st = state.clone();
    globals.set("ConfirmTalentWipe", lua.create_function(move |_, ()| {
        st.write().pending_talent_wipe_confirm = true;
        Ok(())
    })?)?;
    let st = state.clone();
    globals.set("CheckTalentMasterDist", lua.create_function(move |_, ()| Ok(st.read().talent_wipe_npc.is_some()))?)?;

    // --- Onglets d'arbres ---

    let st = state.clone();
    globals.set(
        "GetNumTalentTabs",
        lua.create_function(move |_, args: LuaMultiValue| {
            let is_inspect = args.front().and_then(|v| v.as_boolean()).unwrap_or(false);
            let s = st.read();
            if est_familier(&args, 1) {
                Ok(s.pet_talent_tabs.len() as u32)
            } else if is_inspect && !s.inspect.talent_tabs.is_empty() {
                Ok(s.inspect.talent_tabs.len() as u32)
            } else {
                Ok(s.talent_tabs.len() as u32)
            }
        })?,
    )?;

    // `name, iconTexture, pointsSpent, background, previewPointsSpent`
    //
    // TSK-645 : c'est bien cette liste-la que lit le client 3.3.5a
    // (`TalentFrameBase.lua` et `Blizzard_TalentUI.lua`, trois appels
    // identiques). La signature plus riche des versions ulterieures, avec
    // l'identifiant en tete, decalait tout : `pointsSpent` arrivait en chaine
    // de caracteres et l'ecran s'interrompait sur la premiere addition.
    let st = state.clone();
    globals.set(
        "GetTalentTabInfo",
        lua.create_function(move |lua, args: LuaMultiValue| {
            let onglet: u32 = args.front().and_then(|v| v.as_u32()).unwrap_or(0);
            let is_inspect = args.get(1).and_then(|v| v.as_boolean()).unwrap_or(false);
            let s = st.read();
            let tab_source = if est_familier(&args, 2) {
                &s.pet_talent_tabs
            } else if is_inspect && !s.inspect.talent_tabs.is_empty() {
                &s.inspect.talent_tabs
            } else {
                &s.talent_tabs
            };
            let Some(tab) = index(onglet).and_then(|i| tab_source.get(i)) else {
                // TSK-936 : avant l'arrivee des talents du serveur, les trois onglets existent
                // avec zero point (ElvUI compare `pointsSpent` a un nombre au chargement).
                if (1..=3).contains(&onglet) {
                    return ("", "", 0u32, "", 0u32, 0u32).into_lua_multi(lua);
                }
                return Ok(LuaMultiValue::new());
            };
            // TSK-1362 : specialisation inactive : ses propres points, sans apercu.
            if let Some(rangs) = (!is_inspect && !est_familier(&args, 2)).then(|| rangs_du_groupe_demande(&s, &args, 3)).flatten() {
                return (tab.name.clone(), tab.icon.clone(), points_de_l_arbre(tab, rangs), tab.background.clone(), 0u32).into_lua_multi(lua);
            }
            (
                tab.name.clone(),
                tab.icon.clone(),
                tab.points_spent(),
                tab.background.clone(),
                // TSK-792 : seulement les points ajoutes en apercu. Le FrameXML
                // additionne les deux (`pointsSpent + previewPointsSpent`) ;
                // rendre ici le total d'apercu doublait l'affichage
                // (« Arms Talents: 10 » pour 5 points).
                tab.preview_points_spent().saturating_sub(tab.points_spent()),
            )
                .into_lua_multi(lua)
        })?,
    )?;

    // --- Talents ---

    let st = state.clone();
    globals.set(
        "GetNumTalents",
        lua.create_function(move |_, args: LuaMultiValue| {
            let onglet: u32 = args.front().and_then(|v| v.as_u32()).unwrap_or(0);
            let is_inspect = args.get(1).and_then(|v| v.as_boolean()).unwrap_or(false);
            let s = st.read();
            let tab_source = if est_familier(&args, 2) {
                &s.pet_talent_tabs
            } else if is_inspect && !s.inspect.talent_tabs.is_empty() {
                &s.inspect.talent_tabs
            } else {
                &s.talent_tabs
            };
            Ok(index(onglet)
                .and_then(|i| tab_source.get(i))
                .map(|t| t.talents.len() as u32)
                .unwrap_or(0))
        })?,
    )?;

    // `name, icon, tier, column, currentRank, maxRank, isExceptional,
    //  meetsPrereq, previewRank, meetsPreviewPrereq`
    let st = state.clone();
    globals.set(
        "GetTalentInfo",
        lua.create_function(move |lua, args: LuaMultiValue| {
            let onglet: u32 = args.front().and_then(|v| v.as_u32()).unwrap_or(0);
            let rang: u32 = args.get(1).and_then(|v| v.as_u32()).unwrap_or(0);
            let is_inspect = args.get(2).and_then(|v| v.as_boolean()).unwrap_or(false);
            let s = st.read();
            let tab_source = if est_familier(&args, 3) {
                &s.pet_talent_tabs
            } else if is_inspect && !s.inspect.talent_tabs.is_empty() {
                &s.inspect.talent_tabs
            } else {
                &s.talent_tabs
            };
            let Some(talent) = index(onglet)
                .and_then(|i| tab_source.get(i))
                .and_then(|t| index(rang).and_then(|j| t.talents.get(j)))
            else {
                return Ok(LuaMultiValue::new());
            };
            let prerequis_tenus = talent.prereqs.iter().all(|&(_, _, tenu)| tenu);
            // TSK-1362 : specialisation inactive : le rang de ce groupe, sans apercu.
            if let Some(rangs) = (!is_inspect && !est_familier(&args, 3)).then(|| rangs_du_groupe_demande(&s, &args, 4)).flatten() {
                let r = rangs.get(&talent.id).copied().unwrap_or(0);
                return (talent.name.clone(), talent.icon.clone(), talent.tier, talent.column, r, talent.max_rank, talent.is_exceptional, prerequis_tenus, r, prerequis_tenus)
                    .into_lua_multi(lua);
            }
            (
                talent.name.clone(),
                talent.icon.clone(),
                talent.tier,
                talent.column,
                talent.current_rank,
                talent.max_rank,
                talent.is_exceptional,
                prerequis_tenus,
                talent.preview_rank,
                prerequis_tenus,
            )
                .into_lua_multi(lua)
        })?,
    )?;

    // `tier, column, isLearnable` pour chaque prerequis -- le FrameXML appelle
    // cette fonction en boucle pour tracer ses fleches de dependance.
    let st = state.clone();
    globals.set(
        "GetTalentPrereqs",
        lua.create_function(move |lua, args: LuaMultiValue| {
            let onglet: u32 = args.front().and_then(|v| v.as_u32()).unwrap_or(0);
            let rang: u32 = args.get(1).and_then(|v| v.as_u32()).unwrap_or(0);
            let is_inspect = args.get(2).and_then(|v| v.as_boolean()).unwrap_or(false);
            let s = st.read();
            let tab_source = if est_familier(&args, 3) {
                &s.pet_talent_tabs
            } else if is_inspect && !s.inspect.talent_tabs.is_empty() {
                &s.inspect.talent_tabs
            } else {
                &s.talent_tabs
            };
            let Some(talent) = index(onglet)
                .and_then(|i| tab_source.get(i))
                .and_then(|t| index(rang).and_then(|j| t.talents.get(j)))
            else {
                return Ok(LuaMultiValue::new());
            };
            // TSK-645 : le FrameXML lit ces valeurs **quatre par quatre**
            // (`TalentFrame_SetPrereqs` : `tier, column, isLearnable,
            // isPreviewLearnable`). Trois par trois, chaque prerequis decalait
            // le suivant et l'arbre tracait ses fleches n'importe ou.
            let mut valeurs = Vec::new();
            for &(tier, column, apprenable) in &talent.prereqs {
                valeurs.push(tier.into_lua(lua)?);
                valeurs.push(column.into_lua(lua)?);
                valeurs.push(apprenable.into_lua(lua)?);
                // L'apercu ne change pas les rangs deja appris : le prerequis
                // vaut pour les deux lectures tant que rien n'est valide.
                valeurs.push(apprenable.into_lua(lua)?);
            }
            Ok(LuaMultiValue::from_vec(valeurs))
        })?,
    )?;

    // Le lien de discussion d'un talent (`|Htalent:id:rang|h`), insere dans le
    // chat par un clic modifie. Le rang transporte est celui de l'apercu, comme
    // chez Blizzard.
    let st = state.clone();
    globals.set(
        "GetTalentLink",
        lua.create_function(move |_, args: LuaMultiValue| {
            let onglet: u32 = args.front().and_then(|v| v.as_u32()).unwrap_or(0);
            let rang: u32 = args.get(1).and_then(|v| v.as_u32()).unwrap_or(0);
            let is_inspect = args.get(2).and_then(|v| v.as_boolean()).unwrap_or(false);
            let s = st.read();
            let tab_source = if est_familier(&args, 3) {
                &s.pet_talent_tabs
            } else if is_inspect && !s.inspect.talent_tabs.is_empty() {
                &s.inspect.talent_tabs
            } else {
                &s.talent_tabs
            };
            let Some(talent) = index(onglet)
                .and_then(|i| tab_source.get(i))
                .and_then(|t| index(rang).and_then(|j| t.talents.get(j)))
            else {
                return Ok(None);
            };
            Ok(Some(format!(
                "|cff4e96f7|Htalent:{}:{}|h[{}]|h|r",
                talent.id,
                talent.preview_rank.saturating_sub(1),
                talent.name
            )))
        })?,
    )?;

    // --- Points ---

    let st = state.clone();
    globals.set(
        "GetUnspentTalentPoints",
        lua.create_function(move |_, args: LuaMultiValue| {
            let s = st.read();
            if est_familier(&args, 1) {
                return Ok(s.pet_unspent_talent_points);
            }
            // TSK-1362 : specialisation inactive : les points du personnage moins ceux qu'elle a depenses.
            let inspect = args.front().and_then(|v| v.as_boolean()).unwrap_or(false);
            if let Some(rangs) = (!inspect).then(|| rangs_du_groupe_demande(&s, &args, 2)).flatten() {
                let total = s.unspent_talent_points + s.talent_tabs.iter().map(|t| t.points_spent()).sum::<u32>();
                return Ok(total.saturating_sub(s.talent_tabs.iter().map(|t| points_de_l_arbre(t, rangs)).sum()));
            }
            Ok(s.unspent_talent_points)
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetGroupPreviewTalentPointsSpent",
        lua.create_function(move |_, args: LuaMultiValue| {
            let s = st.read();
            let arbres = if est_familier(&args, 0) { &s.pet_talent_tabs } else { &s.talent_tabs };
            Ok(arbres
                .iter()
                .map(|t| t.preview_points_spent().saturating_sub(t.points_spent()))
                .sum::<u32>())
        })?,
    )?;

    // Pose un point d'apercu. Le vrai client verifie ici la rangee, les
    // prerequis et les points restants ; on fait la meme chose, sinon l'ecran
    // laisserait depasser le rang maximum ou ouvrir une rangee fermee.
    let st = state.clone();
    globals.set(
        "AddPreviewTalentPoints",
        lua.create_function(move |_, args: LuaMultiValue| {
            let onglet: u32 = args.front().and_then(|v| v.as_u32()).unwrap_or(0);
            let rang: u32 = args.get(1).and_then(|v| v.as_u32()).unwrap_or(0);
            let points: i32 = args.get(2).and_then(|v| v.as_i32()).unwrap_or(1);
            let (Some(i), Some(j)) = (index(onglet), index(rang)) else {
                return Ok(false);
            };

            let pet = est_familier(&args, 3);
            let mut s = st.write();
            let s = &mut *s;
            let (arbres, libres) = if pet { (&mut s.pet_talent_tabs, &mut s.pet_unspent_talent_points) } else { (&mut s.talent_tabs, &mut s.unspent_talent_points) };
            let restants = *libres;
            let Some(tab) = arbres.get(i) else {
                return Ok(false);
            };
            let depenses = tab.preview_points_spent();
            let Some(talent) = tab.talents.get(j) else {
                return Ok(false);
            };

            let vise = talent.preview_rank as i32 + points;
            let plancher = talent.current_rank as i32;
            if vise < plancher || vise > talent.max_rank as i32 {
                return Ok(false);
            }
            if points > 0 {
                if points > restants as i32 {
                    return Ok(false);
                }
                // Une rangee ne s'ouvre qu'a `tier * 5` points dans l'arbre
                // (tier etant 1-based ici, d'ou le `- 1`).
                if depenses < (talent.tier.saturating_sub(1)) * if pet { 3 } else { 5 } {
                    return Ok(false);
                }
                if !talent.prereqs.iter().all(|&(_, _, tenu)| tenu) {
                    return Ok(false);
                }
            }

            arbres[i].talents[j].preview_rank = vise as u32;
            *libres = (restants as i32 - points).max(0) as u32;
            Ok(true)
        })?,
    )?;

    // Valide l'apercu : chaque talent gagne devient une demande au serveur. Le
    // rang reel ne bouge qu'au retour de celui-ci -- l'ecran ne doit pas
    // annoncer un talent appris que le serveur pourrait refuser.
    let st = state.clone();
    globals.set(
        "LearnPreviewTalents",
        lua.create_function(move |_, args: LuaMultiValue| {
            let pet = est_familier(&args, 0);
            let mut s = st.write();
            let mut demandes = Vec::new();
            for tab in if pet { &s.pet_talent_tabs } else { &s.talent_tabs } {
                for talent in &tab.talents {
                    if talent.preview_rank > talent.current_rank {
                        demandes.push((talent.id, talent.preview_rank));
                    }
                }
            }
            if pet {
                s.pending_learn_pet_talents.extend(demandes);
            } else {
                s.pending_learn_talents.extend(demandes);
            }
            Ok(())
        })?,
    )?;

    // Un clic direct sur un talent, sans passer par l'apercu.
    let st = state.clone();
    globals.set(
        "LearnTalent",
        lua.create_function(move |_, args: LuaMultiValue| {
            let onglet: u32 = args.front().and_then(|v| v.as_u32()).unwrap_or(0);
            let rang: u32 = args.get(1).and_then(|v| v.as_u32()).unwrap_or(0);
            let (Some(i), Some(j)) = (index(onglet), index(rang)) else {
                return Ok(());
            };
            let pet = est_familier(&args, 2);
            let mut s = st.write();
            let (arbres, libres) = if pet { (&s.pet_talent_tabs, s.pet_unspent_talent_points) } else { (&s.talent_tabs, s.unspent_talent_points) };
            let Some(talent) = arbres.get(i).and_then(|t| t.talents.get(j)) else {
                return Ok(());
            };
            if talent.current_rank >= talent.max_rank || libres == 0 {
                return Ok(());
            }
            let demande = (talent.id, talent.current_rank + 1);
            if pet {
                s.pending_learn_pet_talents.push(demande);
            } else {
                s.pending_learn_talents.push(demande);
            }
            Ok(())
        })?,
    )?;

    // Annule l'apercu : les rangs reviennent a ce que le serveur connait, et
    // les points reposes redeviennent disponibles.
    let st = state.clone();
    globals.set(
        "ResetGroupPreviewTalentPoints",
        lua.create_function(move |_, args: LuaMultiValue| {
            let pet = est_familier(&args, 0);
            let mut s = st.write();
            let s = &mut *s;
            let (arbres, libres) = if pet { (&mut s.pet_talent_tabs, &mut s.pet_unspent_talent_points) } else { (&mut s.talent_tabs, &mut s.unspent_talent_points) };
            let mut rendus = 0;
            for tab in arbres {
                for talent in &mut tab.talents {
                    rendus += talent.preview_rank.saturating_sub(talent.current_rank);
                    talent.preview_rank = talent.current_rank;
                }
            }
            *libres += rendus;
            Ok(())
        })?,
    )?;

    // --- Double specialisation ---

    let st = state.clone();
    globals.set(
        "GetNumTalentGroups",
        lua.create_function(move |_, args: LuaMultiValue| {
            let s = st.read();
            // Le familier n'a qu'un seul groupe, des qu'il a des arbres.
            Ok(if est_familier(&args, 1) { u32::from(!s.pet_talent_tabs.is_empty()) } else { s.num_talent_groups })
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetActiveTalentGroup",
        lua.create_function(move |_, args: LuaMultiValue| {
            let is_inspect = args.front().and_then(|v| v.as_boolean()).unwrap_or(false);
            if is_inspect || est_familier(&args, 1) {
                Ok(1u32)
            } else {
                Ok(st.read().active_talent_group)
            }
        })?,
    )?;

    // TSK-1347 : aides de l'interface 4.4 (`ajustements_cata.lua`). `__id_d_onglet_de_talents(onglet, familier)` :
    // `TalentTab.ID` de l'onglet ; `__arbre_principal(groupe)` : rang (1..3) de l'arbre principal du groupe (actif par
    // defaut) parmi les onglets du joueur, nil sans arbre choisi.
    let st = state.clone();
    globals.set(
        "__id_d_onglet_de_talents",
        lua.create_function(move |_, (onglet, familier): (u32, Option<bool>)| {
            let s = st.read();
            let source = if familier.unwrap_or(false) { &s.pet_talent_tabs } else { &s.talent_tabs };
            Ok(index(onglet).and_then(|i| source.get(i)).map(|t| t.id))
        })?,
    )?;
    let st = state.clone();
    globals.set(
        "__choisir_l_arbre_principal",
        lua.create_function(move |_, rang: i32| {
            st.write().pending_primary_tree = Some(rang);
            Ok(())
        })?,
    )?;
    let st = state.clone();
    globals.set(
        "__arbre_principal",
        lua.create_function(move |_, groupe: Option<u32>| {
            let s = st.read();
            let g = groupe.filter(|&g| g >= 1).unwrap_or(s.active_talent_group.max(1));
            let arbre = s.arbres_principaux.get(g as usize - 1).copied().unwrap_or(0);
            Ok((arbre != 0).then(|| s.talent_tabs.iter().position(|t| t.id == arbre).map(|i| i as u32 + 1)).flatten())
        })?,
    )?;

    // Le changement de specialisation est une decision du serveur : on la
    // demande, on ne la prend pas.
    let st = state.clone();
    globals.set(
        "SetActiveTalentGroup",
        lua.create_function(move |_, groupe: u32| {
            st.write().pending_talent_group = Some(groupe);
            Ok(())
        })?,
    )?;

    // --- Glyphes (Blizzard_GlyphUI) -- TSK-647 ---

    let st = state.clone();
    globals.set(
        "GetGlyphSocketInfo",
        lua.create_function(move |lua, args: LuaMultiValue| {
            let socket_id = args.front().and_then(|v| v.as_u32()).unwrap_or(0);
            let talent_group = args.get(1).and_then(|v| v.as_u32());
            if socket_id == 0 || socket_id > 6 {
                return Ok(LuaMultiValue::new());
            }
            let s = st.read();
            let socket = if let Some(tg) = talent_group {
                if tg == s.active_talent_group {
                    s.glyph_sockets.get(socket_id as usize - 1)
                } else {
                    let group_idx = tg.saturating_sub(1) as usize;
                    s.talent_group_glyphs.get(group_idx).and_then(|g| g.get(socket_id as usize - 1))
                }
            } else {
                s.glyph_sockets.get(socket_id as usize - 1)
            };

            if let Some(sock) = socket {
                let mut vals = vec![
                    LuaValue::Boolean(sock.enabled),
                    LuaValue::Integer(sock.glyph_type as mlua::Integer),
                ];
                if let Some(spell_id) = sock.spell_id {
                    vals.push(LuaValue::Integer(spell_id as mlua::Integer));
                    if let Some(ref icon) = sock.icon {
                        vals.push(LuaValue::String(lua.create_string(icon)?));
                    } else {
                        vals.push(LuaValue::Nil);
                    }
                } else {
                    vals.push(LuaValue::Nil);
                    vals.push(LuaValue::Nil);
                }
                Ok(LuaMultiValue::from_vec(vals))
            } else {
                Ok(LuaMultiValue::new())
            }
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetGlyphLink",
        lua.create_function(move |_, args: LuaMultiValue| {
            let socket_id = args.front().and_then(|v| v.as_u32()).unwrap_or(0);
            // Les emplacements vont de 1 a 6 : hors de la, `socket_id - 1`
            // deborderait (panique en compilation debug).
            if socket_id == 0 || socket_id > 6 {
                return Ok(None);
            }
            let talent_group = args.get(1).and_then(|v| v.as_u32());
            let s = st.read();
            let socket = if let Some(tg) = talent_group {
                if tg == s.active_talent_group {
                    s.glyph_sockets.get(socket_id as usize - 1)
                } else {
                    let group_idx = tg.saturating_sub(1) as usize;
                    s.talent_group_glyphs.get(group_idx).and_then(|g| g.get(socket_id as usize - 1))
                }
            } else {
                s.glyph_sockets.get(socket_id as usize - 1)
            };

            if let Some(sock) = socket {
                if let (Some(spell_id), Some(name)) = (sock.spell_id, sock.name.as_ref()) {
                    let link = format!("|cff71d5ff|Hspell:{}|h[{}]|h|r", spell_id, name);
                    return Ok(Some(link));
                }
            }
            Ok(None)
        })?,
    )?;

    // TSK-952 : un glyphe utilise depuis les sacs est « en main » ; le cliquer sur un emplacement
    // envoie `CMSG_USE_ITEM` avec l'indice de l'emplacement (l'hote le fait).
    let st = state.clone();
    globals.set(
        "GlyphMatchesSocket",
        lua.create_function(move |_, _socket: LuaMultiValue| Ok(st.read().glyphe_en_main.is_some()))?,
    )?;
    // TSK-1001 : `RemoveGlyphFromSocket(socket)` -> `CMSG_REMOVE_GLYPH` (emplacement de 0).
    let st = state.clone();
    globals.set("RemoveGlyphFromSocket", lua.create_function(move |_, socket: u32| {
        if (1..=6).contains(&socket) {
            st.write().intentions_requete.push(crate::state::IntentionRequete::RetirerGlyphe(socket - 1));
        }
        Ok(())
    })?)?;
    let st = state.clone();
    globals.set(
        "PlaceGlyphInSocket",
        lua.create_function(move |_, socket: u32| {
            st.write().pending_glyph_socket = Some(socket);
            Ok(())
        })?,
    )?;

    // --- Petites fonctions d'ecran attendues par le FrameXML ---

    // Fait pulser un bouton (le micro-bouton des talents quand des points
    // attendent). Sans animation dans l'hote, on note l'intention sur le
    // widget : le jour ou le rendu la lira, elle y sera.
    globals.set(
        "SetButtonPulse",
        lua.create_function(|_, args: LuaMultiValue| {
            if let Some(LuaValue::Table(bouton)) = args.front() {
                let duree = args.get(1).and_then(|v| v.as_f32()).unwrap_or(0.0);
                bouton.set("__pulse", duree)?;
            }
            Ok(())
        })?,
    )?;

    // --- Infobulle d'un talent et d'un glyphe ---
    //
    // TSK-645 : `PlayerTalentFrameTalent_OnEnter` appelle
    // `GameTooltip:SetTalent(onglet, index, ...)`. Sans cette methode, le
    // survol d'une icone levait une erreur et l'infobulle restait sur ce
    // qu'elle montrait avant. Posee ici et non dans `system.rs` : elle lit la
    // grille des talents, que ce module possede.
    let st = state.clone();
    if let Ok(infobulle) = globals.get::<LuaTable>("GameTooltip") {
        let st_talent = st.clone();
        infobulle.set(
            "SetTalent",
            lua.create_function(move |lua, args: LuaMultiValue| {
                let this: LuaTable = match args.front() {
                    Some(LuaValue::Table(t)) => t.clone(),
                    _ => return Ok(()),
                };
                let onglet = args.get(1).and_then(|v| v.as_u32()).unwrap_or(0) as usize;
                let index = args.get(2).and_then(|v| v.as_u32()).unwrap_or(0) as usize;

                let clear: LuaFunction = this.get("ClearLines")?;
                let _ = clear.call::<()>(this.clone());

                let s = st_talent.read();
                let Some(talent) = (if est_familier(&args, 4) { &s.pet_talent_tabs } else { &s.talent_tabs })
                    .get(onglet.wrapping_sub(1))
                    .and_then(|t| t.talents.get(index.wrapping_sub(1)))
                else {
                    return Ok(());
                };

                // TSK-636 : afficher avant d'ecrire, comme les autres
                // infobulles -- une ligne posee sur un cadre cache n'atteint
                // pas sa chaine de police.
                let show: LuaFunction = this.get("Show")?;
                let _ = show.call::<()>(this.clone());
                let ajouter: LuaFunction = this.get("AddLine")?;
                let _ = ajouter.call::<()>((this.clone(), talent.name.clone(), 1.0f32, 1.0f32, 1.0f32));

                // Le client montre le rang survole, qui est celui de l'apercu
                // quand des points sont poses sans etre valides.
                let rang = talent.preview_rank.max(talent.current_rank);
                let gabarit: String = lua
                    .globals()
                    .get("TOOLTIP_TALENT_RANK")
                    .unwrap_or_else(|_| "Rank %d/%d".to_string());
                let ligne_de_rang = gabarit
                    .replacen("%d", &rang.to_string(), 1)
                    .replacen("%d", &talent.max_rank.to_string(), 1);
                let _ = ajouter.call::<()>((this.clone(), ligne_de_rang, 0.8f32, 0.8f32, 0.8f32));

                // Description du rang montre. Rang zero : celle du premier,
                // comme le client, qui decrit ce qu'on obtiendrait.
                let indice = rang.max(1) as usize - 1;
                if let Some(texte) = talent.rank_descriptions.get(indice) {
                    if !texte.is_empty() {
                        let _ = ajouter.call::<()>((this.clone(), texte.clone(), 1.0f32, 0.82f32, 0.0f32));
                    }
                }

                // Et le rang suivant, quand il en reste un.
                if rang > 0 && rang < talent.max_rank {
                    if let Some(texte) = talent.rank_descriptions.get(rang as usize) {
                        if !texte.is_empty() {
                            let titre: String = lua
                                .globals()
                                .get("TOOLTIP_TALENT_NEXT_RANK")
                                .unwrap_or_else(|_| "Next rank:".to_string());
                            let _ = ajouter.call::<()>((this.clone(), titre, 1.0f32, 1.0f32, 1.0f32));
                            let _ = ajouter.call::<()>((this.clone(), texte.clone(), 1.0f32, 0.82f32, 0.0f32));
                        }
                    }
                }
                Ok(())
            })?,
        )?;

        // TSK-647 : infobulle de glyphe (GameTooltip:SetGlyph(socket_id, talent_group))
        let st_glyph = st.clone();
        infobulle.set(
            "SetGlyph",
            lua.create_function(move |_, args: LuaMultiValue| {
                let this: LuaTable = match args.front() {
                    Some(LuaValue::Table(t)) => t.clone(),
                    _ => return Ok(()),
                };
                let socket_id = args.get(1).and_then(|v| v.as_u32()).unwrap_or(0);
                if socket_id == 0 || socket_id > 6 {
                    return Ok(());
                }
                let talent_group = args.get(2).and_then(|v| v.as_u32());

                let clear: LuaFunction = this.get("ClearLines")?;
                let _ = clear.call::<()>(this.clone());

                let s = st_glyph.read();
                let socket = if let Some(tg) = talent_group {
                    if tg == s.active_talent_group {
                        s.glyph_sockets.get(socket_id as usize - 1)
                    } else {
                        let group_idx = tg.saturating_sub(1) as usize;
                        s.talent_group_glyphs.get(group_idx).and_then(|g| g.get(socket_id as usize - 1))
                    }
                } else {
                    s.glyph_sockets.get(socket_id as usize - 1)
                };

                let Some(sock) = socket else { return Ok(()); };
                let show: LuaFunction = this.get("Show")?;
                let _ = show.call::<()>(this.clone());
                let ajouter: LuaFunction = this.get("AddLine")?;

                if !sock.enabled {
                    let locked_text = match socket_id {
                        1 | 2 => "Débloqué au niveau 15",
                        3 => "Débloqué au niveau 30",
                        4 => "Débloqué au niveau 50",
                        5 => "Débloqué au niveau 80",
                        6 => "Débloqué au niveau 70",
                        _ => "Emplacement verrouillé",
                    };
                    let _ = ajouter.call::<()>((this.clone(), locked_text.to_string(), 0.8f32, 0.2f32, 0.2f32));
                    return Ok(());
                }

                if let Some(spell_id) = sock.spell_id {
                    let nom = sock.name.clone().unwrap_or_else(|| format!("Glyphe #{spell_id}"));
                    let _ = ajouter.call::<()>((this.clone(), nom, 1.0f32, 1.0f32, 1.0f32));

                    let type_label = if sock.glyph_type == 2 {
                        "Glyphe mineur"
                    } else {
                        "Glyphe majeur"
                    };
                    let (r, g, b) = if sock.glyph_type == 2 {
                        (0.0f32, 0.25f32, 1.0f32)
                    } else {
                        (1.0f32, 0.25f32, 0.0f32)
                    };
                    let _ = ajouter.call::<()>((this.clone(), type_label.to_string(), r, g, b));

                    if let Some(ref desc) = sock.tooltip {
                        if !desc.is_empty() {
                            let _ = ajouter.call::<()>((this.clone(), desc.clone(), 1.0f32, 0.82f32, 0.0f32));
                        }
                    }
                }
                Ok(())
            })?,
        )?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{TalentData, TalentTabData};

    /// Un arbre minuscule mais complet : deux rangees, un prerequis, un talent
    /// a plusieurs rangs.
    fn moteur_avec_un_arbre() -> (Lua, Arc<RwLock<LuaGameState>>) {
        let lua = Lua::new();
        let mut etat = LuaGameState {
            unspent_talent_points: 3,
            ..Default::default()
        };
        etat.talent_tabs = vec![TalentTabData {
            id: 161,
            name: "Armes".into(),
            background: "WarriorArms".into(),
            talents: vec![
                TalentData {
                    id: 121,
                    name: "Specialisation Dechirure".into(),
                    icon: "Ability_Gouge".into(),
                    tier: 1,
                    column: 1,
                    current_rank: 0,
                    max_rank: 3,
                    preview_rank: 0,
                    ..Default::default()
                },
                TalentData {
                    id: 999,
                    name: "Mortelle".into(),
                    icon: "Ability_Warrior_SavageBlow".into(),
                    tier: 2,
                    column: 2,
                    current_rank: 0,
                    max_rank: 1,
                    is_exceptional: true,
                    preview_rank: 0,
                    prereqs: vec![(1, 1, false)],
                    ..Default::default()
                },
            ],
            ..Default::default()
        }];
        let state = Arc::new(RwLock::new(etat));
        register(&lua, state.clone()).expect("API talents");
        (lua, state)
    }

    /// TSK-645 : les deux signatures que le FrameXML 3.3.5a lit mot pour mot.
    /// Elles etaient fausses et rien ne le disait ici : `GetTalentTabInfo`
    /// rendait un identifiant de plus, `GetTalentPrereqs` un element de moins
    /// par prerequis. C'est l'ecran qui l'a trouve, pas ce fichier.
    #[test]
    fn les_signatures_suivent_celles_du_client() {
        let (lua, _) = moteur_avec_un_arbre();

        // `name, iconTexture, pointsSpent, background, previewPointsSpent`
        let (nom, _icone, depenses, fond, apercu): (String, String, u32, String, u32) = lua
            .load("return GetTalentTabInfo(1)")
            .eval()
            .expect("GetTalentTabInfo");
        assert_eq!(nom, "Armes");
        assert_eq!((depenses, apercu), (0, 0));
        assert_eq!(fond, "WarriorArms");

        // Quatre valeurs par prerequis : `tier, column, isLearnable,
        // isPreviewLearnable`.
        let nombre: usize = lua
            .load("return select('#', GetTalentPrereqs(1, 2))")
            .eval()
            .expect("GetTalentPrereqs");
        assert_eq!(nombre, 4, "un prerequis se dit en quatre valeurs");
    }

    #[test]
    fn la_grille_se_lit_par_coordonnees_1_based() {
        let (lua, _) = moteur_avec_un_arbre();
        let (nom, icone, tier, colonne, rang, rang_max, exception): (
            String,
            String,
            u32,
            u32,
            u32,
            u32,
            bool,
        ) = lua.load("return GetTalentInfo(1, 2)").eval().expect("GetTalentInfo");
        assert_eq!(nom, "Mortelle");
        assert_eq!(icone, "Ability_Warrior_SavageBlow");
        assert_eq!((tier, colonne), (2, 2));
        assert_eq!((rang, rang_max), (0, 1));
        assert!(exception);

        let onglets: u32 = lua.load("return GetNumTalentTabs()").eval().expect("onglets");
        let talents: u32 = lua.load("return GetNumTalents(1)").eval().expect("talents");
        assert_eq!((onglets, talents), (1, 2));
    }

    /// Le FrameXML boucle au-dela du dernier talent : rendre `nil` plutot que
    /// de sortir en erreur est ce qui tient l'ecran debout.
    #[test]
    fn l_apercu_ne_compte_que_les_points_ajoutes() {
        let (lua, etat) = moteur_avec_un_arbre();
        {
            let mut s = etat.write();
            s.talent_tabs[0].talents[0].current_rank = 1;
            s.talent_tabs[0].talents[0].preview_rank = 1;
        }
        let (depenses, apercu): (u32, u32) =
            lua.load("local _,_,d,_,a = GetTalentTabInfo(1) return d, a").eval().expect("onglet");
        assert_eq!((depenses, apercu), (1, 0), "sans apercu, rien ne s'ajoute au total");
    }

    #[test]
    fn hors_grille_ne_rend_rien_plutot_que_de_lever() {
        let (lua, _) = moteur_avec_un_arbre();
        let vide: Option<String> = lua.load("return GetTalentInfo(1, 99)").eval().expect("hors grille");
        assert!(vide.is_none());
        let vide: Option<String> = lua.load("return GetTalentInfo(7, 1)").eval().expect("hors onglet");
        assert!(vide.is_none());
    }

    #[test]
    fn l_apercu_refuse_une_rangee_fermee_et_accepte_la_premiere() {
        let (lua, etat) = moteur_avec_un_arbre();

        // Rangee 2 : il y faut 5 points dans l'arbre, il n'y en a aucun.
        let pose: bool = lua
            .load("return AddPreviewTalentPoints(1, 2, 1)")
            .eval()
            .expect("apercu rangee 2");
        assert!(!pose, "la deuxieme rangee ne doit pas s'ouvrir sans points");

        let pose: bool = lua
            .load("return AddPreviewTalentPoints(1, 1, 1)")
            .eval()
            .expect("apercu rangee 1");
        assert!(pose);
        assert_eq!(etat.read().talent_tabs[0].talents[0].preview_rank, 1);
        assert_eq!(etat.read().unspent_talent_points, 2, "le point est retire");

        // L'annulation rend le point et remet le rang a ce que sait le serveur.
        lua.load("ResetGroupPreviewTalentPoints()").exec().expect("annulation");
        assert_eq!(etat.read().talent_tabs[0].talents[0].preview_rank, 0);
        assert_eq!(etat.read().unspent_talent_points, 3);
    }

    #[test]
    fn valider_l_apercu_depose_une_demande_pour_le_serveur() {
        let (lua, etat) = moteur_avec_un_arbre();
        lua.load("AddPreviewTalentPoints(1, 1, 1); AddPreviewTalentPoints(1, 1, 1); LearnPreviewTalents()")
            .exec()
            .expect("apercu puis validation");

        assert_eq!(
            etat.read().pending_learn_talents,
            vec![(121, 2)],
            "un seul talent gagne, au rang vise"
        );
        assert_eq!(
            etat.read().talent_tabs[0].talents[0].current_rank,
            0,
            "le rang reel attend la reponse du serveur"
        );
    }

    #[test]
    fn le_rang_maximum_borne_l_apercu() {
        let (lua, _) = moteur_avec_un_arbre();
        let poses: Vec<bool> = (0..4)
            .map(|_| {
                lua.load("return AddPreviewTalentPoints(1, 1, 1)")
                    .eval()
                    .expect("apercu")
            })
            .collect();
        // 3 rangs maximum, 3 points disponibles : le quatrieme est refuse.
        assert_eq!(poses, vec![true, true, true, false]);
    }

    #[test]
    fn test_glyph_socket_info_and_link() {
        let (lua, etat) = moteur_avec_un_arbre();
        {
            let mut s = etat.write();
            s.glyph_sockets[0] = crate::state::GlyphSocketData {
                enabled: true,
                glyph_type: 1, // Major
                spell_id: Some(58098),
                icon: Some("Interface\\Icons\\Spell_Holy_GlyphOfHolyLight".into()),
                name: Some("Glyphe de lumière sacrée".into()),
                tooltip: Some("Votre Lumière sacrée rend des points de vie à 5 cibles supplémentaires.".into()),
            };
            s.glyph_sockets[1] = crate::state::GlyphSocketData {
                enabled: false,
                glyph_type: 2, // Minor (locked)
                spell_id: None,
                icon: None,
                name: None,
                tooltip: None,
            };
        }

        // Slot 1: enabled=true, type=1 (Major), spell=58098, icon="..."
        let (enabled, glyph_type, spell_id, icon): (bool, u32, Option<u32>, Option<String>) = lua
            .load("return GetGlyphSocketInfo(1, 1)")
            .eval()
            .expect("GetGlyphSocketInfo slot 1");
        assert!(enabled);
        assert_eq!(glyph_type, 1);
        assert_eq!(spell_id, Some(58098));
        assert_eq!(icon.as_deref(), Some("Interface\\Icons\\Spell_Holy_GlyphOfHolyLight"));

        // Slot 2: enabled=false, type=2 (Minor), spell=nil, icon=nil
        let (enabled2, glyph_type2, spell_id2, icon2): (bool, u32, Option<u32>, Option<String>) = lua
            .load("return GetGlyphSocketInfo(2, 1)")
            .eval()
            .expect("GetGlyphSocketInfo slot 2");
        assert!(!enabled2);
        assert_eq!(glyph_type2, 2);
        assert_eq!(spell_id2, None);
        assert_eq!(icon2, None);

        // Link
        let link: Option<String> = lua
            .load("return GetGlyphLink(1, 1)")
            .eval()
            .expect("GetGlyphLink");
        assert_eq!(link.as_deref(), Some("|cff71d5ff|Hspell:58098|h[Glyphe de lumière sacrée]|h|r"));
    }

    #[test]
    fn test_set_active_talent_group() {
        let (lua, etat) = moteur_avec_un_arbre();
        lua.load("SetActiveTalentGroup(2)").exec().expect("SetActiveTalentGroup");
        assert_eq!(etat.read().pending_talent_group, Some(2));
    }

    /// TSK-1362 : la specialisation inactive se lit par `talentGroup` : ses rangs, ses points depenses et ses points
    /// libres ; le groupe actif reste celui des talents.
    #[test]
    fn tsk1362_la_specialisation_inactive_se_lit() {
        let (lua, etat) = moteur_avec_un_arbre();
        {
            let mut s = etat.write();
            s.talent_tabs[0].talents[0].current_rank = 2;
            s.num_talent_groups = 2;
            s.active_talent_group = 1;
            s.rangs_des_groupes = vec![[(121, 2)].into_iter().collect(), [(999, 1)].into_iter().collect()];
        }
        let (actif, inactif, mortelle2): (u32, u32, u32) = lua
            .load("return select(5, GetTalentInfo(1, 1, false, false, 1)), select(5, GetTalentInfo(1, 1, false, false, 2)), select(5, GetTalentInfo(1, 2, false, false, 2))")
            .eval()
            .unwrap();
        assert_eq!((actif, inactif, mortelle2), (2, 0, 1));
        let (p1, p2, libres1, libres2): (u32, u32, u32, u32) = lua
            .load("return select(3, GetTalentTabInfo(1, false, false, 1)), select(3, GetTalentTabInfo(1, false, false, 2)), GetUnspentTalentPoints(false, false, 1), GetUnspentTalentPoints(false, false, 2)")
            .eval()
            .unwrap();
        // 3 points libres + 2 depenses dans le groupe actif = 5 ; le groupe 2 en a depense 1.
        assert_eq!((p1, p2, libres1, libres2), (2, 1, 3, 4));
    }

    /// TSK-807 : `isPet` choisit l'arbre du familier, ses points et sa file d'apprentissage ; le
    /// joueur n'est pas touche.
    #[test]
    #[allow(non_snake_case)] // TSK-1417 : le nom reprend l'API Lua isPet
    fn isPet_lit_et_ecrit_les_talents_du_familier() {
        let (lua, etat) = moteur_avec_un_arbre();
        {
            let mut s = etat.write();
            s.pet_unspent_talent_points = 2;
            s.pet_talent_tabs = vec![TalentTabData {
                id: 409,
                name: "Ferocity".into(),
                talents: vec![TalentData { id: 2107, name: "Cobra Reflexes".into(), tier: 1, column: 1, max_rank: 2, ..Default::default() }],
                ..Default::default()
            }];
        }
        let lu: String = lua
            .load("return GetNumTalentTabs(false,true)..(GetTalentTabInfo(1,false,true,1))..GetUnspentTalentPoints(false,true,1)..GetNumTalentGroups(false,true)..(GetTalentInfo(1,1,false,true,1))")
            .eval()
            .unwrap();
        assert_eq!(lu, "1Ferocity21Cobra Reflexes");
        lua.load("LearnTalent(1,1,true,1)").exec().unwrap();
        assert_eq!(etat.read().pending_learn_pet_talents, vec![(2107, 1)]);
        assert!(etat.read().pending_learn_talents.is_empty());
        // L'apercu depense les points du familier, pas ceux du joueur.
        assert!(lua.load("return AddPreviewTalentPoints(1,1,1,true,1)").eval::<bool>().unwrap());
        assert_eq!((etat.read().pet_unspent_talent_points, etat.read().unspent_talent_points), (1, 3));
        lua.load("LearnPreviewTalents(true)").exec().unwrap();
        assert_eq!(etat.read().pending_learn_pet_talents.len(), 2);
    }
}
