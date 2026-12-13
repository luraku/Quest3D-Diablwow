//! TSK-661 -- Categories de l'hotel des ventes : ce que `GetAuctionItemClasses` & co. montrent au
//! FrameXML, et la correspondance avec les identifiants du serveur.
//!
//! Le FrameXML ne manipule que des **indices** dans ces listes (`QueryAuctionItems(..., invType,
//! class, subclass, ...)`) ; AzerothCore, lui, filtre sur `ItemTemplate::Class/SubClass/InventoryType`
//! (`AuctionHouseSearcher.cpp:BuildListAuctionItems`) et attend `0xFFFFFFFF` pour « pas de filtre ».
//! Envoyer l'indice, ou 0 pour « aucun », ne filtrerait pas la bonne chose (0 = Consommable).

/// Valeur serveur d'un filtre absent.
pub const SANS_FILTRE: u32 = 0xFFFF_FFFF;

/// `(jeton INVTYPE_*, InventoryType serveur)`.
pub type TypeEquipement = (&'static str, u32);

pub struct SousClasse {
    pub id: u32,
    pub nom: &'static str,
    pub types: &'static [TypeEquipement],
}

pub struct Classe {
    pub id: u32,
    pub nom: &'static str,
    pub sous_classes: &'static [SousClasse],
}

const fn s(id: u32, nom: &'static str) -> SousClasse {
    SousClasse { id, nom, types: &[] }
}

const TISSU: &[TypeEquipement] = &[
    ("INVTYPE_HEAD", 1), ("INVTYPE_SHOULDER", 3), ("INVTYPE_CHEST", 5), ("INVTYPE_WAIST", 6),
    ("INVTYPE_LEGS", 7), ("INVTYPE_FEET", 8), ("INVTYPE_WRIST", 9), ("INVTYPE_HAND", 10), ("INVTYPE_CLOAK", 16),
];
const ARMURE: &[TypeEquipement] = &[
    ("INVTYPE_HEAD", 1), ("INVTYPE_SHOULDER", 3), ("INVTYPE_CHEST", 5), ("INVTYPE_WAIST", 6),
    ("INVTYPE_LEGS", 7), ("INVTYPE_FEET", 8), ("INVTYPE_WRIST", 9), ("INVTYPE_HAND", 10),
];
const DIVERS_ARMURE: &[TypeEquipement] = &[
    ("INVTYPE_NECK", 2), ("INVTYPE_BODY", 4), ("INVTYPE_FINGER", 11), ("INVTYPE_TRINKET", 12),
    ("INVTYPE_HOLDABLE", 23), ("INVTYPE_TABARD", 19),
];

pub static CLASSES: &[Classe] = &[
    Classe { id: 2, nom: "Weapon", sous_classes: &[
        s(0, "One-Handed Axes"), s(1, "Two-Handed Axes"), s(2, "Bows"), s(3, "Guns"), s(4, "One-Handed Maces"),
        s(5, "Two-Handed Maces"), s(6, "Polearms"), s(7, "One-Handed Swords"), s(8, "Two-Handed Swords"),
        s(10, "Staves"), s(13, "Fist Weapons"), s(14, "Miscellaneous"), s(15, "Daggers"), s(16, "Thrown"),
        s(18, "Crossbows"), s(19, "Wands"), s(20, "Fishing Poles"),
    ] },
    Classe { id: 4, nom: "Armor", sous_classes: &[
        SousClasse { id: 0, nom: "Miscellaneous", types: DIVERS_ARMURE },
        SousClasse { id: 1, nom: "Cloth", types: TISSU },
        SousClasse { id: 2, nom: "Leather", types: ARMURE },
        SousClasse { id: 3, nom: "Mail", types: ARMURE },
        SousClasse { id: 4, nom: "Plate", types: ARMURE },
        s(6, "Shields"), s(7, "Librams"), s(8, "Idols"), s(9, "Totems"), s(10, "Sigils"),
    ] },
    Classe { id: 1, nom: "Container", sous_classes: &[
        s(0, "Bag"), s(1, "Soul Bag"), s(2, "Herb Bag"), s(3, "Enchanting Bag"), s(4, "Engineering Bag"),
        s(5, "Gem Bag"), s(6, "Mining Bag"), s(7, "Leatherworking Bag"), s(8, "Inscription Bag"),
    ] },
    Classe { id: 0, nom: "Consumable", sous_classes: &[
        s(5, "Food & Drink"), s(1, "Potion"), s(2, "Elixir"), s(3, "Flask"), s(7, "Bandage"),
        s(6, "Item Enhancement"), s(4, "Scroll"), s(8, "Other"),
    ] },
    Classe { id: 16, nom: "Glyph", sous_classes: &[
        s(1, "Warrior"), s(2, "Paladin"), s(3, "Hunter"), s(4, "Rogue"), s(5, "Priest"),
        s(6, "Death Knight"), s(7, "Shaman"), s(8, "Mage"), s(9, "Warlock"), s(11, "Druid"),
    ] },
    Classe { id: 7, nom: "Trade Goods", sous_classes: &[
        s(10, "Elemental"), s(5, "Cloth"), s(6, "Leather"), s(7, "Metal & Stone"), s(8, "Meat"), s(9, "Herb"),
        s(12, "Enchanting"), s(18, "Jewelcrafting"), s(1, "Parts"), s(3, "Devices"), s(2, "Explosives"),
        s(13, "Materials"), s(11, "Other"), s(14, "Item Enchantment"),
    ] },
    Classe { id: 6, nom: "Projectile", sous_classes: &[s(2, "Arrow"), s(3, "Bullet")] },
    Classe { id: 11, nom: "Quiver", sous_classes: &[s(2, "Quiver"), s(3, "Ammo Pouch")] },
    Classe { id: 9, nom: "Recipe", sous_classes: &[
        s(0, "Book"), s(1, "Leatherworking"), s(2, "Tailoring"), s(3, "Engineering"), s(4, "Blacksmithing"),
        s(5, "Cooking"), s(6, "Alchemy"), s(7, "First Aid"), s(8, "Enchanting"), s(9, "Fishing"),
        s(10, "Jewelcrafting"), s(11, "Inscription"),
    ] },
    Classe { id: 3, nom: "Gem", sous_classes: &[
        s(0, "Red"), s(1, "Blue"), s(2, "Yellow"), s(3, "Purple"), s(4, "Green"), s(5, "Orange"),
        s(6, "Meta"), s(7, "Simple"), s(8, "Prismatic"),
    ] },
    Classe { id: 15, nom: "Miscellaneous", sous_classes: &[
        s(0, "Junk"), s(1, "Reagent"), s(2, "Pet"), s(3, "Holiday"), s(4, "Other"), s(5, "Mount"),
    ] },
    Classe { id: 12, nom: "Quest", sous_classes: &[] },
];

/// Indices 1-based du FrameXML -> `(classe, sous-classe, type d'equipement)` du serveur.
/// Un indice absent, ou hors liste, donne `SANS_FILTRE`.
pub fn ids_serveur(classe: Option<u32>, sous_classe: Option<u32>, type_equipement: Option<u32>) -> (u32, u32, u32) {
    let c = classe.and_then(|i| i.checked_sub(1)).and_then(|i| CLASSES.get(i as usize));
    let sc = c.zip(sous_classe).and_then(|(c, i)| i.checked_sub(1).and_then(|i| c.sous_classes.get(i as usize)));
    let t = sc.zip(type_equipement).and_then(|(sc, i)| i.checked_sub(1).and_then(|i| sc.types.get(i as usize)));
    (c.map_or(SANS_FILTRE, |c| c.id), sc.map_or(SANS_FILTRE, |s| s.id), t.map_or(SANS_FILTRE, |t| t.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_indice_devient_l_identifiant_du_serveur() {
        // Arme (1) -> classe 2 ; Epees a deux mains (9e) -> sous-classe 8.
        assert_eq!(ids_serveur(Some(1), Some(9), None), (2, 8, SANS_FILTRE));
        // Armure (2) > Plaques (5) > Torse (3e) : classe 4, sous-classe 4, InventoryType 5.
        assert_eq!(ids_serveur(Some(2), Some(5), Some(3)), (4, 4, 5));
        // Consommable est la classe 0 du serveur : l'indice 4 ne doit pas etre confondu avec « aucun ».
        assert_eq!(ids_serveur(Some(4), None, None), (0, SANS_FILTRE, SANS_FILTRE));
        assert_eq!(ids_serveur(None, None, None), (SANS_FILTRE, SANS_FILTRE, SANS_FILTRE));
        assert_eq!(ids_serveur(Some(99), Some(1), None).0, SANS_FILTRE);
    }
}
