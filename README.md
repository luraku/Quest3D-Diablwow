<p align="center">
  <img src="assets/ui/fond_connexion.png" alt="Quest3D-Diablwow" width="100%" />
</p>

<h1 align="center">Quest3D-Diablwow <a href="https://buymeacoffee.com/luraku"><img src="https://cdn.buymeacoffee.com/buttons/v2/default-yellow.png" alt="Buy me a coffee" height="36" align="center" /></a> <a href="https://www.patreon.com/luraku"><img src="https://img.shields.io/badge/Patreon-luraku-F96854?style=for-the-badge&logo=patreon&logoColor=white" alt="Patreon" height="36" align="center" /></a></h1>

<p align="center">
  <img src="https://img.shields.io/badge/statut-IN%20PROGRESS-orange?style=for-the-badge" alt="Statut : en cours de développement" height="28" />
  <a href="https://www.anthropic.com/claude"><img src="https://img.shields.io/badge/Proudly%20made%20with-Claude-D97757?style=for-the-badge&logo=claude&logoColor=white" alt="Proudly made with Claude" height="28" /></a>
  <img src="https://img.shields.io/badge/licence-AGPL--3.0-blue?style=for-the-badge" alt="Licence AGPL-3.0" height="28" />
</p>

<p align="center">
  <b>Un client World of Warcraft 3.3.5a (Wrath of the Lich King) écrit en Rust avec le moteur Bevy, avec une vue du dessus façon Diablo, le jeu à deux sur un écran et un mode survie.</b>
</p>

<p align="center">
  <a href="docs/INSTALLATION.md">Installation</a> ·
  <a href="docs/guides/vue-diablo.md">Vue Diablo</a> ·
  <a href="docs/guides/deux-joueurs.md">Deux joueurs</a> ·
  <a href="docs/guides/survie.md">Survie</a> ·
  <a href="docs/guides/android.md">Android</a> ·
  <a href="docs/guides/web.md">Web</a> ·
  <a href="docs/guides/direct.md">Direct Twitch</a>
</p>

> [!NOTE]
> **Projet développé avec l'aide d'une intelligence artificielle.** Le code et la documentation de Quest3D ont
> été écrits en collaboration avec Claude (Anthropic), sous la direction et la relecture de l'auteur. Le
> projet est **en cours de développement** : attendez-vous à des manques et à des bugs.

> [!IMPORTANT]
> **Il vous faut votre propre client World of Warcraft 3.3.5a** (build 12340), obtenu légalement. Ce dépôt ne
> contient aucun fichier de Blizzard Entertainment : ni textures, ni modèles, ni sons, ni polices, ni tables, ni
> interface. Le client Quest3D lit tout dans les archives MPQ de **votre** installation, sur votre machine.
> Quest3D-Diablwow n'est ni affilié à Blizzard Entertainment ni approuvé par elle.

## Ce que c'est

Quest3D est un client de jeu natif : il lit directement les archives MPQ d'un client 3.3.5a, parle le protocole
d'un serveur 3.3.5a (AzerothCore, TrinityCore et compatibles) et exécute l'interface d'origine (FrameXML et Lua)
au lieu de la redessiner. Quest3D-Diablwow en est la version publique, centrée sur des façons de jouer que le jeu
d'origine n'a pas :

- **Vue du dessus façon Diablo** (touche `F6`) : caméra fixe au-dessus du héros, déplacement au clic gauche, stick
  analogique à la manette, décor qui s'estompe devant le héros et silhouette quand il est caché.
- **Deux joueurs sur un écran** : écran partagé, ou caméra commune en vue du dessus. Le joueur 1 au clavier et à la
  souris, le joueur 2 à la manette.
- **Mode survie** : une partie courte face à des vagues de créatures et à des boss, avec dix héros, des zones à
  débloquer, des cartes d'amélioration, des coffres et une armurerie.
- **Partie solo** : le client héberge lui-même un petit monde, sans serveur à installer.

## Captures

| | |
|:---:|:---:|
| ![Combat en vue du dessus](docs/captures/vue-diablo-combat.webp) | ![Survie : attaque en courant](docs/captures/survie-attaque-en-course.webp) |
| Combat en vue du dessus | Survie : attaque en courant |
| ![Survie sur Android : choix d'une carte](docs/captures/android-survie-cartes.webp) | ![Hurlevent, la porte](docs/captures/hurlevent-porte.webp) |
| Survie sur Android : choix d'une carte | Hurlevent, la porte |
| ![Hurlevent, le quartier commerçant](docs/captures/hurlevent-quartier-commercant.webp) | |
| Hurlevent, le quartier commerçant | |

Captures prises localement avec un client 3.3.5a.

## Plateformes

| Plateforme | Forme | Guide |
|---|---|---|
| Windows, macOS, Linux | client de bureau, launcher, serveur local | [Installation](docs/INSTALLATION.md) |
| Android (arm64, Android 11 ou plus récent) | APK construit sur votre ordinateur | [Android](docs/guides/android.md) |
| Navigateur | module WebAssembly, servi par le relais `quest3d-relais` | [Web](docs/guides/web.md) |

Rien n'est distribué en binaire : tout se construit depuis les sources.

## Fonctions

- **Monde** : terrain, bâtiments, modèles animés, eau, ciel, météo, post-traitements.
- **Jeu** : personnages, déplacement, combat, sorts et auras, talents, quêtes, butin, sacs, marchands, courrier,
  discussions, groupes, guildes ; interface d'origine et addons.
- **Au-delà du jeu d'origine** : vue du dessus, deux joueurs, survie, partie solo avec bots, serveur local
  (`quest3d-serveur`), API `Quest3D_*` pour les addons ([docs/api-quest3d.md](docs/api-quest3d.md)), direct
  Twitch depuis le client ([guide](docs/guides/direct.md)), traduction des dialogues et des quêtes du serveur
  par un service compatible LibreTranslate (`QUEST3D_TRANSLATE_URL`).
- **Launcher** (`quest3d-launcher`) : réglages, profils, lancements (« Jouer », « Jouer en solo », « Jouer à
  deux », « Mode survie ») et un parcours « Installation » qui guide la construction des bases et de l'APK.

## Démarrage rapide

```bash
git clone https://github.com/luraku/Quest3D-Diablwow.git
cd Quest3D-Diablwow
cargo build --release --bin quest3d
cargo build --release -p quest3d-launcher
cargo build --release -p quest3d-serveur
cargo run --release -p quest3d-launcher
```

Dans le launcher, indiquez le dossier `Data` de votre client, puis cliquez sur « Jouer en solo ». La partie solo
et la survie demandent des bases construites depuis les fichiers SQL d'AzerothCore : voir
[Installation, section 6](docs/INSTALLATION.md#6-construire-les-bases-du-solo-et-de-la-survie).

## Documentation

- [Installation](docs/INSTALLATION.md) : prérequis, compilation par plateforme, serveur, bases, launcher.
- Guides : [vue Diablo](docs/guides/vue-diablo.md), [deux joueurs](docs/guides/deux-joueurs.md),
  [survie](docs/guides/survie.md), [Android](docs/guides/android.md), [web](docs/guides/web.md),
  [direct Twitch](docs/guides/direct.md).
- [API des addons](docs/api-quest3d.md), [serveur local](quest3d-serveur/README.md),
  [launcher](quest3d-launcher/README.md).
- [Feuille de route](docs/ROADMAP.md).
- [Contribuer](CONTRIBUTING.md).

## Licence

Quest3D-Diablwow est un logiciel libre sous licence [GNU Affero General Public License v3.0](LICENSE)
(AGPL-3.0). Avis et crédits : [NOTICE](NOTICE). Licences des dépendances : `THIRD-PARTY.md`.

## Soutien

Quest3D-Diablwow est développé sur le temps libre de son auteur. Pour soutenir le projet :
[GitHub Sponsors](https://github.com/sponsors/luraku) · [Patreon](https://www.patreon.com/luraku) ·
[Buy me a coffee](https://buymeacoffee.com/luraku).

## Remerciements

Quest3D assemble des briques libres existantes ; sans elles, rien de tout ceci n'existerait. Merci à :

- **Moteur et rendu** : [Bevy](https://bevyengine.org) et [wgpu](https://wgpu.rs) (avec naga),
  [bevy_hanabi](https://github.com/djeedai/bevy_hanabi) pour les particules,
  [Avian](https://github.com/Jondolf/avian) pour la physique ;
- **Interface et scripts** : [Lua](https://www.lua.org) 5.1 et [mlua](https://github.com/mlua-rs/mlua) ;
- **Son et vidéo** : [rodio](https://github.com/RustAudio/rodio) et [cpal](https://github.com/RustAudio/cpal),
  [OpenH264](https://www.openh264.org) (Cisco) et [FFmpeg](https://ffmpeg.org) pour le direct ;
- **Réseau, données, web** : [Tokio](https://tokio.rs), [tungstenite](https://github.com/snapview/tokio-tungstenite),
  [rusqlite](https://github.com/rusqlite/rusqlite) et SQLite, [wasm-bindgen](https://github.com/rustwasm/wasm-bindgen),
  et toutes les autres dépendances listées dans `THIRD-PARTY.md` ;
- **Serveurs** : [AzerothCore](https://www.azerothcore.org), dont les fichiers SQL servent à construire les bases du
  solo et de la survie, et qui sert de référence pour le protocole ; [TrinityCore](https://www.trinitycore.org) et
  leurs communautés ;
- **Formats et données** : le [wiki wowdev](https://wowdev.wiki), [WoWDBDefs](https://github.com/wowdev/WoWDBDefs)
  (CC BY-SA 4.0) et [wow.export](https://github.com/Kruithne/wow.export) ;
- **Clients de référence** : [WoWee](https://github.com/Kelsidavis/WoWee), consulté comme référence de comportement
  (aucun code n'en est repris) ;
- **Traduction** : [LibreTranslate](https://libretranslate.com) et les services compatibles ;
- et à toutes celles et ceux qui testent, signalent et soutiennent le projet.

## Feuille de route

<p align="center"><a href="docs/ROADMAP.md"><img src="docs/roadmap/feuille-de-route.svg" alt="Feuille de route de Quest3D-Diablwow" width="100%" /></a></p>

Le détail, avec les dates prévisionnelles : [docs/ROADMAP.md](docs/ROADMAP.md).

<p align="center"><a href="https://buymeacoffee.com/luraku"><img src="https://cdn.buymeacoffee.com/buttons/v2/default-yellow.png" alt="Buy me a coffee" height="48" /></a> <a href="https://www.patreon.com/luraku"><img src="https://img.shields.io/badge/Patreon-luraku-F96854?style=for-the-badge&logo=patreon&logoColor=white" alt="Patreon" height="48" /></a></p>

<p align="center"><sub>World of Warcraft est une marque de Blizzard Entertainment, Inc. Quest3D-Diablwow n'est pas affilié à Blizzard Entertainment.</sub></p>
