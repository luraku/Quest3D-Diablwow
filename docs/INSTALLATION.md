# Installer Quest3D-Diablwow

Ce guide va de la machine vide jusqu'au premier personnage en jeu, sous **Windows**, **macOS** et **Linux**.
Android et le navigateur ont leur propre guide ([Android](guides/android.md), [web](guides/web.md)), qui
suppose les étapes 1 à 4 faites sur l'ordinateur.

Quest3D-Diablwow se construit depuis les sources : aucun binaire n'est distribué.

## Sommaire

1. [Ce qu'il vous faut](#1-ce-quil-vous-faut)
2. [Windows](#2-windows)
3. [macOS](#3-macos)
4. [Linux](#4-linux)
5. [Indiquer votre client](#5-indiquer-votre-client)
6. [Construire les bases du solo et de la survie](#6-construire-les-bases-du-solo-et-de-la-survie)
7. [Jouer en solo](#7-jouer-en-solo)
8. [Jouer sur un serveur](#8-jouer-sur-un-serveur)
9. [Le parcours « Installation » du launcher](#9-le-parcours--installation--du-launcher)
10. [Préparer les assets à l'avance (facultatif)](#10-préparer-les-assets-à-lavance-facultatif)
11. [Variantes PC : lumière RT et DLSS](#11-variantes-pc--lumière-rt-et-dlss)
12. [Mettre à jour](#12-mettre-à-jour)
13. [Dépannage](#13-dépannage)
14. [Où sont les fichiers](#14-où-sont-les-fichiers)

---

## 1. Ce qu'il vous faut

| Élément | Détail |
|---|---|
| **Client World of Warcraft 3.3.5a** | Build 12340, avec son dossier `Data` intact (les fichiers `.MPQ`). Un client avec des correctifs graphiques « HD » fonctionne aussi. Le dépôt ne fournit **aucune** donnée du jeu : tout est lu dans votre client. |
| **Carte graphique** | Vulkan (Windows, Linux), Metal (macOS) ou DirectX 12 (Windows), pilotes à jour. |
| **Espace disque** | Une vingtaine de Go pour la compilation (dossier `target`), en plus du client. |
| **Mémoire** | 8 Go minimum, 16 Go conseillés : la compilation en release est gourmande. |
| **Python 3** | Pour construire les bases du solo et de la survie (`scripts/importer_acore.py`, bibliothèque standard seulement). |
| **Réseau** | Pour télécharger Rust, les dépendances et les fichiers SQL d'AzerothCore. |

Quest3D est écrit en **Rust**, qui s'installe avec `rustup`. Le dépôt se récupère avec **Git**.

### Ce que vous compilez

Trois programmes, par **trois commandes séparées** (avec plusieurs `-p`, Cargo chercherait `--bin quest3d`
dans les autres paquets) :

| Commande | Programme |
|---|---|
| `cargo build --release --bin quest3d` | le client de jeu |
| `cargo build --release -p quest3d-launcher` | le launcher : réglages, profils, lancements, parcours d'installation |
| `cargo build --release -p quest3d-serveur` | le serveur local 3.3.5a (facultatif : la partie solo l'embarque déjà dans le client) |

Les exécutables arrivent dans `target/release/`.

Le client a deux fonctions actives par défaut : `direct` (diffusion Twitch, voir [le guide](guides/direct.md)) et
`traduction` (traduction des textes du serveur). Si leurs dépendances (`openh264`, `ring`) ne compilent pas sur
votre machine, retirez-les :

```bash
cargo build --release --bin quest3d --no-default-features
```

---

## 2. Windows

La construction sous Windows est récente : si une étape casse, signalez-le avec le message d'erreur.

### 2.1 Outils de compilation C++ (MSVC)

Rust sous Windows utilise l'éditeur de liens de Microsoft.

1. Téléchargez **Visual Studio Build Tools** : <https://visualstudio.microsoft.com/fr/visual-cpp-build-tools/>.
2. Cochez la charge **« Développement Desktop en C++ »**, avec **MSVC v143 (ou plus récent)** et un **SDK
   Windows 10 ou 11**.
3. Installez, puis **redémarrez** Windows.

### 2.2 Git

1. Installez Git pour Windows : <https://git-scm.com/download/win>.
2. Dans **PowerShell**, autorisez les chemins longs :

   ```powershell
   git config --global core.longpaths true
   ```

### 2.3 Rust

1. Lancez `rustup-init.exe` (<https://rustup.rs>) et acceptez l'installation par défaut (chaîne
   `x86_64-pc-windows-msvc`).
2. Rouvrez PowerShell, puis vérifiez :

   ```powershell
   rustc --version
   cargo --version
   ```

### 2.4 Récupérer et compiler

Choisissez un dossier **sans accent**, par exemple `E:\Jeux` :

```powershell
cd E:\Jeux
git clone https://github.com/luraku/Quest3D-Diablwow.git
cd Quest3D-Diablwow
cargo build --release --bin quest3d
cargo build --release -p quest3d-launcher
cargo build --release -p quest3d-serveur
```

> L'antivirus Windows ralentit beaucoup la compilation. Vous pouvez exclure le dossier `target` de l'analyse en
> temps réel (Sécurité Windows > Protection contre les virus et menaces > Exclusions).

Le dossier `Data` de votre client ressemble à `E:\Wow\World of Warcraft 3.3.5a\Data`. Passez à la
[section 5](#5-indiquer-votre-client).

---

## 3. macOS

Mac Apple Silicon ou Intel ; le rendu passe par Metal.

```bash
xcode-select --install
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source "$HOME/.cargo/env"
cd ~
git clone https://github.com/luraku/Quest3D-Diablwow.git
cd Quest3D-Diablwow
cargo build --release --bin quest3d
cargo build --release -p quest3d-launcher
cargo build --release -p quest3d-serveur
```

Mettez toujours le chemin du client **entre guillemets** dans le Terminal (il contient des espaces). Si macOS
bloque l'accès au dossier du client (Documents, Bureau, disque externe), autorisez le Terminal dans Réglages
Système > Confidentialité et sécurité > Accès complet au disque.

---

## 4. Linux

X11 ou Wayland, avec un pilote **Vulkan** (Mesa pour AMD et Intel, ou le pilote NVIDIA).

<details open>
<summary><b>Ubuntu, Debian, Linux Mint, Pop!_OS</b></summary>

```bash
sudo apt update
sudo apt install build-essential pkg-config git curl python3 \
  libasound2-dev libudev-dev libwayland-dev libxkbcommon-dev \
  mesa-vulkan-drivers vulkan-tools
```
</details>

<details>
<summary><b>Fedora</b></summary>

```bash
sudo dnf install gcc gcc-c++ make pkgconf-pkg-config git curl python3 \
  alsa-lib-devel systemd-devel wayland-devel libxkbcommon-devel \
  mesa-vulkan-drivers vulkan-tools
```
</details>

<details>
<summary><b>Arch Linux, Manjaro, SteamOS (mode bureau)</b></summary>

```bash
sudo pacman -S --needed base-devel pkgconf git curl python \
  alsa-lib systemd-libs wayland libxkbcommon \
  vulkan-icd-loader vulkan-tools
# puis le pilote de votre carte : vulkan-radeon, vulkan-intel ou nvidia-utils
```
</details>

Vérifiez que Vulkan voit votre carte (`vulkaninfo --summary`), puis installez Rust par `rustup` (celui de la
distribution est souvent trop ancien pour Bevy) et compilez :

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source "$HOME/.cargo/env"
cd ~
git clone https://github.com/luraku/Quest3D-Diablwow.git
cd Quest3D-Diablwow
cargo build --release --bin quest3d
cargo build --release -p quest3d-launcher
cargo build --release -p quest3d-serveur
```

Sous Linux, la casse compte : le dossier s'appelle `Data`, pas `data`. Pour le Steam Deck, voir
`scripts/steamdeck/README.md`.

---

## 5. Indiquer votre client

Toutes les commandes suivantes se lancent **depuis le dossier du dépôt** : le client y cherche `assets/` (sinon,
définissez `BEVY_ASSET_ROOT` sur ce dossier). Dans les exemples, `<Data>` est le chemin du dossier `Data` de votre
client, entre guillemets.

Le client cherche le dossier `Data` dans cet ordre :

1. la variable d'environnement `QUEST3D_MPQ_CLIENT` ;
2. le champ `mpq_dir` de `connection.json` (le launcher l'écrit, voir [section 14](#14-où-sont-les-fichiers)) ;
3. sinon `./Data`, `/Applications/World of Warcraft/Data` ou `C:\Program Files (x86)\World of Warcraft\Data`.

Le plus simple : lancez le launcher et indiquez le dossier dans l'onglet **Données du client**.

```bash
cargo run --release -p quest3d-launcher
```

En ligne de commande :

```bash
export QUEST3D_MPQ_CLIENT="<Data>"          # macOS, Linux
$env:QUEST3D_MPQ_CLIENT = "<Data>"          # PowerShell
```

Au premier lancement, le client compile l'interface d'origine, calcule les effets de sorts et prépare les polices
depuis les MPQ, puis range le tout dans un cache propre à ce client (voir [section 10](#10-préparer-les-assets-à-lavance-facultatif)).
Ce premier lancement prend donc quelques minutes de plus.

---

## 6. Construire les bases du solo et de la survie

La partie solo, le serveur local et le mode survie lisent le monde (créatures, objets, quêtes, butin) dans des
bases SQLite. Ces bases contiennent des données tirées d'AzerothCore et du jeu : **elles ne sont pas dans le
dépôt**, vous les construisez chez vous depuis les fichiers SQL d'AzerothCore
(`data/sql/base/db_world/*.sql` du dépôt `azerothcore-wotlk`).

Le parcours « Installation » du launcher le fait pour vous ([section 9](#9-le-parcours--installation--du-launcher)).
À la main :

```bash
# les fichiers SQL : un clone d'AzerothCore suffit
git clone --depth 1 https://github.com/azerothcore/azerothcore-wotlk.git ../azerothcore-wotlk
SQL=../azerothcore-wotlk/data/sql/base/db_world

python3 scripts/importer_acore.py --source "$SQL" --zone-nom elwynn  --sortie tests_data/acore/elwynn.sqlite
python3 scripts/importer_acore.py --source "$SQL" --zone-nom durotar --sortie tests_data/acore/durotar.sqlite
python3 scripts/importer_acore.py --source "$SQL" --sortie tests_data/acore/monde_complet.sqlite
```

| Base | Rôle |
|---|---|
| `tests_data/acore/elwynn.sqlite`, `durotar.sqlite` | une zone de départ chacune |
| `tests_data/acore/monde_complet.sqlite` | tout le monde (environ 80 Mo) : employée en priorité quand elle existe ; la survie en a besoin pour ses zones hors d'Elwynn et de Durotar, ses donjons et ses raids |

Le serveur (et la partie solo) prend `--base <fichier>` ou `QUEST3D_SERVEUR_BASE` s'ils sont donnés, sinon
`monde_complet.sqlite` si elle existe, sinon `<zone>.sqlite`. `QUEST3D_SERVEUR_DONNEES` remplace le dossier
`tests_data/acore`. `python3 scripts/importer_acore.py --indexer <base>` ajoute les index à une base existante.

---

## 7. Jouer en solo

Le solo ne demande **aucun serveur** : le client héberge lui-même le monde (Elwynn ou Durotar), avec ses
créatures, ses quêtes et le combat, puis entre directement en jeu.

- **Launcher** : « Jouer en solo ». La zone et le nombre de bots se règlent dans le profil.
- **Ligne de commande** :

  ```bash
  cargo run --release --bin quest3d -- --solo --solo-zone elwynn --solo-bots 3
  ```

`--solo-zone` accepte `elwynn` ou `durotar` ; `--solo-bots` fixe le nombre de joueurs factices.

Pour la survie, ajoutez `--survie` (ou « Mode survie » dans le launcher) : voir le [guide de la survie](guides/survie.md).
Pour la vue du dessus, appuyez sur `F6` en jeu : voir le [guide de la vue Diablo](guides/vue-diablo.md).

---

## 8. Jouer sur un serveur

### Serveur AzerothCore (ou compatible 3.3.5a)

1. Créez un compte. Sur un AzerothCore installé chez vous, dans la console du `worldserver` :

   ```
   account create MonCompte MonMotDePasse
   ```

2. Dans le launcher, onglet **Compte**, renseignez l'adresse du serveur, le port d'authentification (3724 par
   défaut) et votre compte.
3. Cliquez sur **Jouer**. Sur l'écran de connexion, entrez le mot de passe, choisissez le royaume, puis un
   personnage.

Sans le launcher : `cargo run --release --bin quest3d`. Au premier lancement, le client crée `connection.json`,
où vous pouvez mettre l'adresse, le compte et `mpq_dir`.

### Serveur local `quest3d-serveur`

Pour jouer à plusieurs sur le même réseau, à deux sur un écran, ou pour garder le monde entre deux lancements :

```bash
cargo run --release -p quest3d-serveur -- --zone elwynn --bots 3
```

Connectez ensuite le client sur `127.0.0.1` avec le compte par défaut `quest3d` (mot de passe `quest3d`).
`--compte NOM:MOTDEPASSE` le remplace, et se répète pour plusieurs comptes. Ports par défaut : 3724
(authentification) et 8085 (monde), à changer par `--port-auth` et `--port-monde`. Toutes les options :
[quest3d-serveur/README.md](../quest3d-serveur/README.md). Ce serveur n'est pas fait pour être exposé sur
Internet.

En ligne, le rendu est complet par défaut. Pour gagner en fluidité, choisissez le préréglage classique dans les
options (CVar `quest3dGraphicsPreset`).

---

## 9. Le parcours « Installation » du launcher

Le launcher a un bouton **Installation**, à côté des versions, qui enchaîne cinq étapes. Chaque action ne part que
sur son bouton ; rien ne touche le téléphone ni le réseau sans clic.

| Étape | Ce qu'elle fait |
|---|---|
| **Outillage** | détecte `cargo`, `cargo ndk`, le SDK et le NDK Android (`ANDROID_HOME`, `ANDROID_NDK_HOME`), `adb`, Python 3, `curl`, et pour le DLSS `VULKAN_SDK` et `DLSS_SDK` ; donne le lien de ce qui manque. « Redetecter les outils » relit après une installation. |
| **Client WotLK 3.3.5a** | dossier `Data`, variante d'assets `normale` ou `hd` (et le dossier des personnages HD s'il existe), taille à transférer sur un téléphone. |
| **Bases SQLite (AzerothCore)** | source : un clone d'AzerothCore (sa racine ou son `db_world`), ou « Telecharger les dumps » (les seules tables lues par `importer_acore.py`, depuis le dépôt `azerothcore-wotlk`) ; puis « Construire et indexer les bases » : les trois bases de la [section 6](#6-construire-les-bases-du-solo-et-de-la-survie). |
| **APK Android** | « Compiler l'APK », « Installer l'APK », « Mesurer la place libre », « Pousser les donnees » (voir le [guide Android](guides/android.md)). La poussée reste désactivée tant que la place libre n'est pas mesurée ou si elle ne suffit pas. |
| **RTX / DLSS (PC NVIDIA)** | facultatif : « Construire quest3d avec DLSS » (voir [section 11](#11-variantes-pc--lumière-rt-et-dlss)). |

« Enregistrer » garde ces réglages dans le profil du launcher ; ils ne sont pas transmis au client.

---

## 10. Préparer les assets à l'avance (facultatif)

Le client prépare lui-même ses assets au premier lancement et les garde en cache :

| Système | Dossier du cache |
|---|---|
| Windows | `%LOCALAPPDATA%\quest3d\cache\` |
| macOS | `~/Library/Caches/quest3d/` |
| Linux | `~/.cache/quest3d/` (ou `$XDG_CACHE_HOME/quest3d/`) |

`QUEST3D_CACHE_DIR` choisit un autre dossier ; changer de client produit un autre cache ; supprimer le dossier
force tout à se recalculer.

Pour tout préparer d'avance (ou copier les assets sur une autre machine) : onglet **GenAssets** du launcher, ou

```bash
cargo run --release -p quest3d-assets -- --client "<Data>" --profil wotlk-stock
```

Profils : `wotlk-stock` (client d'origine), `wotlk-hd` (client avec correctifs HD). Options : `--diagnostic` (ce
qui est fait, manque ou est périmé), `--etapes ui,polices` (seulement certaines étapes : `ui`, `polices`,
`modeles`, `vfx`, `amorces` ou `toutes`), `--forcer` (tout refaire), `--constater` (enregistrer des assets copiés
d'une autre machine).

---

## 11. Variantes PC : lumière RT et DLSS

Deux variantes du client, pour PC Windows et Linux :

| Variante | Commande | Ajoute | Prérequis |
|---|---|---|---|
| `rt` | `cargo build --release --bin quest3d --features rt` | lumière en temps réel par lancer de rayons (Solari), option `quest3dSolari` | carte compatible lancer de rayons |
| `dlss` | `cargo build --release --bin quest3d --features dlss` | `rt`, plus DLSS (option `quest3dDlss`) | carte NVIDIA RTX, rendu Vulkan |

La variante `dlss` demande, sur la machine qui compile : le **SDK DLSS** de NVIDIA (version attendue par la crate
`dlss_wgpu` 6.0.0) désigné par `DLSS_SDK`, le **SDK Vulkan** (`VULKAN_SDK`, <https://vulkan.lunarg.com/sdk/home>)
et **clang** (pour `bindgen`). Pour jouer, copiez vous-même la bibliothèque DLSS du SDK (`nvngx_dlss.dll` sous
Windows) à côté de l'exécutable : elle n'est jamais redistribuée par ce dépôt.

---

## 12. Mettre à jour

```bash
git pull
cargo build --release --bin quest3d
cargo build --release -p quest3d-launcher
cargo build --release -p quest3d-serveur
```

---

## 13. Dépannage

| Symptôme | Cause probable et solution |
|---|---|
| `linker 'link.exe' not found` (Windows) | Build Tools C++ absents, ou Windows pas redémarré : [2.1](#21-outils-de-compilation-c-msvc). |
| Erreur sur `openh264` ou `ring` | `--no-default-features` : seuls le direct Twitch et la traduction disparaissent. |
| `Filename too long` pendant `git clone` (Windows) | `git config --global core.longpaths true`, puis recommencez. |
| `alsa.pc not found`, `libudev` introuvable (Linux) | Paquets de développement manquants : [section 4](#4-linux). |
| `No suitable adapter`, `Unable to find a GPU` | Pilote graphique absent ou ancien ; sous Linux, `vulkaninfo --summary`. |
| Le client ne trouve pas `assets` | Lancez-le depuis le dossier du dépôt, ou définissez `BEVY_ASSET_ROOT`. |
| Solo ou survie sans créatures, ou en échec | Les bases manquent : [section 6](#6-construire-les-bases-du-solo-et-de-la-survie). |
| Connexion refusée | Adresse, port 3724 et pare-feu. En solo, il n'y a rien à régler. |
| Compilation arrêtée faute de mémoire | `cargo build --release -j 2 --bin quest3d`. |
| Jeu peu fluide | Préréglage classique, distance de vue réduite. `QUEST3D_PROFIL_SYSTEMES=1` écrit un rapport de performances. |

Les journaux sont dans `logs/` du dépôt, ou dans `QUEST3D_LOGS_DIR`. Joignez-les à vos rapports.

---

## 14. Où sont les fichiers

Dossier de configuration :

| Système | Dossier |
|---|---|
| Windows | `%APPDATA%\quest3d\` |
| macOS | `~/Library/Application Support/quest3d/` |
| Linux | `~/.config/quest3d/` |

| Fichier | Contenu |
|---|---|
| `connection.json` | serveur, compte, dossier du client (`mpq_dir`) |
| `cvars.json` | réglages du jeu et options Quest3D |
| `keybindings.json` | raccourcis clavier |
| `launcher/<profil>.json` | profils du launcher |

Dans le dossier du dépôt :

| Chemin | Contenu |
|---|---|
| `tests_data/acore/` | bases du solo et de la survie (construites chez vous) |
| `WTF/` | personnages du serveur local, réglages du direct (`stream.json`), packs de textures |
| `logs/` | journaux du client |
| `target/release/` | exécutables |

Variables d'environnement :

| Variable | Rôle |
|---|---|
| `QUEST3D_MPQ_CLIENT` | dossier `Data` du client 3.3.5a |
| `BEVY_ASSET_ROOT` | dossier qui contient `assets/`, si vous lancez le client d'ailleurs |
| `QUEST3D_CACHE_DIR` | dossier du cache des assets |
| `QUEST3D_SERVEUR_BASE`, `QUEST3D_SERVEUR_DONNEES` | base du serveur local, dossier des bases |
| `QUEST3D_TEXTURE_PACK` | dossier d'un pack de textures |
| `QUEST3D_LOGS_DIR` | dossier des journaux |
| `QUEST3D_PROFIL_SYSTEMES` | `1` pour un rapport de performances |
| `QUEST3D_TRANSLATE_URL`, `QUEST3D_TRANSLATE_KEY`, `QUEST3D_TRANSLATE_TARGET` | service de traduction compatible LibreTranslate, clé, langue cible (`fr` par défaut) |
