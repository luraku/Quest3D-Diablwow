/// One selectable spawn location within a continent.
pub struct SpawnPoint {
    pub label: &'static str,
    pub tile_x: i32,
    pub tile_y: i32,
    /// Scene-space offset from the tile center (see `coords::to_scene`),
    /// applied on top of `tile_x`/`tile_y` for spawn points that need to
    /// land on a precise in-world spot rather than just "somewhere in this
    /// tile" — e.g. matching a specific quest giver's coordinates for a
    /// side-by-side comparison against another renderer.
    pub offset_x: f32,
    pub offset_z: f32,
}

impl SpawnPoint {
    /// Tile-center spawn point (no fine offset) — the common case.
    pub const fn simple(label: &'static str, tile_x: i32, tile_y: i32) -> Self {
        Self { label, tile_x, tile_y, offset_x: 0.0, offset_z: 0.0 }
    }
}

/// One continent (or extra-client dataset) selectable in the launch menu.
/// `dir` is the subpath under `OBJECTS_DIR` (e.g. `"wotlk/Northrend"`),
/// matching the folder layout produced by quest-manager's baking scripts.
pub struct ContinentEntry {
    pub label: &'static str,
    pub dir: &'static str,
    pub points: &'static [SpawnPoint],
}

/// Tile coordinates below are `(tile_x, tile_y)` — the baked
/// `adt_<tile_x>_<tile_y>.json` block indices (see quest-manager's
/// `build_turtle_objects.py`/`build_terrain_height.py`).
///
/// "Hurlevent"/"Forgefer" tiles were located by cross-checking the world
/// coordinates of the tile center (`(32-tile)*533.33 - 266.67` per axis)
/// against Stormwind's/Ironforge's well-known real in-game coordinates
/// (~(-8800, 800) and ~(-5000, -800) respectively) — a close match. Entries
/// without a specific confirmed city instead point at the tile with the
/// highest placement count for that continent (a reliable proxy for "a
/// densely built-up area", even without a verified name), or reuse the
/// anchor tiles already vetted in quest-manager's frontend (`Relief3D.jsx`'s
/// `TURTLE_DESTS`) for the custom continents.
pub const CONTINENTS: &[ContinentEntry] = &[
    ContinentEntry {
        label: "Azeroth (Royaumes de l'Est)",
        dir: "Azeroth",
        points: &[
            // Abbaye de Northshire, zone de départ humaine (Elwynn Forest,
            // map 0, ~(-8950,-132)) -- en premier pour que le spawn par
            // défaut du menu place directement le joueur dans une vraie
            // situation de départ niveau 1, comme Teldrassil/Refuge-de-
            // l'Ombre pour Kalimdor ci-dessous, plutôt qu'en pleine
            // capitale.
            SpawnPoint::simple("Abbaye de Northshire (départ humains)", 48, 32),
            SpawnPoint::simple("Hurlevent (Stormwind)", 48, 31),
            SpawnPoint::simple("Forgefer (Ironforge)", 41, 33),
            SpawnPoint::simple("Hauteterres d'Arathi (zone rurale)", 35, 34),
        ],
    },
    ContinentEntry {
        label: "Kalimdor",
        dir: "Kalimdor",
        points: &[
            // Located from the `tw_world` DB: avg. spawn position of
            // "Shadowglen"-named creatures (map 1, ~(10374, 765)) converted
            // to tile coords via `coords::tile_center_world`'s inverse —
            // matches the night elf starting zone on Teldrassil.
            SpawnPoint::simple("Teldrassil (Refuge-de-l'Ombre, départ elfes de la nuit)", 12, 30),
            // Exact coordinates of Melithar Staghelm, the quest 458 ("The
            // Woodland Protector") giver, from `tw_world.creature` (map 1,
            // x=10389.8 y=763.477) — offset from the tile-12/30 center via
            // `coords::to_scene`, so this lands on the precise same spot as
            // WoWee/Babylon for a faithful side-by-side comparison.
            SpawnPoint {
                label: "Refuge-de-l'Ombre — quête 458 (Melithar Staghelm)",
                tile_x: 12,
                tile_y: 30,
                offset_x: 36.523,
                offset_z: 10.2,
            },
            SpawnPoint::simple("Zone la plus peuplée (non identifiée avec certitude)", 40, 31),
        ],
    },
    ContinentEntry {
        label: "Rêve d'Émeraude",
        dir: "EmeraldDream",
        points: &[SpawnPoint::simple("Point d'ancrage", 34, 33)],
    },
    ContinentEntry {
        label: "Sunnyglade",
        dir: "Sunnyglade",
        points: &[SpawnPoint::simple("Point d'ancrage", 26, 32)],
    },
    ContinentEntry {
        label: "Collin",
        dir: "Collin",
        points: &[SpawnPoint::simple("Point d'ancrage", 41, 33)],
    },
    ContinentEntry {
        label: "Grove",
        dir: "Grove",
        points: &[SpawnPoint::simple("Point d'ancrage", 31, 31)],
    },
    ContinentEntry {
        label: "Hateforge",
        dir: "Hateforge",
        points: &[SpawnPoint::simple("Point d'ancrage", 47, 37)],
    },
    ContinentEntry {
        label: "Winterveil",
        dir: "Winterveil",
        points: &[SpawnPoint::simple("Point d'ancrage", 37, 29)],
    },
    ContinentEntry {
        label: "WotLK — Norfendre (Northrend)",
        dir: "wotlk/Northrend",
        points: &[SpawnPoint::simple("Point d'ancrage", 20, 26)],
    },
    ContinentEntry {
        label: "WotLK — Outreterre (Expansion01)",
        dir: "wotlk/Expansion01",
        points: &[SpawnPoint::simple("Zone la plus peuplée (non identifiée avec certitude)", 13, 44)],
    },
    // Dungeons: same ADT-tiled continent format,
    // just a handful of tiles around the map origin — confirmed by matching
    // each dungeon's WDT active-tile set against its real server .map
    // heightfield tiles (quest-manager's bake_collision_all.py probe). Spawn
    // point is the tile with the most placements in that dungeon's bake.
    ContinentEntry {
        label: "Donjon — Chenaie de l'Ombre (Shadowfang Keep)",
        dir: "Shadowfang",
        points: &[SpawnPoint::simple("Entrée", 32, 28)],
    },
    ContinentEntry {
        label: "Donjon — Cale-corsaire (Deadmines)",
        dir: "DeadminesInstance",
        points: &[SpawnPoint::simple("Entrée", 32, 33)],
    },
    ContinentEntry {
        label: "Donjon — Nécropole de Razorfen (Razorfen Downs)",
        dir: "RazorfenDowns",
        points: &[SpawnPoint::simple("Entrée", 27, 30)],
    },
    ContinentEntry {
        label: "Donjon — Stratholme",
        dir: "Stratholme",
        points: &[SpawnPoint::simple("Entrée", 25, 38)],
    },
    // Raids/instances found by a full listfile scan of the client MPQs
    // (58 WDTs total under World\Maps) rather than name-guessing — same
    // ADT-tiled format, map ids confirmed the same way as the 4 above.
    //
    // Entrance tiles below (2026-08-03) come from the real tw_world DB
    // areatrigger_teleport rows (target_position_x/y of each "Entrance"
    // trigger), not the earlier "densest tile" guess — that guess landed
    // outside the instance interior for corridor-shaped dungeons and badly
    // off for Zul'Gurub.
    ContinentEntry {
        label: "Raid — Ruines d'Ahn'Qiraj (AQ20)",
        dir: "AhnQiraj",
        points: &[SpawnPoint::simple("Entrée", 48, 29)],
    },
    ContinentEntry {
        label: "Raid — Temple d'Ahn'Qiraj (AQ40)",
        dir: "AhnQirajTemple",
        points: &[SpawnPoint::simple("Entrée", 47, 28)],
    },
    ContinentEntry {
        label: "Raid — Repaire des Ailenoires (Blackwing Lair)",
        dir: "BlackwingLair",
        points: &[SpawnPoint::simple("Entrée", 46, 34)],
    },
    ContinentEntry {
        label: "Donjon — Cavernes du Temps",
        dir: "CavernsOfTime",
        points: &[SpawnPoint::simple("Entrée", 36, 19)],
    },
    ContinentEntry {
        label: "Donjon — Crypte de Karazhan",
        dir: "KarazhanCrypt",
        points: &[SpawnPoint::simple("Entrée", 53, 35)],
    },
    ContinentEntry {
        label: "Donjon — Monastère Écarlate (Cathédrale)",
        dir: "MonasteryInstances",
        points: &[SpawnPoint::simple("Entrée", 30, 30)],
    },
    ContinentEntry {
        label: "Donjon — Kraal de Razorfen",
        dir: "RazorfenKraulInstance",
        points: &[SpawnPoint::simple("Entrée", 28, 29)],
    },
    ContinentEntry {
        label: "Donjon — École de Nécromancie (Scholomance)",
        dir: "SchoolofNecromancy",
        points: &[SpawnPoint::simple("Entrée", 32, 32)],
    },
    // Map 533's WDT is the vanilla-client prototype Naxxramas (built by
    // re-skinning Stratholme assets before the released icy redesign, hence
    // the "Stratholme Raid" folder name on disk) — the tw_world DB's
    // areatrigger_teleport row for map 533 is literally "Naxxramas - Entrance"
    // and matches this tile exactly.
    ContinentEntry {
        label: "Raid — Naxxramas (assets prototype Stratholme)",
        dir: "Stratholme Raid",
        points: &[SpawnPoint::simple("Entrée", 26, 38)],
    },
    ContinentEntry {
        label: "Donjon — Zul'Farrak",
        dir: "TanarisInstance",
        points: &[SpawnPoint::simple("Entrée", 30, 30)],
    },
    ContinentEntry {
        label: "Raid — Zul'Gurub",
        dir: "Zul'gurub",
        points: &[SpawnPoint::simple("Entrée", 54, 34)],
    },
    // WotLK-client-only dungeons/raids (2026-08-03): Turtle's server never
    // hosts this content, so unlike the entries above there's no DB-derived
    // entrance tile -- each anchor is the tile with the most object
    // placements in the bake (the same "densest tile" proxy used pre-DB-fix
    // for vanilla dungeons, kept here only because nothing better exists for
    // unhosted content). Some internal WDT names don't map unambiguously
    // onto a real dungeon identity; those are marked "non confirmé" rather
    // than guessed silently. Folders are the bake's plain WDT names (no
    // "wotlk/" prefix, unlike the Northrend/Outland continents above).
    ContinentEntry {
        label: "Donjon — Rempart de l'Enfer (Hellfire Ramparts)",
        dir: "HellfireRampart",
        points: &[SpawnPoint::simple("Entrée", 29, 33)],
    },
    ContinentEntry {
        label: "Raid — Temple Noir (Black Temple)",
        dir: "BlackTemple",
        points: &[SpawnPoint::simple("Entrée", 30, 30)],
    },
    ContinentEntry {
        label: "Donjon — Mont Hyjal, bataille (Caverns of Time)",
        dir: "HyjalPast",
        points: &[SpawnPoint::simple("Entrée", 37, 21)],
    },
    ContinentEntry {
        label: "Raid — Plateau du Puits-de-Soleil (Sunwell Plateau)",
        dir: "SunwellPlateau",
        points: &[SpawnPoint::simple("Entrée", 30, 28)],
    },
    ContinentEntry {
        label: "Donjon — Terrasse des Camerlingues (Magisters' Terrace)",
        dir: "Sunwell5ManFix",
        points: &[SpawnPoint::simple("Entrée", 32, 32)],
    },
    ContinentEntry {
        label: "Donjon — Bastion-Rocheux d'antan (Caverns of Time)",
        dir: "HillsbradPast",
        points: &[SpawnPoint::simple("Entrée", 32, 29)],
    },
    ContinentEntry {
        label: "Donjon — Fort Draktharon (Drak'Tharon Keep)",
        dir: "DrakTheronKeep",
        points: &[SpawnPoint::simple("Entrée", 33, 33)],
    },
    ContinentEntry {
        label: "Donjon — Gundrak",
        dir: "GunDrak",
        points: &[SpawnPoint::simple("Entrée", 30, 28)],
    },
    ContinentEntry {
        label: "Donjon — Azjol-Nerub, aile basse (non confirmé)",
        dir: "Azjol_LowerCity",
        points: &[SpawnPoint::simple("Entrée", 33, 31)],
    },
    ContinentEntry {
        label: "Donjon — Ahn'kahet, l'Ancien Royaume, aile haute (non confirmé)",
        dir: "Azjol_Uppercity",
        points: &[SpawnPoint::simple("Entrée", 30, 30)],
    },
    ContinentEntry {
        label: "Donjon — Le Nexus (non confirmé)",
        dir: "Nexus80",
        points: &[SpawnPoint::simple("Entrée", 30, 30)],
    },
    ContinentEntry {
        label: "Raid — L'Œil de l'Éternité (non confirmé)",
        dir: "NexusRaid",
        points: &[SpawnPoint::simple("Entrée", 29, 30)],
    },
    ContinentEntry {
        label: "Donjon — Pinacle d'Utgarde",
        dir: "UtgardePinnacle",
        points: &[SpawnPoint::simple("Entrée", 32, 30)],
    },
    ContinentEntry {
        label: "Donjon — Ulduar 70 (Salles de Pierre ou de la Foudre, non confirmé)",
        dir: "Ulduar70",
        points: &[SpawnPoint::simple("Entrée", 31, 29)],
    },
    ContinentEntry {
        label: "Donjon — Ulduar 80 (Salles de Pierre ou de la Foudre, non confirmé)",
        dir: "Ulduar80",
        points: &[SpawnPoint::simple("Entrée", 33, 30)],
    },
    ContinentEntry {
        label: "Raid — Ulduar",
        dir: "UlduarRaid",
        points: &[SpawnPoint::simple("Entrée", 32, 27)],
    },
    ContinentEntry {
        label: "Raid — Citadelle de la Couronne de Glace",
        dir: "IcecrownCitadel",
        points: &[SpawnPoint::simple("Entrée", 26, 23)],
    },
    ContinentEntry {
        label: "Donjon — Citadelle de la Couronne de Glace, ailes 5 joueurs (non confirmé)",
        dir: "IcecrownCitadel5Man",
        points: &[SpawnPoint::simple("Entrée", 26, 21)],
    },
    ContinentEntry {
        label: "Donjon — Salles de la Réflexion",
        dir: "HallsOfReflection",
        points: &[SpawnPoint::simple("Entrée", 30, 21)],
    },
    ContinentEntry {
        label: "Donjon — Tournoi Argenté, Procès du Champion",
        dir: "ArgentTournamentDungeon",
        points: &[SpawnPoint::simple("Entrée", 30, 30)],
    },
    ContinentEntry {
        label: "Raid — Tournoi Argenté, Procès du Croisé",
        dir: "ArgentTournamentRaid",
        points: &[SpawnPoint::simple("Entrée", 31, 30)],
    },
    ContinentEntry {
        label: "Raid — Sanctuaire Obsidien (aile noire)",
        dir: "ChamberOfAspectsBlack",
        points: &[SpawnPoint::simple("Entrée", 30, 25)],
    },
    ContinentEntry {
        label: "Raid — Sanctuaire Rubis (aile rouge)",
        dir: "ChamberofAspectsRed",
        points: &[SpawnPoint::simple("Entrée", 31, 26)],
    },
    ContinentEntry {
        label: "Raid — Zul'Aman (WotLK)",
        dir: "ZulAman",
        points: &[SpawnPoint::simple("Entrée", 29, 31)],
    },
    ContinentEntry {
        label: "Donjon — Chute de Stratholme (Caverns of Time)",
        dir: "StratholmeCOT",
        points: &[SpawnPoint::simple("Entrée", 29, 28)],
    },
    // "WMO-only map" dungeons/raids: no ADT tiles at all, the whole instance
    // is one root WMO baked into a single fake tile 32_32 (see
    // quest-manager's bake_wmo_only_instance.py).
    ContinentEntry {
        label: "Donjon — Prison de Hurlevent (The Stockade)",
        dir: "StormwindPrison",
        points: &[SpawnPoint::simple("Entrée", 32, 32)],
    },
    ContinentEntry {
        label: "Donjon — Cavernes Hurlantes (Wailing Caverns)",
        dir: "WailingCaverns",
        points: &[SpawnPoint::simple("Entrée", 32, 32)],
    },
    ContinentEntry {
        label: "Donjon — Profondeurs de Blackfathom",
        dir: "Blackfathom",
        points: &[SpawnPoint::simple("Entrée", 32, 32)],
    },
    ContinentEntry {
        label: "Donjon — Uldaman",
        dir: "Uldaman",
        points: &[SpawnPoint::simple("Entrée", 32, 32)],
    },
    ContinentEntry {
        label: "Donjon — Gnomeregan",
        dir: "GnomeragonInstance",
        points: &[SpawnPoint::simple("Entrée", 32, 32)],
    },
    ContinentEntry {
        label: "Donjon — Temple englouti (Sunken Temple)",
        dir: "SunkenTemple",
        points: &[SpawnPoint::simple("Entrée", 32, 32)],
    },
    ContinentEntry {
        label: "Donjon — Antre de Rock Noir (Blackrock Spire)",
        dir: "BlackRockSpire",
        points: &[SpawnPoint::simple("Entrée", 32, 32)],
    },
    ContinentEntry {
        label: "Donjon — Profondeurs de Rock Noir (Blackrock Depths)",
        dir: "BlackrockDepths",
        points: &[SpawnPoint::simple("Entrée", 32, 32)],
    },
    ContinentEntry {
        label: "Raid — Repaire d'Onyxia",
        dir: "OnyxiaLairInstance",
        points: &[SpawnPoint::simple("Entrée", 32, 32)],
    },
    ContinentEntry {
        label: "Donjon — Maraudon",
        dir: "Mauradon",
        points: &[SpawnPoint::simple("Entrée", 32, 32)],
    },
    ContinentEntry {
        label: "Donjon — Gouffre de Rage (Ragefire Chasm)",
        dir: "OrgrimmarInstance",
        points: &[SpawnPoint::simple("Entrée", 32, 32)],
    },
    ContinentEntry {
        label: "Raid — Le Coeur du Magma (Molten Core)",
        dir: "MoltenCore",
        points: &[SpawnPoint::simple("Entrée", 32, 32)],
    },
    ContinentEntry {
        label: "Donjon — Ravage-Digue (Dire Maul)",
        dir: "DireMaul",
        points: &[SpawnPoint::simple("Entrée", 32, 32)],
    },
    // "WMO-only map" dungeons/raids (TBC, 2026-08-04): same single-fake-tile
    // WMO-only bake as the vanilla block above, but this content is
    // extra-client (Turtle never hosts TBC), so map ids are >= 100000 like
    // the ADT-tiled WotLK block further up. Complex-internal WDT names
    // (Auchindoun/Coilfang/Hellfire/Tempest Keep wings) don't map
    // unambiguously onto a real dungeon identity without a hosting server's
    // DB to cross-check against; those are marked "non confirmé".
    ContinentEntry {
        label: "Donjon — Auchindoun, aile démoniaque (non confirmé)",
        dir: "AuchindounDemon",
        points: &[SpawnPoint::simple("Entrée", 32, 32)],
    },
    ContinentEntry {
        label: "Donjon — Auchindoun, aile draenei (non confirmé)",
        dir: "AuchindounDraenei",
        points: &[SpawnPoint::simple("Entrée", 32, 32)],
    },
    ContinentEntry {
        label: "Donjon — Auchindoun, aile éthérée (non confirmé)",
        dir: "AuchindounEthereal",
        points: &[SpawnPoint::simple("Entrée", 32, 32)],
    },
    ContinentEntry {
        label: "Donjon — Auchindoun, aile des ombres (non confirmé)",
        dir: "AuchindounShadow",
        points: &[SpawnPoint::simple("Entrée", 32, 32)],
    },
    ContinentEntry {
        label: "Donjon — Réservoir de Coilfang, aile draenei (non confirmé)",
        dir: "CoilfangDraenei",
        points: &[SpawnPoint::simple("Entrée", 32, 32)],
    },
    ContinentEntry {
        label: "Donjon — Réservoir de Coilfang, aile marécage (non confirmé)",
        dir: "CoilfangMarsh",
        points: &[SpawnPoint::simple("Entrée", 32, 32)],
    },
    ContinentEntry {
        label: "Donjon — Réservoir de Coilfang, aile des pompes (non confirmé)",
        dir: "CoilfangPumping",
        points: &[SpawnPoint::simple("Entrée", 32, 32)],
    },
    ContinentEntry {
        label: "Raid — Caverne des Ecailles-Fangeuses (Serpentshrine Cavern)",
        dir: "CoilfangRaid",
        points: &[SpawnPoint::simple("Entrée", 32, 32)],
    },
    ContinentEntry {
        label: "Raid — Repaire de Gruul",
        dir: "GruulsLair",
        points: &[SpawnPoint::simple("Entrée", 32, 32)],
    },
    ContinentEntry {
        label: "Donjon — Citadelle des Flammes infernales, aile démoniaque (non confirmé)",
        dir: "HellfireDemon",
        points: &[SpawnPoint::simple("Entrée", 32, 32)],
    },
    ContinentEntry {
        label: "Donjon — Citadelle des Flammes infernales, aile militaire (non confirmé)",
        dir: "HellfireMilitary",
        points: &[SpawnPoint::simple("Entrée", 32, 32)],
    },
    ContinentEntry {
        label: "Raid — Antre de Magtheridon",
        dir: "HellfireRaid",
        points: &[SpawnPoint::simple("Entrée", 32, 32)],
    },
    ContinentEntry {
        label: "Donjon — Terrasse des Camerlingues, variante WMO-only (non confirmé)",
        dir: "Sunwell5Man",
        points: &[SpawnPoint::simple("Entrée", 32, 32)],
    },
    ContinentEntry {
        label: "Donjon — Faille Obscure, aile arcanique (The Arcatraz, non confirmé)",
        dir: "TempestKeepArcane",
        points: &[SpawnPoint::simple("Entrée", 32, 32)],
    },
    ContinentEntry {
        label: "Donjon — Faille Obscure, aile botanique (The Botanica, non confirmé)",
        dir: "TempestKeepAtrium",
        points: &[SpawnPoint::simple("Entrée", 32, 32)],
    },
    ContinentEntry {
        label: "Donjon — Faille Obscure, aile mécanique (The Mechanar, non confirmé)",
        dir: "TempestKeepFactory",
        points: &[SpawnPoint::simple("Entrée", 32, 32)],
    },
    ContinentEntry {
        label: "Raid — L'Œil (Tempest Keep)",
        dir: "TempestKeepRaid",
        points: &[SpawnPoint::simple("Entrée", 32, 32)],
    },
    ContinentEntry {
        label: "Donjon — Le Nexus, version 70 (non confirmé)",
        dir: "Nexus70",
        points: &[SpawnPoint::simple("Entrée", 32, 32)],
    },
];
