//! Marchand sous le FrameXML (TSK-546) : `MerchantFrame.xml` s'ouvre sur
//! `SMSG_LIST_INVENTORY` ; achats (`CMSG_BUY_ITEM`) et ventes
//! (`CMSG_SELL_ITEM`, clic droit sur une case de sac) repartent au serveur,
//! une commande par geste. Argent et sacs ne bougent qu'a sa reponse.

use bevy::prelude::*;
use quest3d_gui::GuiState;
use quest3d_lua::state::{ArticleDeMarchand, IntentionMarchand};
use quest3d_net::world::WorldCommand;

use crate::gui_host::{UiFamily, UiFamilyRegistry};
use crate::net_entities::{NameCache, PlayerStats};
use crate::vendor_ui::VendorWindowState;

#[derive(Default)]
pub struct EtatMarchandLua {
    ouvert: bool,
    catalogue: Vec<ArticleDeMarchand>,
    rachat: Vec<ArticleDeMarchand>,
    demandes: std::collections::HashSet<u32>,
    signature: String,
}

#[allow(clippy::too_many_arguments)]
pub fn sync_lua_marchand_system(
    registry: Option<Res<UiFamilyRegistry>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut marchand: ResMut<VendorWindowState>,
    noms: Res<NameCache>,
    icones: Option<Res<crate::icon_cache::IconCache>>,
    stats: Res<PlayerStats>,
    world_conn: Res<crate::net_movement::WorldConnection>,
    windows: Query<&Window>,
    mut gui_state: ResMut<GuiState>,
    mut etat: Local<EtatMarchandLua>,
) {
    if !registry.is_some_and(|r| r.is_lua(UiFamily::Merchant)) {
        return;
    }
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };
    let vendeur = marchand.data.as_ref().map_or(0, |d| d.vendor_guid);

    // Catalogue : noms et icones demandes au serveur une fois chacun.
    let catalogue: Vec<ArticleDeMarchand> = marchand
        .data
        .as_ref()
        .map(|d| {
            d.items
                .iter()
                .map(|o| {
                    let info = noms.items.get(&o.item_entry).filter(|i| i.du_serveur);
                    if info.is_none() && etat.demandes.insert(o.item_entry) {
                        world_conn.send(WorldCommand::QueryItem { entry: o.item_entry, guid: vendeur });
                    }
                    let affichage = info.map_or(o.display_id, |i| i.display_id);
                    ArticleDeMarchand {
                        emplacement: o.slot,
                        entree: o.item_entry,
                        nom: info.map_or_else(|| format!("Item {}", o.item_entry), |i| i.name.clone()),
                        icone: icones
                            .as_deref()
                            .and_then(|c| c.get_item_icon_name(affichage))
                            .map(|n| format!("Interface\\Icons\\{n}"))
                            .unwrap_or_else(|| "Interface\\Icons\\INV_Misc_QuestionMark".into()),
                        prix: o.price_copper,
                        lot: o.buy_count.max(1),
                        disponible: o.max_count,
                        cout_etendu: o.extended_cost != 0,
                    }
                })
                .collect()
        })
        .unwrap_or_default();

    // Rachat (TSK-723) : l'anneau du joueur, dans l'ordre du serveur. Le
    // creneau reseau est l'indice + 74 ; le prix est le prix de vente de
    // l'objet multiplie par la quantite.
    let rachat: Vec<ArticleDeMarchand> = stats
        .buyback_items
        .iter()
        .enumerate()
        .filter_map(|(i, g)| {
            let guid = (*g)?;
            if guid == 0 {
                return None;
            }
            let entree = noms
                .item_guid_to_entry
                .get(&guid)
                .or_else(|| noms.item_guid_to_entry.get(&(guid & 0xFFFF_FFFF)))
                .copied()?;
            let quantite = noms
                .item_guid_to_count
                .get(&guid)
                .or_else(|| noms.item_guid_to_count.get(&(guid & 0xFFFF_FFFF)))
                .copied()
                .unwrap_or(1)
                .max(1);
            let info = noms.items.get(&entree);
            let prix_unitaire = noms.item_sell_price.get(&entree).copied();
            // Le prix de vente ne vient que du serveur : le demander une fois.
            if prix_unitaire.is_none() && etat.demandes.insert(entree) {
                world_conn.send(WorldCommand::QueryItem { entry: entree, guid });
            }
            let affichage = info.map_or(0, |i| i.display_id);
            Some(ArticleDeMarchand {
                emplacement: 74 + i as u32,
                entree,
                nom: info.map_or_else(|| format!("Item {entree}"), |i| i.name.clone()),
                icone: icones
                    .as_deref()
                    .and_then(|c| c.get_item_icon_name(affichage))
                    .map(|n| format!("Interface\\Icons\\{n}"))
                    .unwrap_or_else(|| "Interface\\Icons\\INV_Misc_QuestionMark".into()),
                prix: prix_unitaire.unwrap_or(0).saturating_mul(quantite),
                lot: quantite,
                disponible: -1,
                cout_etendu: false,
            })
        })
        .collect();

    // Gestes du joueur : une commande reseau par geste.
    let gestes = std::mem::take(&mut engine.state.write().intentions_marchand);
    for geste in gestes {
        match geste {
            IntentionMarchand::Acheter { index, quantite } => {
                let Some(a) = catalogue.get(index.saturating_sub(1) as usize) else { continue };
                info!("[marchand] achat de {} x{} (emplacement {}, {} cuivre le lot)", a.nom, quantite, a.emplacement, a.prix);
                world_conn.send(WorldCommand::BuyVendorItem { vendor_guid: vendeur, item_entry: a.entree, slot: a.emplacement, count: quantite });
            }
            IntentionMarchand::Vendre { sac, case } => {
                let guid = crate::gui_bridge::guid_de_la_case(&stats, &noms, sac, case);
                if guid == 0 {
                    continue;
                }
                let nombre = noms.item_guid_to_count.get(&guid).copied().unwrap_or(1);
                info!("[marchand] vente de la case ({sac},{case}) guid {guid:#x} x{nombre}");
                world_conn.send(WorldCommand::SellItem { vendor_guid: vendeur, item_guid: guid, count: nombre });
            }
            IntentionMarchand::Racheter { index } => {
                let Some(a) = rachat.get(index.saturating_sub(1) as usize) else { continue };
                if vendeur == 0 {
                    continue;
                }
                info!("[marchand] rachat de {} x{} (creneau {}, {} cuivre)", a.nom, a.lot, a.emplacement, a.prix);
                world_conn.send(WorldCommand::BuybackItem { vendor_guid: vendeur, slot: a.emplacement });
            }
            IntentionMarchand::Fermer => marchand.open = false,
            // TSK-994 : remboursement d'un achat (infos puis demande), par le GUID de la case.
            IntentionMarchand::DemanderRemboursement { sac, case } => {
                let guid = crate::gui_bridge::guid_de_la_case(&stats, &noms, sac, case);
                if guid != 0 {
                    world_conn.send(WorldCommand::ItemRefundInfo(guid));
                }
            }
            IntentionMarchand::Rembourser { sac, case } => {
                let guid = crate::gui_bridge::guid_de_la_case(&stats, &noms, sac, case);
                if guid != 0 {
                    info!("[marchand] remboursement de la case ({sac},{case}) guid {guid:#x}");
                    world_conn.send(WorldCommand::ItemRefund(guid));
                }
            }
        }
    }

    // Ouverture, fermeture, catalogue.
    let ouvert = marchand.open && marchand.data.is_some();
    let catalogue_change = catalogue != etat.catalogue;
    if catalogue_change {
        etat.catalogue = catalogue.clone();
        engine.state.write().marchand = catalogue;
    }
    let rachat_change = rachat != etat.rachat;
    if rachat_change {
        etat.rachat = rachat.clone();
        engine.state.write().rachat = rachat;
    }
    if ouvert != etat.ouvert {
        etat.ouvert = ouvert;
        {
            let mut st = engine.state.write();
            st.marchand_ouvert = ouvert;
            // TSK-955 : le guid du marchand sert a la reparation (`CMSG_REPAIR_ITEM`).
            st.marchand_guid = if ouvert { marchand.data.as_ref().map(|d| d.vendor_guid).unwrap_or(0) } else { 0 };
        }
        let ev = if ouvert { "MERCHANT_SHOW" } else { "MERCHANT_CLOSED" };
        info!("[marchand] {ev}");
        if let Err(err) = engine.fire_event(ev, &[]) {
            warn!("[marchand] {ev} en echec : {err}");
        }
    } else if ouvert && (catalogue_change || rachat_change) {
        if let Err(err) = engine.fire_event("MERCHANT_UPDATE", &[]) {
            warn!("[marchand] MERCHANT_UPDATE en echec : {err}");
        }
    }

    // Reexport quand quelque chose de visible change pendant l'ouverture.
    let signature = if ouvert {
        format!("{:?}|{:?}|{}|{}", etat.catalogue.iter().map(|a| (&a.nom, &a.icone)).collect::<Vec<_>>(),
            etat.rachat.iter().map(|a| (&a.nom, a.prix, a.lot)).collect::<Vec<_>>(), stats.coinage.unwrap_or(0),
            engine.lua.load("return (MerchantFrame and MerchantFrame.page or 0) .. ':' .. (__generation_affichage or 0)").eval::<String>().unwrap_or_default())
    } else {
        String::new()
    };
    if signature == etat.signature {
        return;
    }
    etat.signature = signature;
    if let Ok(window) = windows.single() {
        let screen = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());
        let racines = UiFamily::Merchant.root_frames();
        let sub = crate::gui_host::build_widget_arena_from_lua(&engine.lua, &racines);
        crate::gui_host::merge_lua_sub_arena_into_gui_state(&mut gui_state, sub, &racines, screen);
    }
}
