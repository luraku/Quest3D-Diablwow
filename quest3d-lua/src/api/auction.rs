//! TSK-661 -- API de l'Hôtel des Ventes (`Blizzard_AuctionUI`).
//!
//! Expose l'ensemble des fonctions globales WoW 3.3.5a nécessaires au bon
//! fonctionnement de la consultation, recherche, enchère, rachat et mise en vente.

use super::auction_categories::{ids_serveur, CLASSES};
use std::sync::Arc;
use parking_lot::RwLock;
use mlua::prelude::*;
use crate::state::{AuctionItemLua, AuctionQueryRequestLua, DemandeVenteLua, LuaGameState, VenteHotelLua};

/// TSK-838 : nombre saisi par le FrameXML : entier, flottant ou texte de champ (`BrowseMinLevel:GetText()`,
/// vide quand le joueur n'a rien tape) ; `None` hors de 0..=255 ou illisible.
pub fn nombre_saisi(v: &LuaValue) -> Option<u8> {
    let n = match v {
        LuaValue::Integer(i) => *i as f64,
        LuaValue::Number(n) => *n,
        LuaValue::String(s) => s.to_string_lossy().trim().parse::<f64>().ok()?,
        _ => return None,
    };
    (0.0..=255.0).contains(&n).then_some(n as u8)
}

/// TSK-838 : avis d'encherisseur : perdue par surenchere, l'enchere est gardee pour l'onglet Encheres
/// (renvoyee avec `CMSG_AUCTION_LIST_BIDDER_ITEMS`) ; gagnee, elle en sort.
pub fn noter_surenchere(s: &mut LuaGameState, enchere: u32, surencheri: bool) {
    s.auction_surencheres.retain(|e| *e != enchere);
    if surencheri && s.auction_surencheres.len() < 100 {
        s.auction_surencheres.push(enchere);
    }
}

/// Duree du FrameXML (1, 2, 3 = 12 h, 24 h, 48 h) -> nombre de tranches de 12 h du serveur (1, 2, 4).
pub fn facteur_de_duree(duree: u32) -> u32 {
    match duree {
        2 => 2,
        3 => 4,
        _ => 1,
    }
}

/// `depositPercent` de `AuctionHouse.dbc` : 5 pour les six maisons de faction, 25 pour la maison neutre
/// (Blackwater, id 7). Le serveur envoie cet id dans `MSG_AUCTION_HELLO`.
pub fn pourcentage_de_caution(maison: u32) -> u32 {
    if maison == 7 { 25 } else { 5 }
}

/// Caution, comme `AuctionHouseMgr::GetAuctionDeposit` : `pourcentage x 3 %` du prix marchand de la quantite,
/// par tranche de 12 h, en flottants simples ; 100 cuivres au plus bas (et sans prix marchand).
pub fn caution(prix_unitaire: u32, quantite: u32, tranches: u32, pourcentage: u32) -> u32 {
    if prix_unitaire == 0 {
        return 100;
    }
    let multiplicateur = pourcentage as f32 * 3.0 / 100.0;
    let brut = ((multiplicateur * prix_unitaire as f32 * quantite as f32 / 3.0) * tranches as f32 * 3.0) as u32;
    brut.max(100)
}

/// Critere du FrameXML -> `AuctionSortOrder` du serveur.
pub fn critere_serveur(colonne: &str) -> Option<u8> {
    Some(match colonne {
        "level" => 0,
        "quality" => 1,
        "buyout" => 2,
        "duration" => 3,
        "status" => 4,
        "name" => 5,
        "minbidbuyout" => 6,
        "seller" => 7,
        "bid" => 8,
        "quantity" => 9,
        _ => return None,
    })
}

/// Comparaison d'une colonne, **dans le sens de `SearchableAuctionEntry::CompareAuctionEntry`** (AzerothCore) :
/// -1 si `a` est « plus grand » pour une colonne descendante par nature (niveau, nom, mise...), « plus petit »
/// pour les autres (rarete, duree, quantite). Le tri du serveur ne joue qu'au-dela de 50 resultats : en dessous,
/// c'est au client de trier, avec ces memes regles.
fn comparer_colonne(colonne: &str, a: &AuctionItemLua, b: &AuctionItemLua) -> i32 {
    use std::cmp::Ordering::*;
    let plus_grand_d_abord = |o: std::cmp::Ordering| match o {
        Greater => -1,
        Less => 1,
        Equal => 0,
    };
    let plus_petit_d_abord = |o: std::cmp::Ordering| match o {
        Less => -1,
        Greater => 1,
        Equal => 0,
    };
    match colonne {
        "level" => plus_grand_d_abord(a.level.cmp(&b.level)),
        "quality" => plus_petit_d_abord(a.quality.cmp(&b.quality)),
        "buyout" => match plus_petit_d_abord(a.buyout_price.cmp(&b.buyout_price)) {
            0 => plus_petit_d_abord(a.bid_amount.cmp(&b.bid_amount)),
            r => r,
        },
        "duration" => plus_petit_d_abord(a.time_left.cmp(&b.time_left)),
        "name" => plus_grand_d_abord(a.name.cmp(&b.name)),
        "minbidbuyout" => plus_grand_d_abord(a.buyout_price.cmp(&b.buyout_price)),
        "seller" => plus_grand_d_abord(a.owner_name.cmp(&b.owner_name)),
        "bid" => plus_grand_d_abord(a.bid_amount.max(a.min_bid).cmp(&b.bid_amount.max(b.min_bid))),
        "quantity" => plus_petit_d_abord(a.count.cmp(&b.count)),
        _ => 0,
    }
}

/// Tri local d'une liste, critere principal d'abord ; `inverse` est le drapeau `reverse` du FrameXML
/// (`AuctionSorter::operator()` : `(res < 0) == isDesc` place `a` avant `b`).
pub fn trier_ventes(items: &mut [AuctionItemLua], criteres: &[(String, bool)]) {
    use std::cmp::Ordering;
    items.sort_by(|a, b| {
        for (colonne, inverse) in criteres {
            let res = comparer_colonne(colonne, a, b);
            if res == 0 {
                continue;
            }
            return if (res < 0) == *inverse { Ordering::Less } else { Ordering::Greater };
        }
        Ordering::Equal
    });
}

/// Le vrai client declenche `NEW_AUCTION_UPDATE` ; ici on appelle le gestionnaire de la case de vente.
fn avertir_la_case_de_vente(lua: &Lua) {
    let g = lua.globals();
    if let (Ok(f), Ok(cadre)) = (g.get::<LuaFunction>("AuctionSellItemButton_OnEvent"), g.get::<LuaTable>("AuctionsItemButton")) {
        let _ = f.call::<()>((cadre, "NEW_AUCTION_UPDATE"));
    }
}

#[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let globals = lua.globals();

    // QueryAuctionItems(...) -> void
    let st = state.clone();
    globals.set(
        "QueryAuctionItems",
        lua.create_function(
            move |_,
                  (
                      name,
                      min_level,
                      max_level,
                      inv_type,
                      class_filter,
                      subclass_filter,
                      page,
                      is_usable,
                      quality_index,
                      get_all,
                  ): (
                Option<String>,
                LuaValue,
                LuaValue,
                Option<u32>,
                Option<u32>,
                Option<u32>,
                Option<u32>,
                Option<bool>,
                Option<i32>,
                Option<bool>,
            )| {
                let ids = ids_serveur(class_filter, subclass_filter, inv_type);
                let mut s = st.write();
                s.pending_auction_query = Some(AuctionQueryRequestLua {
                    name: name.unwrap_or_default(),
                    // TSK-838 : texte des champs de niveau (vide = sans borne).
                    min_level: nombre_saisi(&min_level).unwrap_or(0),
                    max_level: nombre_saisi(&max_level).unwrap_or(0),
                    // Indices du FrameXML -> identifiants du serveur (0xFFFFFFFF = pas de filtre).
                    inv_type: ids.2,
                    class_filter: ids.0,
                    subclass_filter: ids.1,
                    page: page.unwrap_or(0),
                    is_usable: is_usable.unwrap_or(false),
                    quality_index: quality_index.unwrap_or(-1),
                    get_all: get_all.unwrap_or(false),
                    filtres_cata: Vec::new(),
                });
                Ok(())
            },
        )?,
    )?;

    // GetNumAuctionItems(type) -> (batchCount, totalCount)
    let st = state.clone();
    globals.set(
        "GetNumAuctionItems",
        lua.create_function(move |_, type_str: Option<String>| {
            let s = st.read();
            let t = type_str.as_deref().unwrap_or("list");
            match t {
                "owner" => {
                    let len = s.auction_owner_items.len() as u32;
                    Ok((len, len))
                }
                "bidder" => {
                    let len = s.auction_bidder_items.len() as u32;
                    Ok((len, len))
                }
                _ => {
                    let batch = s.auction_items.len() as u32;
                    let total = s.auction_total_count.max(batch);
                    Ok((batch, total))
                }
            }
        })?,
    )?;

    // GetAuctionItemInfo(type, index) ->
    // (name, texture, count, quality, canUse, level, minBid, minIncrement, buyoutPrice, bidAmount, highBidder, owner, saleStatus, itemId, hasAllInfo)
    let st = state.clone();
    globals.set(
        "GetAuctionItemInfo",
        lua.create_function(move |_, (type_str, index): (Option<String>, usize)| {
            let s = st.read();
            let t = type_str.as_deref().unwrap_or("list");
            let items: &Vec<AuctionItemLua> = match t {
                "owner" => &s.auction_owner_items,
                "bidder" => &s.auction_bidder_items,
                _ => &s.auction_items,
            };

            if index > 0 && index <= items.len() {
                let item = &items[index - 1];
                Ok((
                    item.name.clone(),
                    item.texture.clone(),
                    item.count,
                    item.quality,
                    item.can_use,
                    item.level,
                    item.min_bid,
                    item.min_increment,
                    item.buyout_price,
                    item.bid_amount,
                    // Nil tant que personne n'a enchéri ; dans la recherche, seule l'enchère du joueur compte.
                    Some(item.high_bidder.clone()).filter(|n| !n.is_empty() && (t != "list" || item.high_bidder_is_me)),
                    item.owner_name.clone(),
                    item.sale_status,
                    item.item_id,
                    item.has_all_info,
                ))
            } else {
                Ok((
                    "".to_string(),
                    "".to_string(),
                    0u32,
                    0u32,
                    false,
                    0u32,
                    0u32,
                    0u32,
                    0u32,
                    0u32,
                    None,
                    "".to_string(),
                    0u32,
                    0u32,
                    false,
                ))
            }
        })?,
    )?;

    // GetAuctionItemLink(type, index) -> link
    let st = state.clone();
    globals.set(
        "GetAuctionItemLink",
        lua.create_function(move |_, (type_str, index): (Option<String>, usize)| {
            let s = st.read();
            let t = type_str.as_deref().unwrap_or("list");
            let items = match t {
                "owner" => &s.auction_owner_items,
                "bidder" => &s.auction_bidder_items,
                _ => &s.auction_items,
            };

            if index > 0 && index <= items.len() {
                Ok(items[index - 1].item_link.clone())
            } else {
                Ok("".to_string())
            }
        })?,
    )?;

    // GetAuctionItemTimeLeft(type, index) -> timeLeft (1..4)
    let st = state.clone();
    globals.set(
        "GetAuctionItemTimeLeft",
        lua.create_function(move |_, (type_str, index): (Option<String>, usize)| {
            let s = st.read();
            let t = type_str.as_deref().unwrap_or("list");
            let items = match t {
                "owner" => &s.auction_owner_items,
                "bidder" => &s.auction_bidder_items,
                _ => &s.auction_items,
            };

            if index > 0 && index <= items.len() {
                Ok(items[index - 1].time_left)
            } else {
                Ok(1u32)
            }
        })?,
    )?;

    // PlaceAuctionBid(type, index, bidAmount) -> void
    let st = state.clone();
    globals.set(
        "PlaceAuctionBid",
        lua.create_function(move |_, (type_str, index, bid_amount): (Option<String>, usize, u32)| {
            let mut s = st.write();
            let t = type_str.as_deref().unwrap_or("list");
            let items = match t {
                "owner" => &s.auction_owner_items,
                "bidder" => &s.auction_bidder_items,
                _ => &s.auction_items,
            };

            if index > 0 && index <= items.len() {
                let auction_id = items[index - 1].auction_id;
                if let Some(guid) = s.current_auctioneer_guid {
                    s.pending_auction_bid = Some((guid, auction_id, bid_amount));
                }
            }
            Ok(())
        })?,
    )?;

    // PostAuction & StartAuction(minBid, buyoutPrice, runTime, stackSize, numStacks) -> void
    // StartAuction(mise, rachat, duree, tailleDePile, nombreDePiles) : `duree` vaut 1, 2 ou 3 (12 h, 24 h, 48 h)
    // dans le FrameXML ; le serveur veut des minutes, 720, 1440 ou 2880 (`HandleAuctionSellItem`).
    let st = state.clone();
    let post_auction_fn = lua.create_function(
        move |_, (min_bid, buyout_price, duree, taille, piles): (u32, u32, u32, u32, u32)| {
            let mut s = st.write();
            let Some(vente) = s.auction_sell_item.clone() else { return Ok(()) };
            let Some(hotel) = s.current_auctioneer_guid else { return Ok(()) };
            s.pending_auction_sell = Some(DemandeVenteLua {
                hotel,
                sac: vente.sac,
                emplacement: vente.emplacement,
                pile: taille.max(1),
                piles: piles.max(1),
                mise: min_bid,
                rachat: buyout_price,
                minutes: 720 * facteur_de_duree(duree),
            });
            Ok(())
        },
    )?;
    globals.set("PostAuction", post_auction_fn.clone())?;
    globals.set("StartAuction", post_auction_fn)?;


    // CancelAuction(index) -> void
    let st = state.clone();
    globals.set(
        "CancelAuction",
        lua.create_function(move |_, index: usize| {
            let mut s = st.write();
            if index > 0 && index <= s.auction_owner_items.len() {
                let auction_id = s.auction_owner_items[index - 1].auction_id;
                if let Some(guid) = s.current_auctioneer_guid {
                    s.pending_auction_cancel = Some((guid, auction_id));
                }
            }
            Ok(())
        })?,
    )?;

    // CalculateAuctionDeposit(runTime, stackSize, numStacks) -> int
    // Caution : `AuctionHouseMgr::GetAuctionDeposit` -- 15 % du prix marchand par tranche de 12 h, 100 cuivres
    // au minimum (le client n'a pas la table `AuctionHouse.dbc` : 5 % x 3, celle des factions).
    let st = state.clone();
    globals.set(
        "CalculateAuctionDeposit",
        lua.create_function(move |_, (duree, quantite): (Option<u32>, Option<u32>)| {
            let s = st.read();
            let Some(vente) = s.auction_sell_item.as_ref() else { return Ok(0u32) };
            Ok(caution(vente.prix_unitaire, quantite.unwrap_or(vente.quantite), facteur_de_duree(duree.unwrap_or(1)), pourcentage_de_caution(s.current_auction_house_id)))
        })?,
    )?;

    // ClickAuctionSellItemButton() : l'objet tenu au curseur va sur la case de vente ; case deja pleine et
    // curseur vide : l'objet en est retire.
    let st = state.clone();
    globals.set(
        "ClickAuctionSellItemButton",
        lua.create_function(move |lua, _: LuaMultiValue| {
            {
                let mut s = st.write();
                if let Some((sac, emplacement)) = s.cursor_bag_slot {
                    let objet = s
                        .bags
                        .get(&sac)
                        .and_then(|b| b.get((emplacement as usize).saturating_sub(1)))
                        .and_then(|c| c.clone());
                    if let Some(o) = objet {
                        let total = s.bags.values().flatten().flatten().filter(|i| i.id == o.id).map(|i| i.count).sum();
                        let prix_unitaire = s.item_prix_vente.get(&o.id).copied().unwrap_or(0);
                        let pile_max = s.item_pile.get(&o.id).copied().unwrap_or(o.count).max(o.count);
                        s.auction_sell_item = Some(VenteHotelLua {
                            sac,
                            emplacement,
                            objet: o.id,
                            nom: o.name,
                            texture: o.icon,
                            qualite: o.quality,
                            quantite: o.count,
                            total,
                            prix_unitaire,
                            pile_max,
                        });
                        s.cursor_bag_slot = None;
                        s.cursor_item = None;
                    }
                } else {
                    s.auction_sell_item = None;
                }
            }
            avertir_la_case_de_vente(lua);
            Ok(())
        })?,
    )?;

    // GetAuctionSellItemInfo() -> nom, texture, quantite, qualite, utilisable, prix, prix a l'unite, pile max, total.
    // Sans objet : le premier retour est nil (le FrameXML teste `not GetAuctionSellItemInfo()`).
    let st = state.clone();
    globals.set(
        "GetAuctionSellItemInfo",
        lua.create_function(move |lua, ()| {
            let s = st.read();
            let Some(v) = s.auction_sell_item.as_ref() else {
                return Ok(LuaMultiValue::from_vec(vec![
                    LuaValue::Nil,
                    LuaValue::Nil,
                    LuaValue::Integer(0),
                    LuaValue::Integer(0),
                    LuaValue::Boolean(false),
                    LuaValue::Integer(0),
                    LuaValue::Integer(0),
                    LuaValue::Integer(0),
                    LuaValue::Integer(0),
                ]));
            };
            Ok(LuaMultiValue::from_vec(vec![
                LuaValue::String(lua.create_string(&v.nom)?),
                LuaValue::String(lua.create_string(&v.texture)?),
                LuaValue::Integer(v.quantite as mlua::Integer),
                LuaValue::Integer(v.qualite as mlua::Integer),
                LuaValue::Boolean(true),
                LuaValue::Integer(v.prix_unitaire as mlua::Integer * v.quantite as mlua::Integer),
                LuaValue::Integer(v.prix_unitaire as mlua::Integer),
                LuaValue::Integer(v.pile_max as mlua::Integer),
                LuaValue::Integer(v.total as mlua::Integer),
            ]))
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "CloseAuctionHouse",
        lua.create_function(move |_, ()| {
            let mut s = st.write();
            // TSK-838 : la fenetre se ferme et AUCTION_HOUSE_CLOSED part (l'hote s'en charge).
            if s.current_auctioneer_guid.take().is_some() {
                s.hotel_a_fermer = true;
            }
            s.auction_sell_item = None;
            Ok(())
        })?,
    )?;

    // Tri (API 3.3.5) : le FrameXML vide la liste des criteres, puis pose le secondaire en premier et le
    // principal en dernier ; `GetAuctionSort(liste, 1)` rend le principal, donc le dernier pose.
    let st = state.clone();
    globals.set(
        "SortAuctionClearSort",
        lua.create_function(move |_, liste: String| {
            st.write().auction_sorts.remove(&liste);
            Ok(())
        })?,
    )?;
    let st = state.clone();
    globals.set(
        "SortAuctionSetSort",
        lua.create_function(move |_, (liste, colonne, inverse): (String, String, Option<bool>)| {
            let mut s = st.write();
            let criteres = s.auction_sorts.entry(liste).or_default();
            criteres.retain(|(c, _)| *c != colonne);
            criteres.insert(0, (colonne, inverse.unwrap_or(false)));
            Ok(())
        })?,
    )?;
    // « mes ventes » et « mes encheres » se trient ici ; la recherche, elle, est triee par le serveur
    // (bloc de tri de la requete), le FrameXML relance alors `QueryAuctionItems`.
    let st = state.clone();
    globals.set(
        "SortAuctionApplySort",
        lua.create_function(move |_, liste: String| {
            let mut s = st.write();
            let criteres = s.auction_sorts.get(&liste).cloned().unwrap_or_default();
            match liste.as_str() {
                "owner" => trier_ventes(&mut s.auction_owner_items, &criteres),
                "bidder" => trier_ventes(&mut s.auction_bidder_items, &criteres),
                _ => {}
            }
            Ok(())
        })?,
    )?;
    let st = state.clone();
    globals.set(
        "GetAuctionSort",
        lua.create_function(move |lua, (liste, index): (String, usize)| {
            let s = st.read();
            Ok(match index.checked_sub(1).and_then(|i| s.auction_sorts.get(&liste).and_then(|c| c.get(i))) {
                Some((colonne, inverse)) => LuaMultiValue::from_vec(vec![
                    LuaValue::String(lua.create_string(colonne)?),
                    LuaValue::Boolean(*inverse),
                ]),
                None => LuaMultiValue::new(),
            })
        })?,
    )?;
    globals.set("SetAuctionsTabShowing", lua.create_function(|_, _: LuaMultiValue| Ok(()))?)?;

    globals.set(
        "IsAuctionSortReversed",
        lua.create_function(|_, (_type_str, _sort_col): (Option<String>, Option<String>)| {
            Ok(false)
        })?,
    )?;

    // CanCancelAuction(index) -> bool
    let st = state.clone();
    globals.set(
        "CanCancelAuction",
        lua.create_function(move |_, index: usize| {
            let s = st.read();
            if index > 0 && index <= s.auction_owner_items.len() {
                Ok(s.auction_owner_items[index - 1].sale_status == 0)
            } else {
                Ok(false)
            }
        })?,
    )?;

    // CanSendAuctionQuery(type) -> (canQuery, canQueryAll)
    globals.set(
        "CanSendAuctionQuery",
        lua.create_function(|_, _type_str: Option<String>| {
            Ok((true, true))
        })?,
    )?;

    // GetSelectedAuctionItem(type) -> index
    let st = state.clone();
    globals.set(
        "GetSelectedAuctionItem",
        lua.create_function(move |_, type_str: Option<String>| {
            let s = st.read();
            let t = type_str.as_deref().unwrap_or("list");
            let idx = match t {
                "owner" => s.selected_auction_owner_index,
                "bidder" => s.selected_auction_bidder_index,
                _ => s.selected_auction_list_index,
            };
            Ok(idx)
        })?,
    )?;

    // SetSelectedAuctionItem(type, index) -> void
    let st = state.clone();
    globals.set(
        "SetSelectedAuctionItem",
        lua.create_function(move |_, (type_str, index): (Option<String>, u32)| {
            let mut s = st.write();
            let t = type_str.as_deref().unwrap_or("list");
            match t {
                "owner" => s.selected_auction_owner_index = index,
                "bidder" => s.selected_auction_bidder_index = index,
                _ => s.selected_auction_list_index = index,
            }
            Ok(())
        })?,
    )?;

    // GetBidderAuctionItems(page) -> void ; TSK-838 : la page (de 0) part au serveur (50 lots par page).
    let st = state.clone();
    globals.set(
        "GetBidderAuctionItems",
        lua.create_function(move |_, page: LuaValue| {
            let mut s = st.write();
            s.auction_page_bidder = nombre_saisi(&page).map_or(0, u32::from);
            s.pending_auction_query_bidder = true;
            Ok(())
        })?,
    )?;

    // GetOwnerAuctionItems(page) -> void
    let st = state.clone();
    globals.set(
        "GetOwnerAuctionItems",
        lua.create_function(move |_, page: LuaValue| {
            let mut s = st.write();
            s.auction_page_owner = nombre_saisi(&page).map_or(0, u32::from);
            s.pending_auction_query_owner = true;
            Ok(())
        })?,
    )?;

    // TSK-1352 : Cata, filtres de categorie bruts de l'interface 4.4 pour la recherche en attente :
    // `__filtres_de_l_hotel_cata({ {classe, sous_classe ou -1, masque d'emplacements}, ... })`.
    let st = state.clone();
    globals.set(
        "__filtres_de_l_hotel_cata",
        lua.create_function(move |_, filtres: LuaTable| {
            let mut v = Vec::new();
            for f in filtres.sequence_values::<LuaTable>().flatten() {
                let classe = f.get::<Option<i32>>(1)?.unwrap_or(-1);
                if classe < 0 {
                    continue;
                }
                v.push((classe, f.get::<Option<i32>>(2)?.unwrap_or(-1), f.get::<Option<u64>>(3)?.unwrap_or(0)));
            }
            if let Some(q) = st.write().pending_auction_query.as_mut() {
                q.filtres_cata = v;
            }
            Ok(())
        })?,
    )?;

    // GetAuctionItemClasses() -> noms des classes, dans l'ordre du client.
    globals.set(
        "GetAuctionItemClasses",
        lua.create_function(|lua, ()| {
            let mut vals = Vec::new();
            for c in CLASSES {
                vals.push(LuaValue::String(lua.create_string(c.nom)?));
            }
            Ok(LuaMultiValue::from_vec(vals))
        })?,
    )?;

    // GetAuctionItemSubClasses(classIndex) -> noms des sous-classes.
    globals.set(
        "GetAuctionItemSubClasses",
        lua.create_function(|lua, class_idx: usize| {
            let mut vals = Vec::new();
            for sc in class_idx.checked_sub(1).and_then(|i| CLASSES.get(i)).map_or(&[][..], |c| c.sous_classes) {
                vals.push(LuaValue::String(lua.create_string(sc.nom)?));
            }
            Ok(LuaMultiValue::from_vec(vals))
        })?,
    )?;

    // GetAuctionInvTypes(classIndex, subClassIndex) -> pour chaque type : jeton `INVTYPE_*` (le FrameXML
    // le traduit par `_G[jeton]`), puis 1 s'il s'affiche dans la liste.
    globals.set(
        "GetAuctionInvTypes",
        lua.create_function(|lua, (class_idx, sub_idx): (usize, Option<usize>)| {
            let mut vals = Vec::new();
            let sous = class_idx
                .checked_sub(1)
                .and_then(|i| CLASSES.get(i))
                .zip(sub_idx)
                .and_then(|(c, j)| j.checked_sub(1).and_then(|j| c.sous_classes.get(j)));
            for (jeton, _) in sous.map_or(&[][..], |sc| sc.types) {
                vals.push(LuaValue::String(lua.create_string(*jeton)?));
                vals.push(LuaValue::Integer(1));
            }
            Ok(LuaMultiValue::from_vec(vals))
        })?,
    )?;

    // GameTooltip:SetAuctionItem(type, index)
    if let Ok(infobulle) = globals.get::<LuaTable>("GameTooltip") {
        let st_tt = state.clone();
        infobulle.set(
            "SetAuctionItem",
            lua.create_function(move |lua, (type_str, index): (Option<String>, usize)| {
                let s = st_tt.read();
                let t = type_str.as_deref().unwrap_or("list");
                let items: &Vec<AuctionItemLua> = match t {
                    "owner" => &s.auction_owner_items,
                    "bidder" => &s.auction_bidder_items,
                    _ => &s.auction_items,
                };
                if index > 0 && index <= items.len() {
                    let item = &items[index - 1];
                    let globals = lua.globals();
                    if let Ok(tt) = globals.get::<LuaTable>("GameTooltip") {
                        if let Ok(clear) = tt.get::<LuaFunction>("ClearLines") {
                            let _ = clear.call::<()>(tt.clone());
                        }
                        if let Ok(add) = tt.get::<LuaFunction>("AddLine") {
                            let _ = add.call::<()>((tt.clone(), item.name.clone(), 1.0, 1.0, 1.0));
                        }
                        if let Ok(show) = tt.get::<LuaFunction>("Show") {
                            let _ = show.call::<()>(tt.clone());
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
    use crate::state::AuctionItemLua;

    /// TSK-838 : `CloseAuctionHouse()` demande la fermeture (la fenetre restait ouverte derriere la boite aux lettres).
    #[test]
    fn fermer_l_hotel_demande_la_fermeture_de_la_fenetre() {
        let lua = Lua::new();
        let state = Arc::new(RwLock::new(LuaGameState::default()));
        state.write().current_auctioneer_guid = Some(9);
        register(&lua, state.clone()).unwrap();
        lua.load("CloseAuctionHouse() CloseAuctionHouse()").exec().unwrap();
        let s = state.read();
        assert!(s.hotel_a_fermer && s.current_auctioneer_guid.is_none());
    }

    /// TSK-838 : les champs de niveau arrivent en texte (vide = sans borne), la page d'une recherche et celles
    /// de « mes ventes » et « mes encheres » sont gardees, les surencheres notees puis oubliees a la victoire.
    #[test]
    fn tsk838_niveaux_en_texte_pages_et_surencheres() {
        let lua = Lua::new();
        let state = Arc::new(RwLock::new(LuaGameState::default()));
        register(&lua, state.clone()).unwrap();
        lua.load(r#"QueryAuctionItems("Lin", "", "", 0, 0, 0, 2, nil, -1)"#).exec().unwrap();
        let q = state.write().pending_auction_query.take().unwrap();
        assert_eq!((q.min_level, q.max_level, q.page, q.is_usable, q.quality_index), (0, 0, 2, false, -1));
        lua.load(r#"QueryAuctionItems("", "10", " 20 ", 0, 0, 0, 0, 1, 3)"#).exec().unwrap();
        let q = state.write().pending_auction_query.take().unwrap();
        assert_eq!((q.min_level, q.max_level, q.is_usable, q.quality_index), (10, 20, true, 3));
        lua.load("GetOwnerAuctionItems(1) GetBidderAuctionItems()").exec().unwrap();
        {
            let s = state.read();
            assert_eq!((s.auction_page_owner, s.auction_page_bidder), (1, 0));
            assert!(s.pending_auction_query_owner && s.pending_auction_query_bidder);
        }
        let mut s = state.write();
        noter_surenchere(&mut s, 41, true);
        noter_surenchere(&mut s, 42, true);
        noter_surenchere(&mut s, 41, true);
        assert_eq!(s.auction_surencheres, vec![42, 41]);
        noter_surenchere(&mut s, 42, false);
        assert_eq!(s.auction_surencheres, vec![41]);
        assert_eq!(nombre_saisi(&LuaValue::Number(300.0)), None);
    }

    #[test]
    fn test_auction_api_registration_and_query() {
        let lua = Lua::new();
        let state = Arc::new(RwLock::new(LuaGameState::default()));
        {
            let mut s = state.write();
            s.current_auctioneer_guid = Some(0xCAFE);
            s.auction_items = vec![AuctionItemLua {
                auction_id: 10,
                name: "Épée en cuivre brillante".into(),
                texture: "Interface\\Icons\\inv_sword_04".into(),
                count: 1,
                quality: 2,
                can_use: true,
                level: 10,
                min_bid: 50,
                min_increment: 5,
                buyout_price: 200,
                bid_amount: 50,
                high_bidder: "Arthas".into(),
                high_bidder_is_me: false,
                owner_name: "Uther".into(),
                sale_status: 0,
                item_id: 1234,
                has_all_info: true,
                time_left: 3,
                item_link: "|cff0070dd|Hitem:1234:0:0:0|h[Épée en cuivre brillante]|h|r".into(),
            }];
            s.auction_total_count = 1;
        }

        register(&lua, state.clone()).expect("auction api registration");

        let (batch, total): (u32, u32) = lua.load("return GetNumAuctionItems('list')").eval().unwrap();
        assert_eq!(batch, 1);
        assert_eq!(total, 1);

        let (name, _tex, count, quality, can_use, _lvl, min_bid, _min_inc, buyout): (
            String, String, u32, u32, bool, u32, u32, u32, u32
        ) = lua.load(r#"
            local name, texture, count, quality, canUse, level, minBid, minIncrement, buyoutPrice = GetAuctionItemInfo("list", 1)
            return name, texture, count, quality, canUse, level, minBid, minIncrement, buyoutPrice
        "#).eval().unwrap();

        assert_eq!(name, "Épée en cuivre brillante");
        assert_eq!(count, 1);
        assert_eq!(quality, 2);
        assert!(can_use);
        assert_eq!(min_bid, 50);
        assert_eq!(buyout, 200);

        let time_left: u32 = lua.load("return GetAuctionItemTimeLeft('list', 1)").eval().unwrap();
        assert_eq!(time_left, 3);

        lua.load("PlaceAuctionBid('list', 1, 100)").exec().unwrap();
        assert_eq!(state.read().pending_auction_bid, Some((0xCAFE, 10, 100)));
    }

    /// TSK-661 : la case de vente prend l'objet du curseur, la mise en vente part avec des minutes
    /// (et non 1, 2, 3), et l'absence d'objet rend nil au FrameXML.
    #[test]
    fn la_case_de_vente_et_la_mise_en_vente() {
        use crate::state::ItemData;
        let lua = Lua::new();
        let etat = Arc::new(RwLock::new(LuaGameState::default()));
        register(&lua, etat.clone()).unwrap();
        assert!(lua.load("return GetAuctionSellItemInfo() == nil").eval::<bool>().unwrap());
        {
            let mut s = etat.write();
            s.current_auctioneer_guid = Some(0xF130_0000_1234);
            s.item_prix_vente.insert(117, 100);
            s.bags.insert(0, vec![None, Some(ItemData { id: 117, name: "Tough Jerky".into(), icon: "Interface\\Icons\\X".into(), quality: 1, count: 5, ..Default::default() })]);
            s.cursor_bag_slot = Some((0, 2));
        }
        lua.load("ClickAuctionSellItemButton()").exec().unwrap();
        assert_eq!(etat.read().cursor_bag_slot, None);
        let infos: String = lua.load("local n,t,c,q,u,p,pu,pm,tot = GetAuctionSellItemInfo() return n..'|'..c..'|'..p..'|'..pu..'|'..pm..'|'..tot").eval().unwrap();
        assert_eq!(infos, "Tough Jerky|5|500|100|5|5");
        // 15 % de 5 x 100 cuivres = 75 pour 12 h, 150 pour 24 h, 300 pour 48 h (jamais sous 100).
        assert_eq!(lua.load("return CalculateAuctionDeposit(1, 5)").eval::<u32>().unwrap(), 100);
        assert_eq!(lua.load("return CalculateAuctionDeposit(2, 5)").eval::<u32>().unwrap(), 150);
        assert_eq!(lua.load("return CalculateAuctionDeposit(3, 5)").eval::<u32>().unwrap(), 300);
        lua.load("StartAuction(500, 900, 3, 5, 1)").exec().unwrap();
        let v = etat.read().pending_auction_sell.clone().unwrap();
        assert_eq!((v.sac, v.emplacement, v.pile, v.piles, v.mise, v.rachat, v.minutes), (0, 2, 5, 1, 500, 900, 2880));
        lua.load("ClickAuctionSellItemButton()").exec().unwrap();
        assert!(etat.read().auction_sell_item.is_none());
    }

    /// TSK-661 : les criteres du FrameXML se rangent principal en premier, et trient « mes ventes ».
    #[test]
    fn le_tri_pose_le_dernier_critere_en_principal() {
        let lua = Lua::new();
        let etat = Arc::new(RwLock::new(LuaGameState::default()));
        register(&lua, etat.clone()).unwrap();
        lua.load("SortAuctionClearSort('owner') SortAuctionSetSort('owner','quality',false) SortAuctionSetSort('owner','name',true)").exec().unwrap();
        assert_eq!(lua.load("local c,r = GetAuctionSort('owner',1) return c..tostring(r)").eval::<String>().unwrap(), "nametrue");
        assert!(lua.load("return GetAuctionSort('owner',3) == nil").eval::<bool>().unwrap());
        let v = |nom: &str, q: u32| AuctionItemLua { name: nom.into(), quality: q, ..Default::default() };
        etat.write().auction_owner_items = vec![v("A", 1), v("C", 1), v("B", 3)];
        lua.load("SortAuctionApplySort('owner')").exec().unwrap();
        let noms: Vec<String> = etat.read().auction_owner_items.iter().map(|i| i.name.clone()).collect();
        assert_eq!(noms, ["C", "B", "A"], "nom decroissant");
        assert_eq!(critere_serveur("duration"), Some(3));
        // Caution : 5 % (maisons de faction) ou 25 % (Blackwater) x 3, par tranche de 12 h.
        assert_eq!(caution(10_000, 20, 1, 5), 30_000);
        assert_eq!(caution(10_000, 20, 4, 5), 120_000);
        assert_eq!(caution(10_000, 20, 1, pourcentage_de_caution(7)), 150_000);
        assert_eq!(caution(0, 20, 4, 5), 100);
        assert_eq!(caution(1, 1, 1, 5), 100);
    }
}
