//! Codes `SpellCastResult` du serveur (AzerothCore `enuminfo_SharedDefines.cpp`) -> nom de la chaine globale du client (`SPELL_FAILED_*`) pour le texte rouge « UIErrorsFrame » (TSK-801 C03).

pub const ECHECS_DE_SORT: &[(u8, &str)] = &[
    (0, "SPELL_FAILED_SUCCESS"),
    (1, "SPELL_FAILED_AFFECTING_COMBAT"),
    (2, "SPELL_FAILED_ALREADY_AT_FULL_HEALTH"),
    (3, "SPELL_FAILED_ALREADY_AT_FULL_MANA"),
    (4, "SPELL_FAILED_ALREADY_AT_FULL_POWER"),
    (5, "SPELL_FAILED_ALREADY_BEING_TAMED"),
    (6, "SPELL_FAILED_ALREADY_HAVE_CHARM"),
    (7, "SPELL_FAILED_ALREADY_HAVE_SUMMON"),
    (8, "SPELL_FAILED_ALREADY_OPEN"),
    (9, "SPELL_FAILED_AURA_BOUNCED"),
    (10, "SPELL_FAILED_AUTOTRACK_INTERRUPTED"),
    (11, "SPELL_FAILED_BAD_IMPLICIT_TARGETS"),
    (12, "SPELL_FAILED_BAD_TARGETS"),
    (13, "SPELL_FAILED_CANT_BE_CHARMED"),
    (14, "SPELL_FAILED_CANT_BE_DISENCHANTED"),
    (15, "SPELL_FAILED_CANT_BE_DISENCHANTED_SKILL"),
    (16, "SPELL_FAILED_CANT_BE_MILLED"),
    (17, "SPELL_FAILED_CANT_BE_PROSPECTED"),
    (18, "SPELL_FAILED_CANT_CAST_ON_TAPPED"),
    (19, "SPELL_FAILED_CANT_DUEL_WHILE_INVISIBLE"),
    (20, "SPELL_FAILED_CANT_DUEL_WHILE_STEALTHED"),
    (21, "SPELL_FAILED_CANT_STEALTH"),
    (22, "SPELL_FAILED_CASTER_AURASTATE"),
    (23, "SPELL_FAILED_CASTER_DEAD"),
    (24, "SPELL_FAILED_CHARMED"),
    (25, "SPELL_FAILED_CHEST_IN_USE"),
    (26, "SPELL_FAILED_CONFUSED"),
    (27, "SPELL_FAILED_DONT_REPORT"),
    (28, "SPELL_FAILED_EQUIPPED_ITEM"),
    (29, "SPELL_FAILED_EQUIPPED_ITEM_CLASS"),
    (30, "SPELL_FAILED_EQUIPPED_ITEM_CLASS_MAINHAND"),
    (31, "SPELL_FAILED_EQUIPPED_ITEM_CLASS_OFFHAND"),
    (32, "SPELL_FAILED_ERROR"),
    (33, "SPELL_FAILED_FIZZLE"),
    (34, "SPELL_FAILED_FLEEING"),
    (35, "SPELL_FAILED_FOOD_LOWLEVEL"),
    (36, "SPELL_FAILED_HIGHLEVEL"),
    (37, "SPELL_FAILED_HUNGER_SATIATED"),
    (38, "SPELL_FAILED_IMMUNE"),
    (39, "SPELL_FAILED_INCORRECT_AREA"),
    (40, "SPELL_FAILED_INTERRUPTED"),
    (41, "SPELL_FAILED_INTERRUPTED_COMBAT"),
    (42, "SPELL_FAILED_ITEM_ALREADY_ENCHANTED"),
    (43, "SPELL_FAILED_ITEM_GONE"),
    (44, "SPELL_FAILED_ITEM_NOT_FOUND"),
    (45, "SPELL_FAILED_ITEM_NOT_READY"),
    (46, "SPELL_FAILED_LEVEL_REQUIREMENT"),
    (47, "SPELL_FAILED_LINE_OF_SIGHT"),
    (48, "SPELL_FAILED_LOWLEVEL"),
    (49, "SPELL_FAILED_LOW_CASTLEVEL"),
    (50, "SPELL_FAILED_MAINHAND_EMPTY"),
    (51, "SPELL_FAILED_MOVING"),
    (52, "SPELL_FAILED_NEED_AMMO"),
    (53, "SPELL_FAILED_NEED_AMMO_POUCH"),
    (54, "SPELL_FAILED_NEED_EXOTIC_AMMO"),
    (55, "SPELL_FAILED_NEED_MORE_ITEMS"),
    (56, "SPELL_FAILED_NOPATH"),
    (57, "SPELL_FAILED_NOT_BEHIND"),
    (58, "SPELL_FAILED_NOT_FISHABLE"),
    (59, "SPELL_FAILED_NOT_FLYING"),
    (60, "SPELL_FAILED_NOT_HERE"),
    (61, "SPELL_FAILED_NOT_INFRONT"),
    (62, "SPELL_FAILED_NOT_IN_CONTROL"),
    (63, "SPELL_FAILED_NOT_KNOWN"),
    (64, "SPELL_FAILED_NOT_MOUNTED"),
    (65, "SPELL_FAILED_NOT_ON_TAXI"),
    (66, "SPELL_FAILED_NOT_ON_TRANSPORT"),
    (67, "SPELL_FAILED_NOT_READY"),
    (68, "SPELL_FAILED_NOT_SHAPESHIFT"),
    (69, "SPELL_FAILED_NOT_STANDING"),
    (70, "SPELL_FAILED_NOT_TRADEABLE"),
    (71, "SPELL_FAILED_NOT_TRADING"),
    (72, "SPELL_FAILED_NOT_UNSHEATHED"),
    (73, "SPELL_FAILED_NOT_WHILE_GHOST"),
    (74, "SPELL_FAILED_NOT_WHILE_LOOTING"),
    (75, "SPELL_FAILED_NO_AMMO"),
    (76, "SPELL_FAILED_NO_CHARGES_REMAIN"),
    (77, "SPELL_FAILED_NO_CHAMPION"),
    (78, "SPELL_FAILED_NO_COMBO_POINTS"),
    (79, "SPELL_FAILED_NO_DUELING"),
    (80, "SPELL_FAILED_NO_ENDURANCE"),
    (81, "SPELL_FAILED_NO_FISH"),
    (82, "SPELL_FAILED_NO_ITEMS_WHILE_SHAPESHIFTED"),
    (83, "SPELL_FAILED_NO_MOUNTS_ALLOWED"),
    (84, "SPELL_FAILED_NO_PET"),
    (85, "SPELL_FAILED_NO_POWER"),
    (86, "SPELL_FAILED_NOTHING_TO_DISPEL"),
    (87, "SPELL_FAILED_NOTHING_TO_STEAL"),
    (88, "SPELL_FAILED_ONLY_ABOVEWATER"),
    (89, "SPELL_FAILED_ONLY_DAYTIME"),
    (90, "SPELL_FAILED_ONLY_INDOORS"),
    (91, "SPELL_FAILED_ONLY_MOUNTED"),
    (92, "SPELL_FAILED_ONLY_NIGHTTIME"),
    (93, "SPELL_FAILED_ONLY_OUTDOORS"),
    (94, "SPELL_FAILED_ONLY_SHAPESHIFT"),
    (95, "SPELL_FAILED_ONLY_STEALTHED"),
    (96, "SPELL_FAILED_ONLY_UNDERWATER"),
    (97, "SPELL_FAILED_OUT_OF_RANGE"),
    (98, "SPELL_FAILED_PACIFIED"),
    (99, "SPELL_FAILED_POSSESSED"),
    (100, "SPELL_FAILED_REAGENTS"),
    (101, "SPELL_FAILED_REQUIRES_AREA"),
    (102, "SPELL_FAILED_REQUIRES_SPELL_FOCUS"),
    (103, "SPELL_FAILED_ROOTED"),
    (104, "SPELL_FAILED_SILENCED"),
    (105, "SPELL_FAILED_SPELL_IN_PROGRESS"),
    (106, "SPELL_FAILED_SPELL_LEARNED"),
    (107, "SPELL_FAILED_SPELL_UNAVAILABLE"),
    (108, "SPELL_FAILED_STUNNED"),
    (109, "SPELL_FAILED_TARGETS_DEAD"),
    (110, "SPELL_FAILED_TARGET_AFFECTING_COMBAT"),
    (111, "SPELL_FAILED_TARGET_AURASTATE"),
    (112, "SPELL_FAILED_TARGET_DUELING"),
    (113, "SPELL_FAILED_TARGET_ENEMY"),
    (114, "SPELL_FAILED_TARGET_ENRAGED"),
    (115, "SPELL_FAILED_TARGET_FRIENDLY"),
    (116, "SPELL_FAILED_TARGET_IN_COMBAT"),
    (117, "SPELL_FAILED_TARGET_IS_PLAYER"),
    (118, "SPELL_FAILED_TARGET_IS_PLAYER_CONTROLLED"),
    (119, "SPELL_FAILED_TARGET_NOT_DEAD"),
    (120, "SPELL_FAILED_TARGET_NOT_IN_PARTY"),
    (121, "SPELL_FAILED_TARGET_NOT_LOOTED"),
    (122, "SPELL_FAILED_TARGET_NOT_PLAYER"),
    (123, "SPELL_FAILED_TARGET_NO_POCKETS"),
    (124, "SPELL_FAILED_TARGET_NO_WEAPONS"),
    (125, "SPELL_FAILED_TARGET_NO_RANGED_WEAPONS"),
    (126, "SPELL_FAILED_TARGET_UNSKINNABLE"),
    (127, "SPELL_FAILED_THIRST_SATIATED"),
    (128, "SPELL_FAILED_TOO_CLOSE"),
    (129, "SPELL_FAILED_TOO_MANY_OF_ITEM"),
    (130, "SPELL_FAILED_TOTEM_CATEGORY"),
    (131, "SPELL_FAILED_TOTEMS"),
    (132, "SPELL_FAILED_TRY_AGAIN"),
    (133, "SPELL_FAILED_UNIT_NOT_BEHIND"),
    (134, "SPELL_FAILED_UNIT_NOT_INFRONT"),
    (135, "SPELL_FAILED_WRONG_PET_FOOD"),
    (136, "SPELL_FAILED_NOT_WHILE_FATIGUED"),
    (137, "SPELL_FAILED_TARGET_NOT_IN_INSTANCE"),
    (138, "SPELL_FAILED_NOT_WHILE_TRADING"),
    (139, "SPELL_FAILED_TARGET_NOT_IN_RAID"),
    (140, "SPELL_FAILED_TARGET_FREEFORALL"),
    (141, "SPELL_FAILED_NO_EDIBLE_CORPSES"),
    (142, "SPELL_FAILED_ONLY_BATTLEGROUNDS"),
    (143, "SPELL_FAILED_TARGET_NOT_GHOST"),
    (144, "SPELL_FAILED_TRANSFORM_UNUSABLE"),
    (145, "SPELL_FAILED_WRONG_WEATHER"),
    (146, "SPELL_FAILED_DAMAGE_IMMUNE"),
    (147, "SPELL_FAILED_PREVENTED_BY_MECHANIC"),
    (148, "SPELL_FAILED_PLAY_TIME"),
    (149, "SPELL_FAILED_REPUTATION"),
    (150, "SPELL_FAILED_MIN_SKILL"),
    (151, "SPELL_FAILED_NOT_IN_ARENA"),
    (152, "SPELL_FAILED_NOT_ON_SHAPESHIFT"),
    (153, "SPELL_FAILED_NOT_ON_STEALTHED"),
    (154, "SPELL_FAILED_NOT_ON_DAMAGE_IMMUNE"),
    (155, "SPELL_FAILED_NOT_ON_MOUNTED"),
    (156, "SPELL_FAILED_TOO_SHALLOW"),
    (157, "SPELL_FAILED_TARGET_NOT_IN_SANCTUARY"),
    (158, "SPELL_FAILED_TARGET_IS_TRIVIAL"),
    (159, "SPELL_FAILED_BM_OR_INVISGOD"),
    (160, "SPELL_FAILED_EXPERT_RIDING_REQUIREMENT"),
    (161, "SPELL_FAILED_ARTISAN_RIDING_REQUIREMENT"),
    (162, "SPELL_FAILED_NOT_IDLE"),
    (163, "SPELL_FAILED_NOT_INACTIVE"),
    (164, "SPELL_FAILED_PARTIAL_PLAYTIME"),
    (165, "SPELL_FAILED_NO_PLAYTIME"),
    (166, "SPELL_FAILED_NOT_IN_BATTLEGROUND"),
    (167, "SPELL_FAILED_NOT_IN_RAID_INSTANCE"),
    (168, "SPELL_FAILED_ONLY_IN_ARENA"),
    (169, "SPELL_FAILED_TARGET_LOCKED_TO_RAID_INSTANCE"),
    (170, "SPELL_FAILED_ON_USE_ENCHANT"),
    (171, "SPELL_FAILED_NOT_ON_GROUND"),
    (172, "SPELL_FAILED_CUSTOM_ERROR"),
    (173, "SPELL_FAILED_CANT_DO_THAT_RIGHT_NOW"),
    (174, "SPELL_FAILED_TOO_MANY_SOCKETS"),
    (175, "SPELL_FAILED_INVALID_GLYPH"),
    (176, "SPELL_FAILED_UNIQUE_GLYPH"),
    (177, "SPELL_FAILED_GLYPH_SOCKET_LOCKED"),
    (178, "SPELL_FAILED_NO_VALID_TARGETS"),
    (179, "SPELL_FAILED_ITEM_AT_MAX_CHARGES"),
    (180, "SPELL_FAILED_NOT_IN_BARBERSHOP"),
    (181, "SPELL_FAILED_FISHING_TOO_LOW"),
    (182, "SPELL_FAILED_ITEM_ENCHANT_TRADE_WINDOW"),
    (183, "SPELL_FAILED_SUMMON_PENDING"),
    (184, "SPELL_FAILED_MAX_SOCKETS"),
    (185, "SPELL_FAILED_PET_CAN_RENAME"),
    (186, "SPELL_FAILED_TARGET_CANNOT_BE_RESURRECTED"),
    (187, "SPELL_FAILED_UNKNOWN"),
];

pub fn nom_du_texte(code: u8) -> Option<&'static str> {
    ECHECS_DE_SORT.iter().find(|(c, _)| *c == code).map(|(_, n)| *n)
}

/// TSK-1091 : la chaine globale a afficher pour un refus, `None` si le client n'affiche rien.
/// `SPELL_FAILED_DONT_REPORT` (27) se tait ; `SPELL_FAILED_CUSTOM_ERROR` (172) prend son texte dans
/// `SPELL_FAILED_CUSTOM_ERROR_<n>`, `n` venant du paquet (AzerothCore `Spell::SendCastResult`).
/// TSK-1129 : `ressource` = `PowerType` du sort (`Spell.dbc`) ; `SPELL_FAILED_NO_POWER` n'a pas de chaine
/// dans `GlobalStrings.lua` : le client affiche `ERR_OUT_OF_<ressource>` (« Not enough mana »). Les autres
/// codes sans chaine prennent leur `ERR_SPELL_FAILED_*`, ou « Unknown reason » plutot que le nom brut.
pub fn texte_affiche(code: u8, args: [u32; 2], ressource: Option<u8>) -> Option<String> {
    let texte = match code {
        27 => return None,
        172 if args[0] != 0 => return Some(format!("SPELL_FAILED_CUSTOM_ERROR_{}", args[0])),
        85 => match ressource.unwrap_or(0) {
            1 => "ERR_OUT_OF_RAGE",
            2 => "ERR_OUT_OF_FOCUS",
            3 => "ERR_OUT_OF_ENERGY",
            5 => "ERR_OUT_OF_RUNES",
            6 => "ERR_OUT_OF_RUNIC_POWER",
            255 => "ERR_OUT_OF_HEALTH",
            _ => "ERR_OUT_OF_MANA",
        },
        2 => "ERR_SPELL_FAILED_ALREADY_AT_FULL_HEALTH",
        3 => "ERR_SPELL_FAILED_ALREADY_AT_FULL_MANA",
        4 => "ERR_SPELL_FAILED_ALREADY_AT_FULL_POWER_S",
        178 => "ERR_GENERIC_NO_VALID_TARGETS",
        _ => match nom_du_texte(code)? {
            n if SANS_CHAINE.contains(&n) => "SPELL_FAILED_UNKNOWN",
            n => n,
        },
    };
    Some(texte.to_string())
}

/// Codes de la table sans chaine dans `GlobalStrings.lua` (3.3.5a), hors ceux remplaces ci-dessus.
const SANS_CHAINE: &[&str] = &[
    "SPELL_FAILED_AUTOTRACK_INTERRUPTED", "SPELL_FAILED_HUNGER_SATIATED", "SPELL_FAILED_MAX_SOCKETS",
    "SPELL_FAILED_ON_USE_ENCHANT", "SPELL_FAILED_PLAY_TIME", "SPELL_FAILED_SUCCESS", "SPELL_FAILED_THIRST_SATIATED",
    "SPELL_FAILED_TOO_MANY_SOCKETS", "SPELL_FAILED_CUSTOM_ERROR",
];

/// Affiche une erreur rouge : `(nom, argument)`. Comme `UIErrorsFrame_OnEvent`, par `AddMessage`.
/// TSK-607 : l'argument remplit aussi un `%d` (« You must reach level %d to use that item. ») ; sans
/// argument, `%s` et `%d` restants sont retires.
pub const LUA_ERREUR_UI: &str = "local nom, arg = ... local t = _G[nom] or nom if arg and (t:find('%s', 1, true) or t:find('%d', 1, true)) then t = t:format(arg) else t = t:gsub('%s*%%[sd]', '') end if UIErrorsFrame and UIErrorsFrame.AddMessage then UIErrorsFrame:AddMessage(t, 1.0, 0.1, 0.1, 1.0) end";

/// TSK-607 : codes `InventoryResult` 3.3.5a (`SMSG_INVENTORY_CHANGE_FAILURE`, AzerothCore `Item.h`)
/// -> chaine globale du client (`GlobalStrings.lua` 3.3.5a, chaque nom verifie present). Le client
/// affiche ce texte en rouge (`UI_ERROR_MESSAGE`) ; l'objet, lui, reste ou il etait : le sac du
/// client ne bouge qu'a la reponse du serveur (TSK-622).
pub const ECHECS_D_INVENTAIRE: &[(u8, &str)] = &[
    (1, "ERR_CANT_EQUIP_LEVEL_I"),
    (2, "ERR_CANT_EQUIP_SKILL"),
    (3, "ERR_WRONG_SLOT"),
    (4, "ERR_BAG_FULL"),
    (5, "ERR_BAG_IN_BAG"),
    (6, "ERR_TRADE_EQUIPPED_BAG"),
    (7, "ERR_AMMO_ONLY"),
    (8, "ERR_PROFICIENCY_NEEDED"),
    (9, "ERR_NO_SLOT_AVAILABLE"),
    (10, "ERR_CANT_EQUIP_EVER"),
    (11, "ERR_CANT_EQUIP_EVER"),
    (12, "ERR_NO_SLOT_AVAILABLE"),
    (13, "ERR_2HANDED_EQUIPPED"),
    (14, "ERR_2HSKILLNOTFOUND"),
    (15, "ERR_WRONG_BAG_TYPE"),
    (16, "ERR_WRONG_BAG_TYPE"),
    (17, "ERR_ITEM_MAX_COUNT"),
    (18, "ERR_NO_SLOT_AVAILABLE"),
    (19, "ERR_CANT_STACK"),
    (20, "ERR_NOT_EQUIPPABLE"),
    (21, "ERR_CANT_SWAP"),
    (22, "ERR_SLOT_EMPTY"),
    (23, "ERR_ITEM_NOT_FOUND"),
    (24, "ERR_DROP_BOUND_ITEM"),
    (25, "ERR_OUT_OF_RANGE"),
    (26, "ERR_TOO_FEW_TO_SPLIT"),
    (27, "ERR_SPLIT_FAILED"),
    (28, "ERR_SPELL_FAILED_REAGENTS_GENERIC"),
    (29, "ERR_NOT_ENOUGH_MONEY"),
    (30, "ERR_NOT_A_BAG"),
    (31, "ERR_DESTROY_NONEMPTY_BAG"),
    (32, "ERR_NOT_OWNER"),
    (33, "ERR_ONLY_ONE_QUIVER"),
    (34, "ERR_NO_BANK_SLOT"),
    (35, "ERR_NO_BANK_HERE"),
    (36, "ERR_ITEM_LOCKED"),
    (37, "ERR_GENERIC_STUNNED"),
    (38, "ERR_PLAYER_DEAD"),
    (39, "ERR_CLIENT_LOCKED_OUT"),
    (40, "ERR_INTERNAL_BAG_ERROR"),
    (41, "ERR_ONLY_ONE_BOLT"),
    (42, "ERR_ONLY_ONE_AMMO"),
    (43, "ERR_CANT_WRAP_STACKABLE"),
    (44, "ERR_CANT_WRAP_EQUIPPED"),
    (45, "ERR_CANT_WRAP_WRAPPED"),
    (46, "ERR_CANT_WRAP_BOUND"),
    (47, "ERR_CANT_WRAP_UNIQUE"),
    (48, "ERR_CANT_WRAP_BAGS"),
    (49, "ERR_LOOT_GONE"),
    (50, "ERR_INV_FULL"),
    (51, "ERR_BANK_FULL"),
    (52, "ERR_VENDOR_SOLD_OUT"),
    (53, "ERR_BAG_FULL"),
    (54, "ERR_ITEM_NOT_FOUND"),
    (55, "ERR_CANT_STACK"),
    (56, "ERR_BAG_FULL"),
    (57, "ERR_VENDOR_SOLD_OUT"),
    (58, "ERR_OBJECT_IS_BUSY"),
    (60, "ERR_NOT_IN_COMBAT"),
    (61, "ERR_NOT_WHILE_DISARMED"),
    (62, "ERR_BAG_FULL"),
    (63, "ERR_CANT_EQUIP_RANK"),
    (64, "ERR_CANT_EQUIP_REPUTATION"),
    (65, "ERR_TOO_MANY_SPECIAL_BAGS"),
    (66, "ERR_LOOT_CANT_LOOT_THAT_NOW"),
    (67, "ERR_ITEM_UNIQUE_EQUIPPABLE"),
    (68, "ERR_VENDOR_MISSING_TURNINS"),
    (69, "ERR_NOT_ENOUGH_HONOR_POINTS"),
    (70, "ERR_NOT_ENOUGH_ARENA_POINTS"),
    (71, "ERR_ITEM_MAX_COUNT_SOCKETED"),
    (72, "ERR_MAIL_BOUND_ITEM"),
    (75, "ERR_ITEM_MAX_COUNT_EQUIPPED_SOCKETED"),
    (76, "ERR_ITEM_UNIQUE_EQUIPPABLE_SOCKETED"),
    (77, "ERR_TOO_MUCH_GOLD"),
    (78, "ERR_NOT_DURING_ARENA_MATCH"),
    (79, "ERR_TRADE_BOUND_ITEM"),
    (80, "ERR_CANT_EQUIP_RATING"),
    (84, "ERR_ITEM_MAX_LIMIT_CATEGORY_COUNT_EXCEEDED_IS"),
    (85, "ERR_ITEM_MAX_LIMIT_CATEGORY_SOCKETED_EXCEEDED_IS"),
    (86, "ERR_SCALING_STAT_ITEM_LEVEL_EXCEEDED"),
    (87, "ERR_PURCHASE_LEVEL_TOO_LOW"),
    (88, "ERR_CANT_EQUIP_NEED_TALENT"),
    (89, "ERR_ITEM_MAX_LIMIT_CATEGORY_EQUIPPED_EXCEEDED_IS"),
];

/// TSK-607 : le message rouge d'un refus d'inventaire (format de `ErreursUi`), `None` sans message :
/// `EQUIP_ERR_OK` (0), `EQUIP_ERR_NONE` (59), la demande de confirmation de liaison (81, une boite de
/// dialogue, pas une erreur) et les codes inconnus. Le niveau requis (1, 87) remplit le `%d`.
pub fn texte_d_inventaire(echec: &quest3d_net::world::messages_p0::InventoryFailure) -> Option<String> {
    use quest3d_net::world::messages_p0::InventoryFailureDetail;
    let nom = ECHECS_D_INVENTAIRE.iter().find(|(c, _)| *c == echec.error_code).map(|(_, n)| *n)?;
    Some(match echec.detail {
        InventoryFailureDetail::NiveauRequis(niveau) => format!("{nom}{SEPARATEUR_ARGUMENT}{niveau}"),
        _ => nom.to_string(),
    })
}

/// Separe le nom de la chaine globale de son argument (`SPELL_FAILED_REAGENTS` + « Linen Cloth »).
pub const SEPARATEUR_ARGUMENT: char = '\u{1f}';

/// Messages d'erreur a afficher au centre de l'ecran (texte rouge), vides par `sync_lua_game_state_system`.
/// Un nom de chaine globale, suivi de `SEPARATEUR_ARGUMENT` et de l'argument de `%s` s'il y en a un.
#[derive(bevy::prelude::Resource, Default)]
pub struct ErreursUi(pub Vec<String>);

/// TSK-951 -- messages d'information du client (`UI_INFO_MESSAGE`, jaunes en haut de l'ecran) :
/// progression de quete, quete terminee, objet recu.
#[derive(bevy::prelude::Resource, Default)]
pub struct InfosUi(pub Vec<String>);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tsk1091_le_refus_muet_se_tait_et_l_erreur_personnalisee_se_nomme() {
        assert_eq!(texte_affiche(27, [0, 0], None), None);
        assert_eq!(texte_affiche(172, [10, 0], None).as_deref(), Some("SPELL_FAILED_CUSTOM_ERROR_10"));
        assert_eq!(texte_affiche(97, [0, 0], None).as_deref(), Some("SPELL_FAILED_OUT_OF_RANGE"));
        // TSK-1129 : plus de nom brut ; NO_POWER selon la ressource du sort.
        assert_eq!(texte_affiche(85, [0, 0], Some(0)).as_deref(), Some("ERR_OUT_OF_MANA"));
        assert_eq!(texte_affiche(85, [0, 0], Some(3)).as_deref(), Some("ERR_OUT_OF_ENERGY"));
        assert_eq!(texte_affiche(2, [0, 0], None).as_deref(), Some("ERR_SPELL_FAILED_ALREADY_AT_FULL_HEALTH"));
        assert_eq!(texte_affiche(0, [0, 0], None).as_deref(), Some("SPELL_FAILED_UNKNOWN"));
    }

    /// TSK-607 : refus d'inventaire -> chaine globale ; niveau requis en argument ; silences.
    #[test]
    fn tsk607_les_refus_d_inventaire_ont_leur_texte() {
        use quest3d_net::packet::Packet;
        use quest3d_net::world::messages_p0::parse_inventory_change_failure;
        // Octets d'AzerothCore `Player::SendEquipError` : code, deux GUID, sous-classe, champs du code.
        let lire = |octets: Vec<u8>| parse_inventory_change_failure(&mut Packet::with_data(0x112, octets)).expect("complet");
        let base = |code: u8| {
            let mut o = vec![code];
            o.extend_from_slice(&0x4000_0000_0000_0042u64.to_le_bytes());
            o.extend_from_slice(&0u64.to_le_bytes());
            o.push(0);
            o
        };
        assert_eq!(texte_d_inventaire(&lire(base(3))).as_deref(), Some("ERR_WRONG_SLOT"));
        assert_eq!(texte_d_inventaire(&lire(base(22))).as_deref(), Some("ERR_SLOT_EMPTY"));
        assert_eq!(texte_d_inventaire(&lire(base(50))).as_deref(), Some("ERR_INV_FULL"));
        let mut niveau = base(1);
        niveau.extend_from_slice(&20u32.to_le_bytes());
        assert_eq!(texte_d_inventaire(&lire(niveau)), Some(format!("ERR_CANT_EQUIP_LEVEL_I{SEPARATEUR_ARGUMENT}20")));
        assert_eq!(texte_d_inventaire(&lire(vec![0])), None, "EQUIP_ERR_OK");
        assert_eq!(texte_d_inventaire(&lire(base(59))), None, "EQUIP_ERR_NONE");
        let mut liaison = base(81);
        liaison.extend_from_slice(&[0; 20]);
        assert_eq!(texte_d_inventaire(&lire(liaison)), None, "confirmation de liaison : une boite, pas une erreur");
        assert_eq!(texte_d_inventaire(&lire(base(200))), None, "code inconnu");
        // Codes distincts, noms non vides.
        let mut codes: Vec<u8> = ECHECS_D_INVENTAIRE.iter().map(|(c, _)| *c).collect();
        codes.dedup();
        assert_eq!(codes.len(), ECHECS_D_INVENTAIRE.len());
        assert!(ECHECS_D_INVENTAIRE.iter().all(|(_, n)| n.starts_with("ERR_")));
    }

    /// TSK-607 : le texte d'erreur rempli par son argument, `%s` comme `%d`.
    #[test]
    fn tsk607_l_erreur_rouge_remplit_un_pourcent_d() {
        let lua = quest3d_lua::mlua::Lua::new();
        lua.load("ERR_CANT_EQUIP_LEVEL_I = 'You must reach level %d to use that item.' ERR_WRONG_SLOT = 'That item does not go in that slot.' VU = {} UIErrorsFrame = { AddMessage = function(self, t) table.insert(VU, t) end }").exec().unwrap();
        lua.load(LUA_ERREUR_UI).call::<()>(("ERR_CANT_EQUIP_LEVEL_I".to_string(), Some("20".to_string()))).unwrap();
        lua.load(LUA_ERREUR_UI).call::<()>(("ERR_WRONG_SLOT".to_string(), None::<String>)).unwrap();
        let vu: Vec<String> = lua.globals().get("VU").unwrap();
        assert_eq!(vu, vec!["You must reach level 20 to use that item.".to_string(), "That item does not go in that slot.".to_string()]);
    }

    #[test]
    fn les_refus_courants_ont_leur_texte() {
        assert_eq!(nom_du_texte(97), Some("SPELL_FAILED_OUT_OF_RANGE"));
        assert_eq!(nom_du_texte(134), Some("SPELL_FAILED_UNIT_NOT_INFRONT"));
        assert_eq!(nom_du_texte(12), Some("SPELL_FAILED_BAD_TARGETS"));
        assert_eq!(nom_du_texte(255), None);
    }
}

