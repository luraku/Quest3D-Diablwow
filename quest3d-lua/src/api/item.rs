//! Bindings de l'API Blizzard Item* et Container* (GetContainerNumSlots, GetContainerItemInfo, PickupContainerItem, etc.)
//! Conforme à DEC-028 / Lot L3 (TSK-517).

use std::sync::Arc;
use parking_lot::RwLock;
use mlua::prelude::*;
use crate::state::{ItemData, LuaGameState};

/// Les emplacements d'equipement sont numerotes a partir de 1 par le
/// FrameXML (`INVSLOT_HEAD = 1`, `INVSLOT_TABARD = 19`) et a partir de 0 dans
/// l'etat. Hors de cette plage, il n'y a pas d'equipement : les sacs (20 a 23)
/// et le curseur passent par d'autres chemins.
fn equipement<'a>(etat: &'a LuaGameState, unit: &str, slot_id: u32) -> Option<&'a ItemData> {
    // TSK-545 : les 28 cases de la banque sont les emplacements d'inventaire
    // 40 a 67 (`BankButtonIDToInvSlotID`) ; `BankFrameItemButton_Update` lit
    // leur icone par `GetInventoryItemTexture`. Elles vivent dans la banque.
    if (40..=67).contains(&slot_id) && (unit == "player" || unit.is_empty()) {
        return etat
            .bags
            .get(&crate::state::SAC_BANQUE)
            .and_then(|cases| cases.get((slot_id - 40) as usize))
            .and_then(|case| case.as_ref());
    }
    // TSK-589 : les emplacements de sacs (20..23, 68..74) portent l'objet sac lui-meme.
    if let Some((_, conteneur)) = sac_de_l_emplacement(slot_id) {
        return (unit == "player" || unit.is_empty()).then(|| etat.sacs_portes.get(&conteneur)).flatten();
    }
    if !(1..=19).contains(&slot_id) {
        return None;
    }
    let idx = (slot_id - 1) as usize;
    if unit != "player" && !unit.is_empty() {
        etat.inspect.equipment.get(idx).and_then(|item| item.as_ref())
    } else {
        etat.equipment.get(idx).and_then(|item| item.as_ref())
    }
}

/// Emplacement d'inventaire d'un sac -> (index d'equipement, conteneur).
/// Les quatre sacs du personnage sont les emplacements 20 a 23 (conteneurs 1
/// a 4) ; TSK-545 : les sept sacs de banque, 68 a 74 (conteneurs 5 a 11). Le
/// reseau les place en `19 + index` du sac 255 : 19..22, puis 67..73.
pub(crate) fn sac_de_l_emplacement(inventory_slot: u32) -> Option<(u32, u32)> {
    match inventory_slot {
        20..=23 => Some((inventory_slot - 20, inventory_slot - 19)),
        68..=74 => Some((inventory_slot - 20, inventory_slot - 63)),
        _ => None,
    }
}

/// Identifiant et texture de fond de chaque emplacement d'inventaire, tels que
/// le client les rend a `GetInventorySlotInfo`.
///
/// Le nom de la texture **ne se deduit pas** du nom de l'emplacement : six
/// d'entre eux ne suivent pas la regle. Le poignet dit `Wrists`, les deux
/// anneaux et les deux bijoux partagent une texture sans chiffre, et le dos
/// reutilise celle du torse. Fabriquer le nom par concatenation donnait donc
/// quatre fichiers inexistants (`...-Finger0`, `-Finger1`, `-Trinket0`,
/// `-Trinket1`) plus `-Wrist` et `-Back` : six emplacements vides sur dix-neuf
/// tombaient sur le repli du rendu (TSK-542).
///
/// Table verifiee de deux cotes : presence reelle des fichiers dans l'archive
/// du client, et `lua_inventory_api.cpp` de WoWee, qui porte la meme.
pub const EMPLACEMENTS_DINVENTAIRE: &[(&str, u32, &str)] = &[
    // L'emplacement de munitions porte l'identifiant 0 dans 3.3.5. Son absence
    // faisait echouer `SetID(nil)` dans `PaperDollItemSlotButton_OnLoad`, donc
    // l'`OnLoad` de `CharacterAmmoSlot` tout entier (TSK-542).
    ("ammo", 0, r"Interface\PaperDoll\UI-PaperDoll-Slot-Ammo"),
    ("head", 1, r"Interface\PaperDoll\UI-PaperDoll-Slot-Head"),
    ("helm", 1, r"Interface\PaperDoll\UI-PaperDoll-Slot-Head"),
    ("neck", 2, r"Interface\PaperDoll\UI-PaperDoll-Slot-Neck"),
    ("shoulder", 3, r"Interface\PaperDoll\UI-PaperDoll-Slot-Shoulder"),
    ("shirt", 4, r"Interface\PaperDoll\UI-PaperDoll-Slot-Shirt"),
    ("chest", 5, r"Interface\PaperDoll\UI-PaperDoll-Slot-Chest"),
    ("waist", 6, r"Interface\PaperDoll\UI-PaperDoll-Slot-Waist"),
    ("legs", 7, r"Interface\PaperDoll\UI-PaperDoll-Slot-Legs"),
    ("feet", 8, r"Interface\PaperDoll\UI-PaperDoll-Slot-Feet"),
    ("wrist", 9, r"Interface\PaperDoll\UI-PaperDoll-Slot-Wrists"),
    ("hands", 10, r"Interface\PaperDoll\UI-PaperDoll-Slot-Hands"),
    ("finger0", 11, r"Interface\PaperDoll\UI-PaperDoll-Slot-Finger"),
    ("finger1", 12, r"Interface\PaperDoll\UI-PaperDoll-Slot-Finger"),
    ("trinket0", 13, r"Interface\PaperDoll\UI-PaperDoll-Slot-Trinket"),
    ("trinket1", 14, r"Interface\PaperDoll\UI-PaperDoll-Slot-Trinket"),
    ("back", 15, r"Interface\PaperDoll\UI-PaperDoll-Slot-Chest"),
    ("mainhand", 16, r"Interface\PaperDoll\UI-PaperDoll-Slot-MainHand"),
    (
        "secondaryhand",
        17,
        r"Interface\PaperDoll\UI-PaperDoll-Slot-SecondaryHand",
    ),
    ("ranged", 18, r"Interface\PaperDoll\UI-PaperDoll-Slot-Ranged"),
    ("tabard", 19, r"Interface\PaperDoll\UI-PaperDoll-Slot-Tabard"),
    // Les quatre emplacements de sacs partagent un seul fond. WoWee leur donne
    // `UI-PaperDoll-Slot-Bag` ; on garde le sac a dos, qui est ce que TSK-578 a
    // qualifie a l'ecran, faute de pouvoir departager les deux hors session.
    ("bag0", 20, r"Interface\Buttons\Button-Backpack-Up"),
    ("bag1", 21, r"Interface\Buttons\Button-Backpack-Up"),
    ("bag2", 22, r"Interface\Buttons\Button-Backpack-Up"),
    ("bag3", 23, r"Interface\Buttons\Button-Backpack-Up"),
    // TSK-545 : `BankFrameItemButton_Update` demande le fond des sept sacs de
    // banque par `GetInventorySlotInfo(strsub("BankFrameBagN", 10))`, soit
    // « Bag1 » a « Bag7 ». Sans les quatre derniers, leurs cases restaient
    // noires quand le client les montre toutes, teintees de rouge tant
    // qu'elles ne sont pas achetees. La banque n'utilise que la texture :
    // son emplacement vient de `BankButtonIDToInvSlotID`.
    ("bag4", 24, r"Interface\Buttons\Button-Backpack-Up"),
    ("bag5", 25, r"Interface\Buttons\Button-Backpack-Up"),
    ("bag6", 26, r"Interface\Buttons\Button-Backpack-Up"),
    ("bag7", 27, r"Interface\Buttons\Button-Backpack-Up"),
];

/// TSK-623 -- premiere case libre des sacs, sac a dos d'abord puis les quatre
/// conteneurs, rendue comme le FrameXML les numerote : `(bag_id, slot_id)`,
/// `slot_id` a partir de 1.
///
/// Une piece retiree doit aller quelque part : sans case libre il n'y a pas de
/// destination a nommer, donc aucune commande a envoyer. Le refus ne vient pas
/// d'une regle devinee cote client, il vient de la forme de la commande.
fn premiere_case_libre(etat: &LuaGameState) -> Option<(u32, u32)> {
    (0..=4).find_map(|bag_id| {
        etat.bags.get(&bag_id).and_then(|cases| {
            cases
                .iter()
                .position(|case| case.is_none())
                .map(|idx| (bag_id, idx as u32 + 1))
        })
    })
}

/// TSK-632 -- les libelles que `GetItemInfo` rend en enUS. Une categorie
/// inconnue rend la chaine vide plutot qu'un nom plausible : le FrameXML
/// compare ces chaines, et une categorie inventee l'envoie sur la mauvaise
/// branche sans jamais le signaler.
fn classe_d_objet(class: u32) -> String {
    match class {
        0 => "Consumable",
        1 => "Container",
        2 => "Weapon",
        3 => "Gem",
        4 => "Armor",
        5 => "Reagent",
        6 => "Projectile",
        7 => "Trade Goods",
        9 => "Recipe",
        11 => "Quiver",
        12 => "Quest",
        13 => "Key",
        15 => "Miscellaneous",
        16 => "Glyph",
        _ => "",
    }
    .to_string()
}

fn sous_classe_d_objet(class: u32, subclass: u32) -> String {
    let nom = match (class, subclass) {
        (2, 0) => "One-Handed Axes",
        (2, 1) => "Two-Handed Axes",
        (2, 2) => "Bows",
        (2, 3) => "Guns",
        (2, 4) => "One-Handed Maces",
        (2, 5) => "Two-Handed Maces",
        (2, 6) => "Polearms",
        (2, 7) => "One-Handed Swords",
        (2, 8) => "Two-Handed Swords",
        (2, 10) => "Staves",
        (2, 13) => "Fist Weapons",
        (2, 15) => "Daggers",
        (2, 16) => "Thrown",
        (2, 18) => "Crossbows",
        (2, 19) => "Wands",
        (2, 20) => "Fishing Poles",
        (4, 0) => "Miscellaneous",
        (4, 1) => "Cloth",
        (4, 2) => "Leather",
        (4, 3) => "Mail",
        (4, 4) => "Plate",
        (4, 6) => "Shields",
        _ => "",
    };
    nom.to_string()
}

fn emplacement_d_equipement(inventory_type: u32) -> String {
    let nom = match inventory_type {
        1 => "INVTYPE_HEAD",
        2 => "INVTYPE_NECK",
        3 => "INVTYPE_SHOULDER",
        4 => "INVTYPE_BODY",
        5 => "INVTYPE_CHEST",
        6 => "INVTYPE_WAIST",
        7 => "INVTYPE_LEGS",
        8 => "INVTYPE_FEET",
        9 => "INVTYPE_WRIST",
        10 => "INVTYPE_HAND",
        11 => "INVTYPE_FINGER",
        12 => "INVTYPE_TRINKET",
        13 => "INVTYPE_WEAPON",
        14 => "INVTYPE_SHIELD",
        15 => "INVTYPE_RANGED",
        16 => "INVTYPE_CLOAK",
        17 => "INVTYPE_2HWEAPON",
        18 => "INVTYPE_BAG",
        19 => "INVTYPE_TABARD",
        20 => "INVTYPE_ROBE",
        21 => "INVTYPE_WEAPONMAINHAND",
        22 => "INVTYPE_WEAPONOFFHAND",
        23 => "INVTYPE_HOLDABLE",
        24 => "INVTYPE_AMMO",
        25 => "INVTYPE_THROWN",
        26 => "INVTYPE_RANGEDRIGHT",
        28 => "INVTYPE_RELIC",
        _ => "",
    };
    nom.to_string()
}

pub fn emplacement_dinventaire(cle: &str) -> Option<(u32, &'static str)> {
    EMPLACEMENTS_DINVENTAIRE
        .iter()
        .find(|(nom, _, _)| *nom == cle)
        .map(|(_, id, texture)| (*id, *texture))
}

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let globals = lua.globals();

    // 0. GetInventorySlotInfo(slotName) -> slotId, textureName, checkRelic
    //
    // TSK-578 : appelée par `PaperDollItemSlotButton_OnLoad`, donc par l'`OnLoad`
    // de chaque emplacement de sac (`CharacterBag0Slot`..`3`). Sans elle, ces
    // boutons n'obtenaient ni identifiant d'emplacement ni texture de fond, et
    // ne pouvaient donc pas accueillir un sac déposé.
    globals.set(
        "GetInventorySlotInfo",
        lua.create_function(|_, slot_name: String| {
            let key = slot_name.trim_end_matches("Slot").to_ascii_lowercase();
            match emplacement_dinventaire(&key) {
                Some((id, texture)) => Ok((Some(id), Some(texture.to_string()), Some(false))),
                None => Ok((None, None, Some(false))),
            }
        })?,
    )?;

    // 0b. Famille GetInventoryItem* — emplacements équipés
    //
    // TSK-578 : `PaperDollItemSlotButton_Update` les appelle à chaque
    // `BAG_UPDATE`, donc à chaque frame via la synchronisation des sacs. Leur
    // absence faisait boucler une erreur Lua et laissait les emplacements de
    // sacs vides.
    //
    // TSK-542 palier C : les emplacements 1 a 19 sont desormais decrits
    // (`LuaGameState::equipment`). Les quatre suivants, 20 a 23, sont les sacs
    // equipes, connus par `bags` seul. Un emplacement vide rend `nil`, et le
    // bouton retombe sur sa texture de fond — ce que fait WoW.
    let st = state.clone();
    globals.set(
        "GetInventoryItemTexture",
        lua.create_function(move |_, (unit, slot_id): (String, u32)| {
            let s = st.read();
            if let Some(objet) = equipement(&s, &unit, slot_id) {
                return Ok(Some(objet.icon.clone()));
            }
            if unit != "player" && !unit.is_empty() {
                return Ok(None::<String>);
            }
            let Some((_, bag_id)) = sac_de_l_emplacement(slot_id) else {
                return Ok(None::<String>);
            };
            // TSK-589 : l'objet sac lui-meme, publie par l'hote (`sacs_portes`), donne son icone.
            if let Some(sac) = s.sacs_portes.get(&bag_id) {
                return Ok(Some(sac.icon.clone()));
            }
            // Repli tant que l'hote ne l'a pas publie : la presence d'un sac
            // par une icone generique.
            Ok(s.bags
                .get(&bag_id)
                .filter(|slots| !slots.is_empty())
                .map(|_| "Interface\\Icons\\INV_Misc_Bag_08".to_string()))
        })?,
    )?;

    // Le compte d'un emplacement équipé est celui de la pile de l'objet porté, non
    // la taille du conteneur : un sac de 16 cases afficherait sinon « 16 » sur son
    // bouton. Rien ne s'empile à l'équipement, d'où 0 — `SetItemButtonCount`
    // masque alors le libellé.
    let st = state.clone();
    globals.set(
        "GetInventoryItemCount",
        lua.create_function(move |_, (unit, slot_id): (String, u32)| {
            let s = st.read();
            Ok(equipement(&s, &unit, slot_id).map(|o| o.count).unwrap_or(0))
        })?,
    )?;

    // GetInventoryItemID(unit, emplacement) -> identifiant de l'objet porte.
    let st = state.clone();
    globals.set(
        "GetInventoryItemID",
        lua.create_function(move |_, (unit, slot_id): (String, u32)| {
            let s = st.read();
            Ok(equipement(&s, &unit, slot_id).map(|objet| objet.id))
        })?,
    )?;

    // GetInventoryItemDurability(emplacement) -> actuelle, maximale. La
    // durabilite n'est pas decodee ; `nil` fait masquer la jauge, alors que
    // zero afficherait un objet casse.
    globals.set(
        "GetInventoryItemDurability",
        lua.create_function(|_, _slot_id: u32| Ok((None::<u32>, None::<u32>)))?,
    )?;

    // TSK-994 : casse = durabilite a zero (`ITEM_FIELD_DURABILITY`).
    let st = state.clone();
    globals.set(
        "GetInventoryItemBroken",
        lua.create_function(move |_, (unit, slot_id): (String, u32)| {
            let s = st.read();
            Ok(equipement(&s, &unit, slot_id).is_some_and(|i| matches!(i.durability, Some((0, max)) if max > 0)))
        })?,
    )?;

    globals.set(
        "GetInventoryItemCooldown",
        lua.create_function(|_, (_unit, _slot_id): (String, u32)| Ok((0.0f32, 0.0f32, 1u32)))?,
    )?;

    let st = state.clone();
    globals.set(
        "GetInventoryItemLink",
        lua.create_function(move |_, (unit, slot_id): (String, u32)| {
            let s = st.read();
            Ok(equipement(&s, &unit, slot_id).map(|item| {
                format!(
                    "|c{:08x}|Hitem:{}:0:0:0:0:0:0:0:80|h[{}]|h|r",
                    match item.quality {
                        0 => 0xff9d9d9du32,
                        1 => 0xffffffffu32,
                        2 => 0xff1eff00u32,
                        3 => 0xff0070ddu32,
                        4 => 0xffa335eeu32,
                        5 => 0xffff8000u32,
                        _ => 0xffffffffu32,
                    },
                    item.id,
                    item.name
                )
            }))
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "GetInventoryItemQuality",
        lua.create_function(move |_, (unit, slot_id): (String, u32)| {
            let s = st.read();
            Ok(equipement(&s, &unit, slot_id).map(|item| item.quality))
        })?,
    )?;

    globals.set(
        "IsInventoryItemLocked",
        lua.create_function(|_, _slot_id: u32| Ok(false))?,
    )?;

    globals.set(
        "GetInventoryAlertStatus",
        lua.create_function(|_, _index: u32| Ok(0u32))?,
    )?;

    globals.set(
        "UnitHasRelicSlot",
        lua.create_function(|_, _unit: String| Ok(false))?,
    )?;

    // GetRepairAllCost() -> coût, réparationPossible
    //
    // TSK-578 : atteinte depuis `PaperDollItemSlotButton_Update`, qui finit par
    // `MerchantFrame_UpdateGuildBankRepair()` sans condition. Quest3D ne simule
    // aucune durabilité : le coût est nul et la réparation impossible, ce qui
    // laisse le bouton de réparation désaturé et désactivé, comme hors marchand.
    // TSK-955 : `GetRepairAllCost` vit dans `api/services.rs`.

    // TSK-739 (retour utilisateur 2026-10-01) : fonction C du client, appelee
    // au survol du portrait d'un sac (`ContainerFramePortraitButton_OnEnter`).
    // Sacs 1 a 4 -> emplacements d'inventaire 20 a 23 ; sacs de banque 5 a 11
    // -> 68 a 74.
    globals.set(
        "ContainerIDToInventoryID",
        lua.create_function(|_, id: i32| Ok(if id <= 4 { id + 19 } else { id + 63 }))?,
    )?;

    // 1. GetContainerNumSlots(bagId) -> number
    let st = state.clone();
    globals.set(
        "GetContainerNumSlots",
        lua.create_function(move |_, bag_id: i32| {
            let bag_id = crate::state::cle_de_sac(bag_id);
            let s = st.read();
            Ok(s.bags.get(&bag_id).map(|slots| slots.len() as u32).unwrap_or(0))
        })?,
    )?;

    // 1b. GetContainerNumFreeSlots(bagId) -> nbCasesLibres, familleDeSac
    //
    // TSK-578 : `MainMenuBarBackpackButton_UpdateFreeSlots` la parcourt sur les
    // cinq conteneurs à chaque `BAG_UPDATE`. Son absence interrompait la
    // synchronisation des sacs plusieurs fois par seconde, et laissait donc le
    // compte de places libres vide sous le sac à dos.
    //
    // La famille est le masque des sacs spécialisés (carquois, sacoche
    // d'enchantement…). Quest3D ne suit pas cette information : 0, soit le sac
    // générique, ce qui est le cas de la quasi-totalité des sacs.
    let st = state.clone();
    globals.set(
        "GetContainerNumFreeSlots",
        lua.create_function(move |_, bag_id: i32| {
            let bag_id = crate::state::cle_de_sac(bag_id);
            let s = st.read();
            let free = s
                .bags
                .get(&bag_id)
                .map(|slots| slots.iter().filter(|slot| slot.is_none()).count() as u32)
                .unwrap_or(0);
            Ok((free, 0u32))
        })?,
    )?;

    // 2. GetContainerItemInfo(bagId, slotId) -> texture, itemCount, locked, quality, readable, lootable, itemLink
    let st = state.clone();
    globals.set(
        "GetContainerItemInfo",
        lua.create_function(move |_, (bag_id, slot_id): (i32, u32)| {
            let bag_id = crate::state::cle_de_sac(bag_id);
            let s = st.read();
            if let Some(slots) = s.bags.get(&bag_id) {
                let idx = (slot_id.saturating_sub(1)) as usize;
                if let Some(Some(item)) = slots.get(idx) {
                    let link = format!("|cffffffff|Hitem:{}:0:0:0:0:0:0:0:0|h[{}]|h|r", item.id, item.name);
                    return Ok((
                        Some(item.icon.clone()),
                        Some(item.count),
                        Some(item.is_locked),
                        Some(item.quality),
                        Some(false),
                        Some(false),
                        Some(link),
                    ));
                }
            }
            Ok((None, None, None, None, None, None, None))
        })?,
    )?;

    // 3. GetContainerItemLink(bagId, slotId) -> itemLink
    let st = state.clone();
    globals.set(
        "GetContainerItemLink",
        lua.create_function(move |_, (bag_id, slot_id): (i32, u32)| {
            let bag_id = crate::state::cle_de_sac(bag_id);
            let s = st.read();
            if let Some(slots) = s.bags.get(&bag_id) {
                let idx = (slot_id.saturating_sub(1)) as usize;
                if let Some(Some(item)) = slots.get(idx) {
                    let link = format!("|cffffffff|Hitem:{}:0:0:0:0:0:0:0:0|h[{}]|h|r", item.id, item.name);
                    return Ok(Some(link));
                }
            }
            Ok(None)
        })?,
    )?;

    // 4. GetContainerItemCooldown(bagId, slotId) -> start, duration, enable
    globals.set(
        "GetContainerItemCooldown",
        {
            let st = state.clone();
            lua.create_function(move |_, (bag_id, slot_id): (i32, u32)| {
                // TSK-781 : la recharge d'un objet est celle de son sort a l'utilisation ;
                // TSK-994 suite : `SMSG_ITEM_COOLDOWN` (par entree) prime sur le gabarit.
                let s = st.read();
                let bag = crate::state::cle_de_sac(bag_id);
                let sort = s
                    .bags
                    .get(&bag)
                    .and_then(|b| b.get((slot_id.saturating_sub(1)) as usize))
                    .and_then(|c| c.as_ref())
                    .map_or(0, |i| s.recharges_par_entree.get(&i.id).copied().filter(|sort| *sort != 0).unwrap_or_else(|| s.item_templates.get(&i.id).map_or(0, |t| t.use_spell)));
                let (debut, duree) = s.recharges.get(&sort).copied().unwrap_or((0.0, 0.0));
                Ok((debut, duree, 1u32))
            })?
        },
    )?;

    // 5. UseContainerItem(bagId, slotId, [target])
    let st = state.clone();
    globals.set(
        "UseContainerItem",
        lua.create_function(move |lua, (bag_id, slot_id, _target): (i32, u32, Option<String>)| {
            let bag_id = crate::state::cle_de_sac(bag_id);
            let mut s = st.write();
            // TSK-807 : un objet cible pendant « Nourrir le familier ».
            if s.nourrissage_attendu {
                s.pending_item_uses.push((bag_id, slot_id));
                return Ok(true);
            }
            // TSK-546 : chez un marchand, le client vend l'objet au lieu de
            // l'utiliser (clic droit sur une case de sac).
            if s.marchand_ouvert && bag_id != crate::state::SAC_BANQUE {
                s.intentions_marchand.push(crate::state::IntentionMarchand::Vendre { sac: bag_id, case: slot_id });
                return Ok(true);
            }
            // TSK-994 suite 2 : une arme ou une armure sans maitrise n'est pas equipee.
            let entree = s.bags.get(&bag_id).and_then(|b| b.get(slot_id.saturating_sub(1) as usize)).and_then(|c| c.as_ref()).map(|i| i.id);
            // TSK-999 : papier cadeau en main -> l'objet clique est emballe.
            if let Some(papier) = s.papier_cadeau.take() {
                if papier != (bag_id, slot_id) && bag_id != crate::state::SAC_BANQUE {
                    s.pending_wrap.push((papier.0, papier.1, bag_id, slot_id));
                }
                return Ok(true);
            }
            if let Some(entree) = entree {
                let gabarit = s.item_templates.get(&entree).cloned();
                // Banque ouverte : clic droit depose l'objet d'un sac a la banque (`CMSG_AUTOBANK_ITEM`),
                // ou ramene dans les sacs un objet de la banque (`CMSG_AUTOSTORE_BANK_ITEM`).
                if s.banque_ouverte {
                    if bag_id == crate::state::SAC_BANQUE || (5..=11).contains(&bag_id) {
                        s.pending_autostore_bank.push((bag_id, slot_id));
                    } else {
                        s.pending_autobank.push((bag_id, slot_id));
                    }
                    return Ok(true);
                }
                // Munitions : le clic droit les choisit (`CMSG_SET_AMMO`), il ne les utilise pas.
                if gabarit.as_ref().is_some_and(|t| t.class == crate::state::CLASSE_PROJECTILE) {
                    s.munitions_a_poser.push(entree);
                    return Ok(true);
                }
                // Papier cadeau : pris en main, l'objet suivant est emballe.
                if gabarit.as_ref().is_some_and(|t| crate::state::est_un_papier_cadeau(&t.name)) {
                    s.papier_cadeau = Some((bag_id, slot_id));
                    return Ok(true);
                }
                // Cadeau emballe ou objet a butin : il s'ouvre (`CMSG_OPEN_ITEM`).
                if crate::state::est_un_cadeau(entree) {
                    s.ouvertures_d_objet.push((bag_id, slot_id));
                    return Ok(true);
                }
            }
            if entree.is_some_and(|e| crate::state::maitrise_manquante(&s, e)) {
                let texte = lua.globals().get::<String>("ERR_PROFICIENCY_NEEDED").unwrap_or_else(|_| "You do not have the required proficiency for that item.".into());
                s.messages_de_champ.push(texte);
                return Ok(false);
            }
            s.pending_item_uses.push((bag_id, slot_id));
            Ok(true)
        })?,
    )?;

    // 6. PickupContainerItem(bagId, slotId) (Drag & Drop / Swap / Split) - TSK-529 / TSK-531 / DEC-030
    let st = state.clone();
    globals.set(
        "PickupContainerItem",
        lua.create_function(move |_, (bag_id, slot_id): (i32, u32)| {
            let bag_id = crate::state::cle_de_sac(bag_id);
            let mut s = st.write();
            // TSK-807 : cliquer l'objet pendant « Nourrir le familier » le choisit, sans le prendre.
            if s.nourrissage_attendu {
                s.pending_item_uses.push((bag_id, slot_id));
                return Ok(());
            }
            // TSK-545 : un objet du coffre de guilde pris en main se retire vers cette case.
            if crate::api::coffre_guilde::retirer_vers_le_sac(&mut s, bag_id, slot_id) {
                return Ok(());
            }
            let idx = (slot_id.saturating_sub(1)) as usize;

            // TSK-622 : une piece portee reposee sur une case de sac est un
            // retrait, pas un deplacement entre conteneurs. Le curseur la lache
            // ici ; le snapshot confirme ne bouge pas, c'est la reponse du
            // serveur qui le fera.
            if let Some(inventory_slot) = s.cursor_equipped_slot.take() {
                s.cursor_item = None;
                s.cursor_split_count = None;
                s.pending_item_unequips.push((inventory_slot, bag_id, slot_id));
                return Ok(());
            }

            if let Some((from_bag, from_slot)) = s.cursor_bag_slot.take() {
                let split_count = s.cursor_split_count.take();
                s.cursor_item = None;
                // Si on repose sur le même slot -> simple annulation de la prise / du fractionnement
                if from_bag == bag_id && from_slot == slot_id {
                    return Ok(());
                }
                // Si c'était un fractionnement (SplitContainerItem) avec quantité définie
                if let Some(count) = split_count {
                    s.pending_item_splits.push((from_bag, from_slot, bag_id, slot_id, count));
                } else {
                    // Dépôt / échange ciblé vers (bag_id, slot_id) -> émission de l'intention réelle sans sentinelle
                    s.pending_item_moves.push((from_bag, from_slot, bag_id, slot_id));
                }
            } else {
                // Prise sur le curseur : on référence la source sans altérer le snapshot confirmé
                s.cursor_split_count = None;
                if let Some(slots) = s.bags.get(&bag_id) {
                    if idx < slots.len() {
                        if let Some(Some(item)) = slots.get(idx) {
                            s.cursor_item = Some(item.clone());
                            s.cursor_bag_slot = Some((bag_id, slot_id));
                        }
                    }
                }
            }
            Ok(())
        })?,
    )?;

    // 6b. PutItemInBag(inventorySlotId) -> l'objet du curseur a-t-il été déposé
    //
    // Appelée par `BagSlotButton_OnClick`, donc par tout clic ou dépôt sur l'un des
    // quatre emplacements de sacs du personnage (identifiants 20 à 23). Son absence
    // rendait le dépôt d'un sac impossible : le gestionnaire s'interrompait dessus.
    //
    // WoW ne documente pas de valeur de retour, mais le FrameXML s'en sert
    // (`if not hadItem then ToggleBag(...) end`) : on renvoie vrai quand le curseur
    // portait bien un objet, ce qui évite d'ouvrir le sac au moment où on l'équipe.
    let st = state.clone();
    globals.set(
        "PutItemInBag",
        lua.create_function(move |_, inventory_slot: u32| {
            let Some((equip_index, _)) = sac_de_l_emplacement(inventory_slot) else {
                return Ok(false);
            };
            let mut s = st.write();
            // Un sac pris sur la barre des sacs va d'un emplacement d'équipement
            // à un autre : c'est un échange, pas un équipement depuis un sac.
            if let Some(from_equip) = s.cursor_equipped_bag.take() {
                s.cursor_item = None;
                s.cursor_split_count = None;
                if from_equip != equip_index {
                    s.pending_bag_swaps.push((from_equip, equip_index));
                }
                return Ok(true);
            }
            let Some((from_bag, from_slot)) = s.cursor_bag_slot.take() else {
                s.cursor_item = None;
                return Ok(false);
            };
            // TSK-999 : un objet qui n'est pas un sac, lache sur un sac, y est range.
            let est_un_sac = s.cursor_item.as_ref().is_none_or(|i| s.item_templates.get(&i.id).is_none_or(|t| t.class == crate::state::CLASSE_CONTENEUR));
            s.cursor_item = None;
            s.cursor_split_count = None;
            if est_un_sac {
                s.pending_bag_equips.push((from_bag, from_slot, equip_index));
            } else {
                s.pending_autostore_bag.push((from_bag, from_slot, equip_index));
            }
            Ok(true)
        })?,
    )?;

    // TSK-999 : EquipCursorItem(inventorySlot) -- l'objet au curseur va a l'emplacement porte
    // demande (`CMSG_AUTOEQUIP_ITEM_SLOT`), par exemple la seconde bague ou le second bijou.
    let st = state.clone();
    globals.set(
        "EquipCursorItem",
        lua.create_function(move |_, inventory_slot: u32| {
            if !(1..=19).contains(&inventory_slot) {
                return Ok(());
            }
            let mut s = st.write();
            if let Some((from_bag, from_slot)) = s.cursor_bag_slot.take() {
                s.cursor_item = None;
                s.cursor_split_count = None;
                s.pending_equip_to_slot.push((from_bag, from_slot, inventory_slot));
            }
            Ok(())
        })?,
    )?;

    // 6b-bis. PickupBagFromSlot(inventorySlotId) : prend un sac équipé sur le curseur
    //
    // TSK-578 : `BagSlotButton_OnDrag` l'appelle sur tout glissement démarré
    // depuis l'un des quatre emplacements de sacs. Son absence interrompait le
    // geste dès son début — l'utilisateur voyait l'icône suivre le curseur sans
    // que rien ne puisse jamais être déposé.
    //
    // Dans WoW, reprendre un sac déjà sur le curseur le repose : c'est pourquoi
    // un curseur déjà chargé annule au lieu de prendre.
    let st = state.clone();
    globals.set(
        "PickupBagFromSlot",
        lua.create_function(move |_, inventory_slot: u32| {
            let Some((equip_index, bag_id)) = sac_de_l_emplacement(inventory_slot) else {
                return Ok(());
            };
            let mut s = st.write();
            if s.cursor_item.is_some() || s.cursor_equipped_bag.is_some() {
                s.cursor_item = None;
                s.cursor_bag_slot = None;
                s.cursor_equipped_bag = None;
                s.cursor_equipped_slot = None;
                s.cursor_split_count = None;
                return Ok(());
            }
            if !s.bags.contains_key(&bag_id) {
                return Ok(());
            }
            s.cursor_equipped_bag = Some(equip_index);
            // TSK-589 : le sac porte lui-meme quand l'hote l'a publie, sinon l'icone generique.
            let sac = s.sacs_portes.get(&bag_id).cloned();
            s.cursor_item = Some(sac.map(|mut sac| { sac.count = 0; sac }).unwrap_or_else(|| crate::state::ItemData {
                id: 0,
                name: format!("Sac {bag_id}"),
                icon: "Interface\\Icons\\INV_Misc_Bag_08".into(),
                quality: 1,
                count: 0,
                is_locked: false,
                ..Default::default()
            }));
            Ok(())
        })?,
    )?;

    // 6b-ter. PickupInventoryItem(inventorySlotId) : prend ou repose une piece
    // d'equipement (TSK-622)
    //
    // `PaperDollItemSlotButton_OnClick` l'appelle sur chaque clic gauche, et le
    // gabarit `PaperDollItemSlotButtonTemplate` renvoie `OnDragStart` comme
    // `OnReceiveDrag` vers ce meme gestionnaire : le glisser-deposer d'une piece
    // portee passe donc entierement par cette fonction. Son absence interrompait
    // le geste des sa premiere ligne.
    //
    // Trois cas, selon ce que porte deja le curseur, comme dans le client :
    // vide, on prend la piece ; un objet de sac, on tente de l'equiper ici ;
    // une autre piece portee, on echange les deux emplacements.
    //
    // Aucun cas ne touche `equipment` : le snapshot reste celui du serveur
    // jusqu'a sa reponse. Aucune legalite n'est jugee ici non plus — le serveur
    // est l'autorite, et le refus revient par lui (TSK-624).
    let st = state.clone();
    globals.set(
        "PickupInventoryItem",
        lua.create_function(move |_, inventory_slot: u32| {
            if !(1..=19).contains(&inventory_slot) {
                return Ok(());
            }
            let mut s = st.write();

            if let Some(from_slot) = s.cursor_equipped_slot.take() {
                s.cursor_item = None;
                s.cursor_split_count = None;
                if from_slot != inventory_slot {
                    s.pending_equip_swaps.push((from_slot, inventory_slot));
                }
                return Ok(());
            }

            if let Some((from_bag, from_slot)) = s.cursor_bag_slot.take() {
                s.cursor_item = None;
                s.cursor_split_count = None;
                s.pending_item_equips.push((from_bag, from_slot, inventory_slot));
                return Ok(());
            }

            // Prise : un emplacement vide ne donne rien a porter.
            if let Some(item) = equipement(&s, "player", inventory_slot).cloned() {
                s.cursor_item = Some(item);
                s.cursor_equipped_slot = Some(inventory_slot);
                s.cursor_split_count = None;
            }
            Ok(())
        })?,
    )?;

    // 6b-quater. UseInventoryItem(inventorySlotId) -> la piece a-t-elle ete rangee
    //
    // TSK-623. C'est la voie authentique du desequipement :
    // `PaperDollItemSlotButton_OnClick` l'appelle sur tout clic qui n'est pas
    // gauche, et c'est elle que le double-clic vient rejoindre. Elle n'etait
    // enregistree nulle part, comme `PickupInventoryItem`.
    //
    // Sans case libre, aucune commande n'est envoyee et le joueur est prevenu.
    // Ce n'est pas une regle de jeu devinee cote client : la commande nomme sa
    // destination, et sans case libre il n'y a pas de destination a nommer.
    let st = state.clone();
    globals.set(
        "UseInventoryItem",
        lua.create_function(move |lua, inventory_slot: u32| {
            if !(1..=19).contains(&inventory_slot) {
                return Ok(false);
            }
            let destination = {
                let s = st.read();
                if equipement(&s, "player", inventory_slot).is_none() {
                    return Ok(false);
                }
                premiere_case_libre(&s)
            };
            let Some((bag_id, slot_id)) = destination else {
                // Le verrou est relache avant d'entrer dans le Lua : le
                // gestionnaire appele pourrait vouloir lire l'etat a son tour.
                let message: String = lua
                    .globals()
                    .get::<String>("ERR_INV_FULL")
                    .unwrap_or_else(|_| "Inventaire plein.".into());
                if let Ok(cadre) = lua.globals().get::<LuaTable>("UIErrorsFrame") {
                    if let Ok(ajouter) = cadre.get::<LuaFunction>("AddMessage") {
                        let _ = ajouter.call::<()>((cadre.clone(), message));
                    }
                }
                return Ok(false);
            };
            st.write()
                .pending_item_unequips
                .push((inventory_slot, bag_id, slot_id));
            Ok(true)
        })?,
    )?;

    // 6c. PutItemInBackpack() -> l'objet du curseur a-t-il été déposé
    //
    // Première chose que fait `BackpackButton_OnClick`, donc tout clic sur le sac
    // à dos de la barre d'action et toute touche qui l'actionne. Son absence
    // interrompait le gestionnaire avant `ToggleBackpack()` : le sac à dos ne
    // s'ouvrait plus du tout.
    //
    // Curseur vide, on rend faux et le FrameXML ouvre le sac — c'est le cas
    // courant. Sinon l'objet va dans la première case libre du sac à dos, comme
    // dans WoW.
    let st = state.clone();
    globals.set(
        "PutItemInBackpack",
        lua.create_function(move |_, ()| {
            let mut s = st.write();
            // TSK-622 : le sac a dos accepte aussi une piece portee, et c'est
            // alors un retrait.
            if let Some(inventory_slot) = s.cursor_equipped_slot {
                let Some(free_slot) = s
                    .bags
                    .get(&0)
                    .and_then(|slots| slots.iter().position(|slot| slot.is_none()))
                    .map(|idx| idx as u32 + 1)
                else {
                    return Ok(false);
                };
                s.cursor_equipped_slot = None;
                s.cursor_item = None;
                s.cursor_split_count = None;
                s.pending_item_unequips.push((inventory_slot, 0, free_slot));
                return Ok(true);
            }
            let Some((from_bag, from_slot)) = s.cursor_bag_slot else {
                return Ok(false);
            };
            let Some(free_slot) = s
                .bags
                .get(&0)
                .and_then(|slots| slots.iter().position(|slot| slot.is_none()))
                .map(|idx| idx as u32 + 1)
            else {
                return Ok(false);
            };
            s.cursor_bag_slot = None;
            s.cursor_item = None;
            s.cursor_split_count = None;
            s.pending_item_moves.push((from_bag, from_slot, 0, free_slot));
            Ok(true)
        })?,
    )?;

    // 7. SplitContainerItem(bagId, slotId, count)
    let st = state.clone();
    globals.set(
        "SplitContainerItem",
        lua.create_function(move |_, (bag_id, slot_id, count): (i32, u32, u32)| {
            let bag_id = crate::state::cle_de_sac(bag_id);
            let mut s = st.write();
            let idx = (slot_id.saturating_sub(1)) as usize;
            if let Some(slots) = s.bags.get(&bag_id) {
                if idx < slots.len() {
                    if let Some(Some(item)) = slots.get(idx) {
                        if item.count >= count && count > 0 {
                            let mut split_item = item.clone();
                            split_item.count = count;
                            s.cursor_item = Some(split_item);
                            s.cursor_bag_slot = Some((bag_id, slot_id));
                            s.cursor_split_count = Some(count);
                        }
                    }
                }
            }
            Ok(())
        })?,
    )?;

    // 8. Cursor utilities
    let st = state.clone();
    globals.set(
        "CursorHasItem",
        lua.create_function(move |_, ()| {
            let s = st.read();
            Ok(s.cursor_item.is_some() || s.cursor_action.is_some() || s.cursor_equipped_slot.is_some())
        })?,
    )?;

    // TSK-747 : `DeleteCursorItem()` -- appelee par la fenetre `DELETE_ITEM` a
    // l'acceptation. Detruit l'objet porte par le curseur (pile entiere, ou la
    // quantite fractionnee si le curseur en porte une) : l'intention part au
    // serveur, et l'objet ne quitte le sac qu'a sa reponse.
    let st = state.clone();
    globals.set(
        "DeleteCursorItem",
        lua.create_function(move |_, ()| {
            let mut s = st.write();
            let compte = s.cursor_split_count.take().unwrap_or(0);
            if let Some((bag, slot)) = s.cursor_bag_slot.take() {
                s.pending_item_destroys.push((bag, slot, compte));
            }
            s.cursor_item = None;
            s.cursor_equipped_bag = None;
            s.cursor_equipped_slot = None;
            s.cursor_action = None;
            Ok(())
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "ClearCursor",
        lua.create_function(move |_, ()| {
            let mut s = st.write();
            s.cursor_item = None;
            s.cursor_bag_slot = None;
            s.cursor_equipped_bag = None;
            s.cursor_equipped_slot = None;
            s.cursor_split_count = None;
            s.cursor_action = None;
            Ok(())
        })?,
    )?;

    let st = state.clone();
    globals.set(
        "ResetCursor",
        lua.create_function(move |_, ()| {
            let mut s = st.write();
            s.cursor_item = None;
            s.cursor_bag_slot = None;
            s.cursor_equipped_bag = None;
            s.cursor_equipped_slot = None;
            s.cursor_split_count = None;
            s.cursor_action = None;
            Ok(())
        })?,
    )?;

    // TSK-636 : le curseur de reparation est-il arme ?
    //
    // `PaperDollItemSlotButton_OnEnter` termine par `InRepairMode()` : absente,
    // elle tuait le gestionnaire de survol a sa derniere ligne, apres que
    // l'infobulle ait deja ete posee. Quest3D n'a pas de curseur de
    // reparation ; la reponse est donc toujours « non ».
    globals.set("InRepairMode", lua.create_function(|_, ()| Ok(false))?)?;

    // 9. GetItemInfo(itemIdOrName)
    //
    // TSK-632 : repond depuis `item_templates`, le modele que le serveur a
    // decrit. Avant, cette fonction rendait « Consumable / Potion » et un
    // niveau d'objet de 1 pour *n'importe quel* identifiant : une reponse
    // fausse, que le FrameXML n'avait aucun moyen de distinguer d'une vraie.
    let st = state.clone();
    globals.set(
        "GetItemInfo",
        lua.create_function(move |_, val: LuaValue| {
            let s = st.read();
            let id = match &val {
                LuaValue::Integer(i) => *i as u32,
                LuaValue::Number(n) => *n as u32,
                LuaValue::String(texte) => {
                    let cherche = texte.to_str()?.to_string();
                    s.item_templates
                        .iter()
                        .find(|(_, t)| t.name == cherche)
                        .map(|(e, _)| *e)
                        .unwrap_or(0)
                }
                _ => 0,
            };
            let Some(modele) = s.item_templates.get(&id) else {
                // Un objet que le serveur n'a pas decrit n'a pas de fiche.
                // Le client vrai rend `nil` aussi, et le FrameXML sait
                // reessayer apres `GET_ITEM_INFO_RECEIVED`.
                return Ok((None, None, None, None, None, None, None, None, None, None, None));
            };
            let couleur = match modele.quality {
                0 => "ff9d9d9d",
                2 => "ff1eff00",
                3 => "ff0070dd",
                4 => "ffa335ee",
                5 => "ffff8000",
                _ => "ffffffff",
            };
            let nom = modele.name.clone();
            let link = format!("|c{couleur}|Hitem:{id}:0:0:0:0:0:0:0:0|h[{nom}]|h|r");
            Ok((
                Some(nom),
                Some(link),
                Some(modele.quality),
                modele.item_level,
                modele.required_level,
                Some(classe_d_objet(modele.class)),
                Some(sous_classe_d_objet(modele.class, modele.subclass)),
                Some(1u32),
                Some(emplacement_d_equipement(modele.inventory_type)),
                Some(modele.icon.clone()),
                None::<u32>,
            ))
        })?,
    )?;

    // 10. GetContainerItemQuestInfo(bagId, slotId) -> isQuestItem, questId, isActive
    globals.set(
        "GetContainerItemQuestInfo",
        lua.create_function(|_, (_bag_id, _slot_id): (i32, u32)| {
            Ok((false, None::<u32>, None::<bool>))
        })?,
    )?;

    // 11. GetBagName(bagId) -> string
    let st = state.clone();
    globals.set(
        "GetBagName",
        lua.create_function(move |_, bag_id: i32| {
            let bag_id = crate::state::cle_de_sac(bag_id);
            let s = st.read();
            if bag_id == 0 {
                Ok("Sac à dos".to_string())
            } else if let Some(slots) = s.bags.get(&bag_id) {
                Ok(format!("Sac {} ({} emplacements)", bag_id, slots.len()))
            } else {
                Ok(format!("Sac {}", bag_id))
            }
        })?,
    )?;

    // 12. SetBagPortraitTexture(texture, bagId)
    globals.set(
        "SetBagPortraitTexture",
        lua.create_function(|_, (_tex, _bag_id): (LuaValue, i32)| {
            Ok(())
        })?,
    )?;

    // 13. SetItemButtonQuality(button, quality)
    globals.set(
        "SetItemButtonQuality",
        lua.create_function(|_, (_button, _quality): (LuaValue, Option<u32>)| {
            Ok(())
        })?,
    )?;

    // 14. SetPortraitToTexture(texture, path)
    globals.set(
        "SetPortraitToTexture",
        lua.create_function(|_, (_tex, _path): (LuaValue, String)| {
            Ok(())
        })?,
    )?;

    // 15. GetCursorMoney / CursorHasMoney
    globals.set(
        "GetCursorMoney",
        lua.create_function(|_, ()| Ok(0u32))?,
    )?;
    globals.set(
        "CursorHasMoney",
        lua.create_function(|_, ()| Ok(false))?,
    )?;
    globals.set(
        "GetPlayerTradeMoney",
        lua.create_function(|_, ()| Ok(0u32))?,
    )?;
    globals.set(
        "GetTargetTradeMoney",
        lua.create_function(|_, ()| Ok(0u32))?,
    )?;
    globals.set(
        "GetSendMailMoney",
        lua.create_function(|_, ()| Ok(0u32))?,
    )?;
    globals.set(
        "PickupPlayerMoney",
        lua.create_function(|_, _amount: u32| Ok(()))?,
    )?;
    globals.set(
        "DropCursorMoney",
        lua.create_function(|_, ()| Ok(()))?,
    )?;

    // HasKey() -> boolean
    //
    // TSK-586 : `BagSlotButton_UpdateChecked` interroge le trousseau a chaque
    // `BAG_UPDATE`. Quest3D ne lit pas le conteneur -2 : aucun trousseau n'est
    // equipe, et le bouton du trousseau reste masque comme chez un personnage
    // qui n'en a pas.
    globals.set("HasKey", lua.create_function(|_, ()| Ok(false))?)?;

    // GetItemQualityColor(quality) -> r, g, b, hexCode
    //
    // Table fixe du client 3.3.5 : ces six couleurs ne dependent d'aucun etat de
    // jeu, elles sont gravees dans l'executable. Hors bornes, le client renvoie
    // le gris de la qualite 0.
    globals.set(
        "GetItemQualityColor",
        lua.create_function(|_, quality: i32| {
            let (r, g, b, hex) = match quality {
                1 => (1.00, 1.00, 1.00, "ffffffff"),
                2 => (0.12, 1.00, 0.00, "ff1eff00"),
                3 => (0.00, 0.44, 0.87, "ff0070dd"),
                4 => (0.64, 0.21, 0.93, "ffa335ee"),
                5 => (1.00, 0.50, 0.00, "ffff8000"),
                6 => (0.90, 0.80, 0.50, "ffe6cc80"),
                7 => (0.90, 0.80, 0.50, "ffe6cc80"),
                _ => (0.62, 0.62, 0.62, "ff9d9d9d"),
            };
            Ok((r, g, b, hex.to_string()))
        })?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tsk542_textures_des_emplacements_vides {
    use super::*;

    /// Les six noms que la concatenation fabriquait et qui n'existent pas dans
    /// le client. Les avoir en dur ici est le fond du test : si quelqu'un
    /// revient a une regle deduite du nom de l'emplacement, ces six-la
    /// reapparaissent et le test tombe.
    #[test]
    fn aucun_emplacement_ne_demande_un_nom_fabrique_par_concatenation() {
        for (cle, _, texture) in EMPLACEMENTS_DINVENTAIRE {
            let deduit = format!(
                r"Interface\PaperDoll\UI-PaperDoll-Slot-{}{}",
                cle[..1].to_ascii_uppercase(),
                &cle[1..]
            );
            let inexistants = [
                r"UI-PaperDoll-Slot-Finger0",
                r"UI-PaperDoll-Slot-Finger1",
                r"UI-PaperDoll-Slot-Trinket0",
                r"UI-PaperDoll-Slot-Trinket1",
                r"UI-PaperDoll-Slot-Wrist",
                r"UI-PaperDoll-Slot-Back",
            ];
            for absent in inexistants {
                assert!(
                    !texture.ends_with(absent),
                    "{cle} demande {texture}, qui n'existe pas dans le client (deduit : {deduit})"
                );
            }
        }
    }

    /// Les six exceptions, nommees une a une : c'est la liste que WoWee porte
    /// aussi, et chacune correspond a un fichier present dans l'archive.
    #[test]
    fn les_six_exceptions_au_nommage_sont_celles_du_client() {
        let attendu = [
            ("wrist", r"Interface\PaperDoll\UI-PaperDoll-Slot-Wrists"),
            ("finger0", r"Interface\PaperDoll\UI-PaperDoll-Slot-Finger"),
            ("finger1", r"Interface\PaperDoll\UI-PaperDoll-Slot-Finger"),
            ("trinket0", r"Interface\PaperDoll\UI-PaperDoll-Slot-Trinket"),
            ("trinket1", r"Interface\PaperDoll\UI-PaperDoll-Slot-Trinket"),
            // Le dos n'a pas de texture propre : le client lui prete celle du torse.
            ("back", r"Interface\PaperDoll\UI-PaperDoll-Slot-Chest"),
        ];
        for (cle, texture) in attendu {
            assert_eq!(emplacement_dinventaire(cle).unwrap().1, texture, "{cle}");
        }
    }

    /// Les identifiants ne doivent pas bouger en meme temps que les textures :
    /// ils indexent `LuaGameState::equipment`.
    #[test]
    fn les_identifiants_couvrent_les_munitions_l_equipement_et_les_sacs() {
        assert_eq!(emplacement_dinventaire("ammo").unwrap().0, 0);
        assert_eq!(emplacement_dinventaire("head").unwrap().0, 1);
        assert_eq!(emplacement_dinventaire("tabard").unwrap().0, 19);
        assert_eq!(emplacement_dinventaire("bag3").unwrap().0, 23);
        assert!(emplacement_dinventaire("nimportequoi").is_none());
        let ids: Vec<u32> = (0..=23).collect();
        for id in ids {
            assert!(
                EMPLACEMENTS_DINVENTAIRE.iter().any(|(_, i, _)| *i == id),
                "aucun emplacement ne porte l'identifiant {id}"
            );
        }
    }

    #[test]
    fn tsk739_les_sacs_se_convertissent_en_emplacements_d_inventaire() {
        let lua = Lua::new();
        let state = Arc::new(RwLock::new(LuaGameState::default()));
        register(&lua, state).unwrap();
        let v: (i32, i32, i32, i32) = lua
            .load("return ContainerIDToInventoryID(1), ContainerIDToInventoryID(4), ContainerIDToInventoryID(5), ContainerIDToInventoryID(11)")
            .eval()
            .unwrap();
        assert_eq!(v, (20, 23, 68, 74));
    }

    /// TSK-747 : `DeleteCursorItem` pose une intention de destruction pour
    /// l'objet porte (pile entiere = 0, ou la quantite fractionnee) et vide le
    /// curseur ; sans objet porte, aucune intention.
    #[test]
    fn tsk747_delete_cursor_item_pose_l_intention_et_vide_le_curseur() {
        let lua = Lua::new();
        let state = Arc::new(RwLock::new(LuaGameState::default()));
        register(&lua, state.clone()).unwrap();
        {
            let mut s = state.write();
            s.cursor_item = Some(crate::state::ItemData::default());
            s.cursor_bag_slot = Some((0, 5));
        }
        lua.load("DeleteCursorItem()").exec().unwrap();
        {
            let s = state.read();
            assert_eq!(s.pending_item_destroys, vec![(0, 5, 0)], "pile entiere");
            assert!(s.cursor_item.is_none() && s.cursor_bag_slot.is_none(), "curseur vide");
        }
        {
            let mut s = state.write();
            s.pending_item_destroys.clear();
            s.cursor_item = Some(crate::state::ItemData::default());
            s.cursor_bag_slot = Some((1, 2));
            s.cursor_split_count = Some(3);
        }
        lua.load("DeleteCursorItem()").exec().unwrap();
        assert_eq!(state.read().pending_item_destroys, vec![(1, 2, 3)], "quantite fractionnee");
        lua.load("DeleteCursorItem()").exec().unwrap();
        assert_eq!(state.read().pending_item_destroys.len(), 1, "curseur vide : aucune nouvelle intention");
    }
}

#[cfg(test)]
mod tests_tsk589 {
    use crate::state::ItemData;
    use crate::LuaEngine;

    /// L'emplacement de sac montre l'icone du sac porte, l'emplacement vide rien.
    #[test]
    fn l_emplacement_de_sac_montre_le_sac_porte() {
        let e = LuaEngine::new().unwrap();
        {
            let mut s = e.state.write();
            s.bags.insert(1, vec![None; 6]);
            s.bags.insert(2, vec![None; 8]);
            s.sacs_portes.insert(1, ItemData { id: 828, name: "Small Blue Pouch".into(), icon: "Interface\\Icons\\INV_Misc_Bag_10_Blue".into(), quality: 1, count: 1, ..Default::default() });
        }
        let (icone, id, vide): (Option<String>, Option<u32>, Option<String>) = e
            .lua
            .load("return GetInventoryItemTexture('player', 20), GetInventoryItemID('player', 20), GetInventoryItemTexture('player', 22)")
            .eval()
            .unwrap();
        assert_eq!(icone.as_deref(), Some("Interface\\Icons\\INV_Misc_Bag_10_Blue"));
        assert_eq!(id, Some(828));
        assert_eq!(vide, None, "emplacement sans sac : aucune icone d'objet");
        let generique: Option<String> = e.lua.load("return GetInventoryItemTexture('player', 21)").eval().unwrap();
        assert_eq!(generique.as_deref(), Some("Interface\\Icons\\INV_Misc_Bag_08"), "sac pas encore decrit : repli");
        e.lua.load("PickupBagFromSlot(20)").exec().unwrap();
        assert_eq!(e.state.read().cursor_item.as_ref().map(|i| i.icon.clone()).as_deref(), Some("Interface\\Icons\\INV_Misc_Bag_10_Blue"));
    }
}

#[cfg(test)]
mod tests_tsk781 {
    use crate::LuaEngine;
    use crate::state::{ItemData, ItemTemplate};

    /// La recharge d'un objet de sac est celle de son sort a l'utilisation.
    #[test]
    fn la_recharge_de_la_pierre_de_foyer_vient_de_son_sort() {
        let engine = LuaEngine::new().unwrap();
        {
            let mut s = engine.state.write();
            s.bags.insert(0, vec![Some(ItemData { id: 6948, ..Default::default() })]);
            s.item_templates.insert(6948, ItemTemplate { use_spell: 8690, ..Default::default() });
            s.recharges.insert(8690, (100.0, 900.0));
        }
        let (debut, duree, actif): (f64, f64, u32) = engine.lua.load("return GetContainerItemCooldown(0, 1)").eval().unwrap();
        assert_eq!((debut, duree, actif), (100.0, 900.0, 1));
        let (d2, dur2, _): (f64, f64, u32) = engine.lua.load("return GetSpellCooldown(8690)").eval().unwrap();
        assert_eq!((d2, dur2), (100.0, 900.0));
        let (_, rien, _): (f64, f64, u32) = engine.lua.load("return GetContainerItemCooldown(0, 2)").eval().unwrap();
        assert_eq!(rien, 0.0, "case vide : pas de recharge");
    }

    /// TSK-999 : clic droit sur des munitions, un papier cadeau puis sa cible, un cadeau emballe,
    /// un objet pendant que la banque est ouverte ; depot d'un objet ordinaire sur un sac ;
    /// `EquipCursorItem` vers un emplacement precis.
    #[test]
    fn les_gestes_d_inventaire_du_lot_2_partent_en_intentions() {
        let engine = LuaEngine::new().unwrap();
        {
            let mut s = engine.state.write();
            s.bags.insert(0, vec![
                Some(ItemData { id: 2512, ..Default::default() }),
                Some(ItemData { id: 5042, ..Default::default() }),
                Some(ItemData { id: 118, ..Default::default() }),
                Some(ItemData { id: 5043, ..Default::default() }),
            ]);
            s.item_templates.insert(2512, ItemTemplate { class: crate::state::CLASSE_PROJECTILE, ..Default::default() });
            s.item_templates.insert(5042, ItemTemplate { name: "Red Ribboned Wrapping Paper".into(), class: 15, ..Default::default() });
            s.item_templates.insert(118, ItemTemplate { name: "Minor Healing Potion".into(), class: 0, ..Default::default() });
            s.item_templates.insert(5043, ItemTemplate { name: "Gift".into(), class: 15, ..Default::default() });
        }
        engine.lua.load("UseContainerItem(0, 1) UseContainerItem(0, 2) UseContainerItem(0, 3) UseContainerItem(0, 4)").exec().unwrap();
        {
            let s = engine.state.read();
            assert_eq!(s.munitions_a_poser, vec![2512]);
            assert_eq!(s.pending_wrap, vec![(0, 2, 0, 3)]);
            assert!(s.papier_cadeau.is_none(), "le papier est consomme par l'emballage");
            assert_eq!(s.ouvertures_d_objet, vec![(0, 4)]);
            assert!(s.pending_item_uses.is_empty(), "aucun de ces gestes n'est un usage");
        }
        engine.state.write().banque_ouverte = true;
        engine.state.write().bags.insert(crate::state::SAC_BANQUE, vec![Some(ItemData { id: 118, ..Default::default() })]);
        engine.lua.load("UseContainerItem(0, 3) UseContainerItem(-1, 1)").exec().unwrap();
        // TSK-1001 : un objet d'un sac part a la banque, un objet de la banque revient dans les sacs.
        assert_eq!(engine.state.read().pending_autobank, vec![(0, 3)]);
        assert_eq!(engine.state.read().pending_autostore_bank, vec![(crate::state::SAC_BANQUE, 1)]);
        engine.state.write().banque_ouverte = false;
        // Une potion lachee sur l'emplacement du premier sac y est rangee ; un sac y est equipe.
        engine.lua.load("PickupContainerItem(0, 3) PutItemInBag(20)").exec().unwrap();
        assert_eq!(engine.state.read().pending_autostore_bag, vec![(0, 3, 0)]);
        assert!(engine.state.read().pending_bag_equips.is_empty());
        // La bague au curseur va au second doigt (emplacement 12).
        engine.lua.load("PickupContainerItem(0, 1) EquipCursorItem(12)").exec().unwrap();
        let s = engine.state.read();
        assert_eq!(s.pending_equip_to_slot, vec![(0, 1, 12)]);
        assert!(s.cursor_item.is_none() && s.cursor_bag_slot.is_none());
    }

    /// TSK-994 suite 2 : sans la maitrise des epees, l'epee reste dans le sac et le joueur est prevenu.
    #[test]
    fn une_arme_sans_maitrise_n_est_pas_equipee() {
        let engine = LuaEngine::new().unwrap();
        {
            let mut s = engine.state.write();
            s.bags.insert(0, vec![Some(ItemData { id: 25, ..Default::default() }), Some(ItemData { id: 2092, ..Default::default() })]);
            s.item_templates.insert(25, ItemTemplate { class: 2, subclass: 7, inventory_type: 13, ..Default::default() });
            s.item_templates.insert(2092, ItemTemplate { class: 2, subclass: 15, inventory_type: 13, ..Default::default() });
            s.competences_d_objets.insert(2, 1 << 15);
        }
        assert!(!engine.lua.load("return UseContainerItem(0, 1)").eval::<bool>().unwrap(), "epee refusee");
        assert!(engine.lua.load("return UseContainerItem(0, 2)").eval::<bool>().unwrap(), "dague acceptee");
        let s = engine.state.read();
        assert_eq!(s.pending_item_uses, vec![(0, 2)]);
        assert_eq!(s.messages_de_champ.len(), 1);
    }

    /// TSK-994 suite : le sort annonce par `SMSG_ITEM_COOLDOWN` prime sur le sort du gabarit.
    #[test]
    fn la_recharge_annoncee_par_le_serveur_prime_sur_le_gabarit() {
        let engine = LuaEngine::new().unwrap();
        {
            let mut s = engine.state.write();
            s.bags.insert(0, vec![Some(ItemData { id: 4540, ..Default::default() })]);
            s.item_templates.insert(4540, ItemTemplate { use_spell: 433, ..Default::default() });
            s.recharges.insert(433, (10.0, 5.0));
            s.recharges.insert(11, (50.0, 20.0));
            s.recharges_par_entree.insert(4540, 11);
        }
        let (debut, duree, _): (f64, f64, u32) = engine.lua.load("return GetContainerItemCooldown(0, 1)").eval().unwrap();
        assert_eq!((debut, duree), (50.0, 20.0));
    }
}
