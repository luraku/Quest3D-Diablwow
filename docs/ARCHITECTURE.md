# Quest3D — Architecture, dépendances et données

État relevé le 28 septembre 2026, mis à jour le 7 novembre 2026 (branche `optim`) pour les
données : §3.2, §4, §5 et §7. Ce document décrit ce que le produit est, ce dont il a besoin pour
tourner, d'où vient chaque fichier, et ce qui reste à produire hors du client pour une release
autonome. Les décisions citées (DEC-xxx) vivent dans
`quest-manager/tickets/decisions/`.

---

## 1. Ce qu'est Quest3D

Un client World of Warcraft 3.3.5a (build 12340) réécrit en Rust sur le moteur
Bevy 0.20. Il lit **directement les archives MPQ du client officiel** (terrain,
modèles, textures, tables DBC, interface), parle le protocole réseau 3.3.5a à
un serveur AzerothCore, et exécute l'interface d'origine (FrameXML compilé en
Lua, VM Lua 5.1) plutôt que de la redessiner. Les nouveautés propres au projet
(caméra tactique, options, lecteur MP3, plaques texturées) sont des addons Lua
et des services Rust pilotés par CVars (DEC-039).

Trois profils d'interface sont prévus : `wotlk-stock` (défaut), `wotlk-hd`,
`ascension`. Deux sources de monde : `mpq` (défaut, DEC-012) et `bake`
(données pré-calculées par l'ancien pipeline Python, conservées pour l'écran
partagé de comparaison, DEC-015).

---

## 2. Cartographie du dépôt

```
Quest3D/
├── Cargo.toml                 workspace, binaire principal `quest3d`
├── src/                       binaire : boucle de jeu Bevy, monde, réseau, hôte UI (63 600 lignes)
│   ├── main.rs                options CLI, enregistrement des plugins et systèmes
│   ├── gui_host.rs            hôte de l'interface Lua (montage des familles FrameXML)
│   ├── gui_bridge.rs          VM Lua ↔ Bevy : entrées, synchronisation d'état
│   ├── net_entities.rs        entités du monde depuis SMSG_UPDATE_OBJECT
│   ├── world_source.rs        choix mpq / bake, détection des clients
│   ├── *_native.rs (24)       anciens écrans Rust, derrière --ui-legacy, en retrait (TSK-689)
│   ├── bin/gui_preview.rs     banc de validation UI (interactif + headless)
│   ├── bin/vfx_preview.rs     catalogue et prévisualisation des effets de sorts
│   ├── bin/npc_preview.rs     validation visuelle des créatures
│   └── bin/{auth,world}_probe verify_*  sondes réseau et données
├── quest3d-mpq/               archives MPQ : lecture, chiffrement, priorités de patchs (sans Bevy)
├── quest3d-formats/           formats BLP, DDS, DBC, DB2, ADT/WDT, WMO, M2, Light (sans Bevy, TSK-1425)
├── quest3d-casc/              lecture CASC/CDN (clients récents, DEC-016), sans Bevy
├── quest3d-net/               protocole auth + world 3.3.5a, opcodes, update fields (sans Bevy)
├── quest3d-char/              composition d'apparence (races, géosets, textures) (sans Bevy)
├── quest3d-world/             structures monde partagées (sans Bevy)
├── quest3d-anim/              interpolation des pistes M2, squelettes (sans Bevy)
├── quest3d-combat/            classification des sorts, mécaniques (sans Bevy)
├── quest3d-lua/               VM Lua 5.1 (mlua vendored), API Blizzard, chargeur TOC (sans Bevy)
├── quest3d-gui/               parseur FrameXML, solveur d'ancres, arène de widgets, rendu 2D Bevy
├── quest3d-vfx/               effets de sorts : catalogue, particules GPU (bevy_hanabi), projectiles
├── quest3d-monde/             types partagés du monde : TerrainMaterial, WorldDataSource, WorldTile, Placement (TSK-1426)
├── quest3d-bake/              lecteur de la source de monde « bake » (legacy, reliquat)
├── quest3d-features/          nouveautés du client : registre de CVars, services (DEC-039, en cours)
├── assets/                    données d'exécution (voir §4)
├── Interface/AddOns/          addons Lua du projet livrés tels quels (Quest3D_MP3Player)
├── scripts/                   verifier_opcodes.py (contrôle contre AzerothCore), sync-net-wasm.sh
└── screenshots/, logs/        sorties locales (ignorées par git)
```

Neuf crates sur treize n'ont aucune dépendance à Bevy : c'est ce qui rend le
moteur remplaçable et les tests rapides (753 tests `#[test]` au 28/09).

---

## 3. Dépendances

### 3.1 Pour construire

| Dépendance | Rôle | Remarque |
| --- | --- | --- |
| Rust stable (édition 2021), Cargo | tout le code | |
| Compilateur C | `mlua` avec feature `vendored` compile Lua 5.1 | Xcode CLT sur macOS, `build-essential` sur Linux, MSVC sur Windows |
| Bibliothèques système Bevy | fenêtrage, audio, GPU | macOS : rien de plus. Linux : `libasound2-dev`, `libudev-dev`, pilotes Vulkan. Windows : rien de plus |
| ~~Python 3.10+~~ | plus nécessaire pour jouer | le générateur d'assets est en Rust (`quest3d-assets`, §5) ; Python ne sert plus qu'à des outils de développement (`scripts/importer_acore.py`, `verifier_opcodes.py`) |

Crates principaux : `bevy 0.20`, `avian3d 0.8` (physique), `bevy_hanabi 0.20`
(particules GPU), `mlua 0.10` (Lua 5.1), `quick-xml` (parseur FrameXML),
`rusqlite` (cache monde, DEC-008), `rodio` (audio), `serde_json`.
Aucun profil `[profile.release]` n'est défini à ce jour (voir TSK-690).

### 3.2 Pour jouer

| Dépendance | Obligatoire | Où le client la cherche aujourd'hui |
| --- | --- | --- |
| **Client WoW 3.3.5a (build 12340), dossier `Data/`** | oui | `connection.json` → `mpq_dir`, ou variable `QUEST3D_MPQ_CLIENT`, ou choix dans le launcher ; sous Android `/sdcard/Quest3D/Data` |
| Serveur 3.3.5a (AzerothCore et compatibles) | non | `connection.json` → `host`, `port` ; sans serveur, la partie solo héberge le monde dans le client (`--solo`) |
| Compte de jeu | avec un serveur | saisi à l'écran de connexion |
| Données « bake » | non (source `bake`, écran partagé, legacy) | `QUEST3D_OBJECTS_DIR` |
| WoWee (client C++ de référence) | non, développement seulement | comparaison des opcodes et des tables |

Archives MPQ lues, dans l'ordre du client (TSK-678) : `common.MPQ`,
`common-2.MPQ`, `expansion.MPQ`, `lichking.MPQ`, `patch.MPQ`, `patch-2.MPQ`,
`patch-3.MPQ`, puis `enUS/locale-enUS.MPQ`, `enUS/expansion-locale-enUS.MPQ`,
`enUS/lichking-locale-enUS.MPQ`, `enUS/patch-enUS.MPQ`, `enUS/patch-enUS-2.MPQ`,
`enUS/patch-enUS-3.MPQ`. Les patchs HD (`patch-V.mpq` et autres) sont
facultatifs et montés s'ils existent.

Les chemins propres à une machine ont disparu du code (TSK-708) : tout passe par la configuration,
une variable d'environnement ou la détection du client.

### 3.3 Fichiers de configuration de l'utilisateur

Répertoire `dirs::config_dir()/quest3d/` (macOS :
`~/Library/Application Support/quest3d/`, Linux : `~/.config/quest3d/`) :

| Fichier | Contenu |
| --- | --- |
| `connection.json` | serveur, compte, `mpq_dir`, `pipeline_mode` (mpq/bake), CDN |
| `display_settings.json` | mode d'affichage (sans bordure, exclusif, fenêtré) |
| `keybindings.json` | touches moteur (mouvement, caméra) |
| `bindings_lua.json` | touches du client réassignées (`SaveBindings`) |
| `cvars.json` | CVars du client et `quest3d*` (registre de `quest3d-features`) |
| `disposition.json` | positions des cadres déplaçables par personnage |

---

## 4. Données d'exécution : d'où vient chaque fichier

Le principe a changé depuis septembre. Quest3D **n'extrait presque plus rien** du client : il lit
les MPQ à l'exécution et ne prépare, une fois par machine, que ce qu'il ne sait pas encore lire tel
quel. Le dossier `assets/` du dépôt ne contient plus que le contenu du projet (12 Mo : shaders,
illustrations, fixtures de test) ; il pesait 1,8 Go fin septembre.

### 4.1 Lu dans les MPQ à l'exécution (aucune extraction)

- **Monde** : terrain (`.adt`, `.wdt`), bâtiments (`.wmo`), décors et créatures (`.m2`, `.skin`,
  `.anim`), textures (`.blp`), minicartes, liquides, lumières (`Light.dbc`).
- **Personnages** : l'avatar, les autres joueurs et leurs armes sont lus en **M2 natif** (DEC-011
  levée) ; les anciens GLB précalculés ne sont plus nécessaires.
- **Tables** : toutes les tables `DBFilesClient/*.dbc` (sorts, icônes, talents, objets, zones,
  races, musique…), et les DB2 des clients récents par `quest3d-casc`.
- **Effets de sorts** : les modèles d'effet animés (TSK-1094) sont chargés avec leur squelette
  depuis les MPQ.
- **Son** : musiques et ambiances de zone, voix, sons des sorts et des décors.
- **Interface** : textures, `GlobalStrings.lua` et sources FrameXML (lues par le générateur, §4.2).

### 4.2 Calculé au premier lancement (zéro extraction, 2026-11-08)

Ce que le client ne lit pas tel quel est désormais **calculé par lui-même au lancement**, depuis les
MPQ, puis gardé dans un cache propre au client (empreinte de ses archives) : `QUEST3D_CACHE_DIR`, sinon
`%LOCALAPPDATA%\quest3d\cache` (Windows), `~/Library/Caches/quest3d` (macOS) ou `~/.cache/quest3d`
(Linux). Un client inchangé réutilise le cache ; rien n'est écrit dans le dépôt (`src/zero_extraction.rs`).

| Donnée | Ticket | Calcul | Variable du chemin |
| --- | --- | --- | --- |
| Effets de sorts (chaîne `Spell → SpellVisual → kits`, émetteurs, géométrie, textures) | TSK-1028 | `quest3d_assets::vfx` | `VFX_ASSET_ROOT` |
| Interface d'origine compilée en Lua (compilateur Rust `quest3d_lua::framexml`) | TSK-1030 | étape `ui` du générateur | `QUEST3D_UI_CACHE` |
| Polices du client | TSK-1124 | étape `polices` | `QUEST3D_POLICES_DIR` |
| Avatars des joueurs | TSK-1029 | aucun : M2 natif lu directement | |

### 4.3 Le générateur, devenu facultatif

`quest3d-assets` (Rust, aussi dans l'onglet GenAssets du launcher) fait les mêmes calculs à l'avance
dans `assets/` local, ignoré par git, et les note dans `assets/generated.json` : pour éviter
l'attente du premier lancement, ou préparer une machine depuis une autre (`--constater`). Étapes :
`ui`, `polices`, `modeles` (constat du M2 natif), `vfx`, `amorces` et `textures` (BC7, TSK-1166),
toutes en Rust depuis TSK-1117 ; plus aucun script Python.

### 4.4 Ce que cela signifie pour une release

- **Redistribution.** Le dépôt public ne contient plus aucune donnée dérivée de Blizzard : les règles
  de `publication/` les excluent et le générateur les produit sur la machine de l'utilisateur.
- **Poids.** Le dépôt ne porte que les assets propres au projet ; tout ce qui dérive du client est
  calculé au premier lancement dans le cache de l'utilisateur.
- **Scripts.** Aucun script Python n'est nécessaire pour jouer.

---

## 5. Outils de préparation

Les cinquante scripts Python de `quest-manager/backend/scripts/` ne sont plus nécessaires pour
jouer. Leur rôle est repris par le crate `quest3d-assets` :

```
quest3d-assets/
├── src/client.rs        détection du client (archives, langue, client HD ou personnalisé, empreinte)
├── src/interface.rs     étape ui : inventaire, compilation FrameXML en Rust, retouches, comparaison
├── src/polices.rs       étape polices
├── src/modeles.rs       étape modeles : constat du M2 natif
├── src/generation.rs    generated.json et diagnostic (lu par le client au démarrage)
├── src/execution.rs     enchaînement des étapes, partagé avec l'onglet GenAssets du launcher
└── addons/              addons du projet, embarqués dans le binaire
```

Un seul point d'entrée :
`cargo run --release -p quest3d-assets -- --client <Data> --profil wotlk-stock`
(`--diagnostic`, `--constater`, `--forcer`, `--etapes`). Le mode opératoire complet est dans
[`INSTALLATION.md`](INSTALLATION.md). Les scripts de bake restent dans quest-manager pour les
visualiseurs web et la source de monde `bake`.

---

## 6. Flux d'exécution

```
connection.json ─► MpqSet (archives dans l'ordre du client)
                      │
   ┌──────────────────┼───────────────────────────┐
   ▼                  ▼                           ▼
quest3d-mpq        quest3d-lua                 quest3d-net
ADT/WMO/M2/BLP/DBC  charge assets/ui/compiled_lua  auth ─► realm ─► world (AzerothCore)
   │                + Interface/AddOns              │
   ▼                  │                             ▼
tiles.rs, placements  ▼                        net_entities.rs ─► entités, PlayerStats,
m2_loader, wmo_loader gui_host.rs (familles)      auras, sorts, inventaire
   │                  │                             │
   ▼                  ▼                             ▼
Bevy 3D (avian3d,   quest3d-gui (arène → sprites,  gui_bridge.rs : snapshot Lua,
bevy_hanabi VFX)    texte, rendu vers texture)     événements FrameXML, intentions → WorldCommand
```

Options de lancement : `--ui-legacy` (ancien chemin natif), `--profile
<wotlk-stock|wotlk-hd|ascension>`, `--window-size WxH`, `--auto-login`,
`--hidden-window` (harnais). Variables : `QUEST3D_MPQ_CLIENT`,
`QUEST3D_DATA_SOURCE=mpq|bake`, `QUEST3D_OBJECTS_DIR`, `QUEST3D_UI_LEGACY`,
`QUEST3D_LOG=gui=debug,…`, `QUEST3D_TRACE_GUI_WIDGET=<motif>`,
`VFX_PROFILE`, `VFX_ASSET_ROOT`, `QUEST3D_CDN_PRODUCT/REGION` (CASC).

---

## 7. Ce qui manque pour une release autonome (résumé)

| # | Manque | État au 7 novembre | Ticket |
| --- | --- | --- | --- |
| 1 | Chemins codés en dur → une résolution unique (config, variable, détection) | fait | TSK-708 |
| 2 | Outils de génération rapatriés avec un point d'entrée unique | fait, en Rust (`quest3d-assets`) | TSK-1009, TSK-1010 |
| 3 | `assets/` dérivés de Blizzard sortis de git, générés localement | fait | TSK-708, TSK-1009 |
| 4 | Mot de passe en clair dans `connection.json` | fait : saisi à l'écran de connexion, jamais écrit sur le disque | |
| 5 | Profil `[profile.release]`, binaire empaqueté par OS | à faire (APK Android déjà construit) | TSK-690 O5 |
| 6 | Fin de DEC-011 (avatar en M2 natif) pour supprimer les GLB | fait | TSK-1009 étape 4 |
| 7 | `README.md` de la racine pour l'utilisateur final | fait (page de présentation et `INSTALLATION.md`) | |
| 8 | Zéro extraction : polices, interface et effets lus ou construits à l'exécution | fait (2026-11-08) | TSK-1028, 1030, 1117, 1124 |

## Interface : natif ou Lua, une seule bascule (TSK-928)

Toutes les familles d'interface (`gui_host::UiFamily`) demarrent en Lua (DEC-038) ;
`--ui-legacy` les remet toutes en natif. Chaque systeme `*_native.rs` est ordonnance
dans `main.rs` sous la seule condition `gui_host::famille_native(UiFamily::X)` : il ne
tourne pas quand sa famille est en Lua, et ne verifie plus le registre lui-meme.
Les systemes natifs sans famille propre (`trainer_native`, `settings_native`,
`mirror_timer_native`) tournent toujours ; `hud_native::sync_native_hud_system`
arbitre famille par famille. Familles natives supprimees : aucune pour l'instant.
Le montage des familles Lua et des addons tiers (TSK-928 etape 0) vit dans
`src/montage_lua.rs` (`monter_les_familles_lua_system`), enchaine apres
`hud_native::setup_native_hud_system` ; `hud_native.rs` ne compose plus que l'arene native.
