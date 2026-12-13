//! Fenetre de butin sous le FrameXML (TSK-681) : `LootFrame.xml` s'ouvre sur
//! `SMSG_LOOT_RESPONSE` (`LootWindowState`), ses gestes repartent au serveur.

use bevy::prelude::*;
use quest3d_gui::GuiState;
use quest3d_lua::state::{IntentionButin, ObjetDeButin};
use quest3d_net::world::WorldCommand;

use crate::gui_host::{UiFamily, UiFamilyRegistry};
use crate::icon_cache::IconCache;
use crate::loot_ui::LootWindowState;
use crate::net_entities::NameCache;

/// Type de butin `LOOT_FISHING` (`SMSG_LOOT_RESPONSE`).
const BUTIN_DE_PECHE: u8 = 3;

#[derive(Default)]
pub struct EtatButinLua {
    ouvert: bool,
    contenu: String,
}

#[allow(clippy::too_many_arguments)]
pub fn sync_lua_butin_system(
    registry: Option<Res<UiFamilyRegistry>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut butin: ResMut<LootWindowState>,
    noms: Res<NameCache>,
    icones: Res<IconCache>,
    world_conn: Res<crate::net_movement::WorldConnection>,
    windows: Query<&Window>,
    time: Res<Time>,
    mut gui_state: ResMut<GuiState>,
    mut etat: Local<EtatButinLua>,
    mut demandes: Local<std::collections::HashSet<u32>>,
) {
    let loot_lua = registry.is_some_and(|r| r.is_lua(UiFamily::Loot));
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };

    // Mises aux des du groupe (TSK-681) : le choix part au serveur, et chaque jet est
    // annonce au FrameXML (`START_LOOT_ROLL`) des que la fiche de son objet est connue.
    let choix = std::mem::take(&mut engine.state.write().intentions_butin);
    let (jets, reste): (Vec<_>, Vec<_>) = choix.into_iter().partition(|g| matches!(g, IntentionButin::Jet { .. }));
    engine.state.write().intentions_butin = reste;
    for jet in jets {
        let IntentionButin::Jet { id, choix } = jet else { continue };
        let retire = {
            let mut st = engine.state.write();
            st.jets_de_butin.iter().position(|j| j.id == id).map(|i| st.jets_de_butin.remove(i))
        };
        if let Some(j) = retire {
            info!("[butin] jet {id} : choix {choix}");
            world_conn.send(WorldCommand::OrdreGroupe(quest3d_net::world::groupe::OrdreGroupe::JetDeButin {
                source: j.source,
                emplacement: j.emplacement,
                choix,
            }));
        }
    }
    let mut a_annoncer: Vec<(u32, u32)> = Vec::new();
    {
        let mut st = engine.state.write();
        for j in st.jets_de_butin.iter_mut().filter(|j| !j.annonce) {
            let fiche = noms.items.get(&j.objet);
            if fiche.is_none() && demandes.insert(j.objet) {
                world_conn.send(WorldCommand::QueryItem { entry: j.objet, guid: j.source });
            }
            j.attente += time.delta_secs();
            // Sans fiche apres une seconde, on annonce quand meme : le jet est chronometre.
            if fiche.is_none() && j.attente < 1.0 {
                continue;
            }
            if let Some(i) = fiche {
                j.nom = i.name.clone();
                j.qualite = i.quality as u32;
            } else if j.nom.is_empty() {
                j.nom = format!("Item #{}", j.objet);
            }
            j.icone = fiche
                .and_then(|i| icones.get_item_icon_name(i.display_id))
                .map(|n| format!("Interface\\Icons\\{n}"))
                .unwrap_or_else(|| "Interface\\Icons\\INV_Misc_QuestionMark".into());
            j.annonce = true;
            a_annoncer.push((j.id, j.delai_ms));
        }
    }
    for (id, delai) in a_annoncer {
        if let Err(e) = engine.fire_event("START_LOOT_ROLL", &[id.to_string().as_str(), delai.to_string().as_str()]) {
            warn!("[butin] START_LOOT_ROLL en echec : {e}");
        }
    }
    if !loot_lua {
        return;
    }

    // Gestes du joueur.
    let gestes = std::mem::take(&mut engine.state.write().intentions_butin);
    for geste in gestes {
        let Some(loot) = butin.current.as_mut() else { continue };
        match geste {
            IntentionButin::Prendre(None) => {
                info!("[butin] argent ({} cuivre)", loot.money);
                world_conn.send(WorldCommand::LootMoney);
                loot.money = 0;
                // L'argent etait le dernier contenu : le butin se libere (cf. `loot_ui::appliquer`).
                if loot.items.is_empty() {
                    world_conn.send(WorldCommand::LootRelease(loot.loot_guid));
                    butin.current = None;
                }
            }
            IntentionButin::Prendre(Some(slot)) => {
                info!("[butin] objet de l'emplacement {slot}");
                world_conn.send(WorldCommand::AutoStoreLootItem(slot));
            }
            IntentionButin::Jet { .. } => {}
            IntentionButin::Fermer => {
                info!("[butin] fermeture");
                world_conn.send(WorldCommand::LootRelease(loot.loot_guid));
                butin.current = None;
            }
        }
    }

    // Contenu vu par l'API.
    let objets: Vec<ObjetDeButin> = butin
        .current
        .as_ref()
        .map(|l| {
            l.items
                .iter()
                .map(|o| {
                    let info = noms.items.get(&o.item_id);
                    if info.is_none() && demandes.insert(o.item_id) {
                        world_conn.send(WorldCommand::QueryItem { entry: o.item_id, guid: l.loot_guid });
                    }
                    ObjetDeButin {
                        slot: o.slot,
                        id: o.item_id,
                        nom: info.map(|i| i.name.clone()).unwrap_or_else(|| format!("Item #{}", o.item_id)),
                        icone: info
                            .and_then(|i| icones.get_item_icon_name(i.display_id))
                            .map(|n| format!("Interface\\Icons\\{n}"))
                            .unwrap_or_else(|| "Interface\\Icons\\INV_Misc_QuestionMark".into()),
                        quantite: o.count,
                        qualite: info.map(|i| i.quality as u32).unwrap_or(1),
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let ouvert = butin.current.is_some();
    let argent = butin.current.as_ref().map(|l| l.money).unwrap_or(0);
    let peche = butin.current.as_ref().is_some_and(|l| l.loot_type == BUTIN_DE_PECHE);
    let contenu = format!("{ouvert}|{argent}|{objets:?}");
    if contenu == etat.contenu {
        return;
    }
    etat.contenu = contenu;

    // Emplacements disparus depuis le dernier passage : LOOT_SLOT_CLEARED.
    let (avant_argent, avant): (u32, Vec<u8>) = {
        let s = engine.state.read();
        (s.butin_argent, s.butin_objets.iter().map(|o| o.slot).collect())
    };
    let emplacement = |argent: u32, rang: usize| rang + 1 + usize::from(argent > 0);
    let mut vides: Vec<usize> = Vec::new();
    if etat.ouvert && ouvert {
        if avant_argent > 0 && argent == 0 {
            vides.push(1);
        }
        for (rang, slot) in avant.iter().enumerate() {
            if !objets.iter().any(|o| o.slot == *slot) {
                vides.push(emplacement(avant_argent, rang));
            }
        }
    }
    {
        let mut s = engine.state.write();
        s.butin_ouvert = ouvert;
        // TSK-938 : la source du butin ouvert, pour `GiveMasterLoot`.
        s.butin_source = butin.current.as_ref().map(|l| l.loot_guid).unwrap_or(0);
        s.butin_argent = argent;
        s.butin_objets = objets;
        s.butin_peche = peche;
    }
    let evenements: Vec<(String, Vec<String>)> = if !ouvert && !etat.ouvert {
        Vec::new()
    } else if ouvert != etat.ouvert {
        vec![(if ouvert { "LOOT_OPENED" } else { "LOOT_CLOSED" }.into(), Vec::new())]
    } else if vides.is_empty() {
        vec![("LOOT_SLOT_CHANGED".into(), vec!["1".into()])]
    } else {
        vides.into_iter().map(|v| ("LOOT_SLOT_CLEARED".into(), vec![v.to_string()])).collect()
    };
    etat.ouvert = ouvert;
    for (ev, args) in evenements {
        info!("[butin] {ev} {args:?}");
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        if let Err(e) = engine.fire_event(&ev, &args) {
            warn!("[butin] {ev} en echec : {e}");
        }
    }

    if let Ok(window) = windows.single() {
        let screen = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());
        let racines = UiFamily::Loot.root_frames();
        let sub = crate::gui_host::build_widget_arena_from_lua(&engine.lua, &racines);
        crate::gui_host::merge_lua_sub_arena_into_gui_state(&mut gui_state, sub, &racines, screen);
    }
}
