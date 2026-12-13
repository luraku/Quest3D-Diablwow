# Android

Le client tourne sur un téléphone ou une tablette Android **arm64, Android 11 ou plus récent**. L'APK se construit
sur votre ordinateur ; les données de **votre** client 3.3.5a sont copiées sur l'appareil, jamais dans l'APK.
Sources : `android/` (projet Gradle, application `fr.quest3d`) et `scripts/android/`.

Faites d'abord les étapes 1 à 4 de l'[Installation](../INSTALLATION.md) sur l'ordinateur, et la
[section 6](../INSTALLATION.md#6-construire-les-bases-du-solo-et-de-la-survie) si vous voulez la partie solo ou
la survie sur l'appareil.

## 1. Outils

```bash
rustup target add aarch64-linux-android
cargo install cargo-ndk
export ANDROID_NDK_HOME=/chemin/vers/le/ndk        # NDK r26 ou plus récent
export ANDROID_HOME=/chemin/vers/le/sdk-android    # pour Gradle
```

Il faut aussi un **JDK 17 ou 21** pour Gradle (un JDK plus récent le casse) et `adb` (outils de plateforme du SDK
Android). Sur macOS, le SDK Android installé à son emplacement par défaut et son NDK le plus récent sont trouvés seuls.

Le parcours **Installation** du launcher détecte ces outils et donne le lien de ce qui manque
([Installation, section 9](../INSTALLATION.md#9-le-parcours--installation--du-launcher)).

## 2. Construire l'APK

Depuis la racine du dépôt :

```bash
./scripts/android/build.sh
```

Le script compile la bibliothèque du client pour `arm64-v8a` (sans le direct Twitch ni la traduction), la range
dans `android/app/src/main/jniLibs`, puis lance Gradle. L'APK arrive dans
`android/app/build/outputs/apk/release/app-release.apk`. Sans Gradle, le script s'arrête après la bibliothèque.

`./scripts/android/build.sh --crates` ne compile que les bibliothèques Lua et réseau : un essai rapide du NDK.

## 3. Installer et copier les données

Téléphone branché en USB, débogage USB autorisé :

```bash
./scripts/android/pousser.sh --data "<Data>"
```

| Option | Effet |
|---|---|
| (aucune) | installe l'APK, accorde « Accès à tous les fichiers », copie `assets/` et les bases de `tests_data/acore` |
| `--data <Data>` | copie aussi le dossier `Data` du client : les archives `.MPQ` et le dossier `enUS` (une fois suffit) |
| `--serveur` | ouvre des tunnels USB vers le serveur de l'ordinateur (ports 3724, 8085, 3725, 8086) |

Tout arrive dans `/sdcard/Quest3D/` :

| Chemin | Contenu |
|---|---|
| `Data/` | données du client 3.3.5a |
| `assets/` | ressources du dépôt |
| `tests_data/acore/` | bases du solo et de la survie (`monde_complet.sqlite` copiée si elle existe) |
| `WTF/serveur/` | personnages et progression de la survie de la partie solo |
| `config/quest3d/` | `connection.json`, `cvars.json`, `keybindings.json` |
| `logs/` | journaux |
| `arguments.txt` | options du client, lues à chaque lancement (facultatif) |

Sans `pousser.sh`, installez l'APK avec `adb install -r`, copiez le dossier `Data` dans `/sdcard/Quest3D/Data`,
puis autorisez **Réglages > Applications > Quest3D > Accès à tous les fichiers**.

Le parcours « Installation » du launcher propose les mêmes actions par boutons (« Compiler l'APK », « Installer
l'APK », « Mesurer la place libre », « Pousser les données »).

## 4. Jouer

L'écran de démarrage propose :

- **Serveur** : hôte et port d'authentification (3724 par défaut). Avec `pousser.sh --serveur`, `127.0.0.1` joint
  le serveur de l'ordinateur par le câble USB ;
- **Partie solo (sur le téléphone)** : zone et nombre de bots, sans ordinateur ;
- **Mode survie** : la partie solo avec `--survie` ;
- **Options** : options libres de la ligne de commande ;
- **Résolution de rendu** : `0.5` par défaut (moitié de l'écran dans chaque dimension), `1` pour la résolution
  native.

Par `adb`, sans l'écran de démarrage :

```bash
adb shell am start -n fr.quest3d/.MainActivity --es args "--solo"
```

## Commandes tactiles

| Zone | Effet |
|---|---|
| Doigt posé sur la moitié gauche | joystick de déplacement, centré là où le doigt se pose |
| Glisser sur la moitié droite | caméra ; pincer : zoom |
| Tap | clic gauche ; double tap : clic droit |
| Boutons en bas à droite | Saut, Cible, Agir, sorts 1 à 6, « 7-12 » (page suivante des sorts) |
| Bouton « Survie » | lance ou arrête une partie de survie |
| Bouton « Vue » | vue du dessus (désactivée par défaut sur Android, voir [Vue Diablo](vue-diablo.md)) |

## Réglages par variables d'environnement

Sous Android, les variables se passent par l'extra `env` (paires `NOM=valeur` séparées par `;`) :

```bash
adb shell am start -n fr.quest3d/.MainActivity --es args "--solo --survie" \
  --es env "QUEST3D_ECHELLE_SURVIE=2;QUEST3D_ECHELLE_BARRES=1.2"
```

| Variable | Rôle | Défaut sur Android |
|---|---|---|
| `QUEST3D_ECHELLE_SURVIE` | taille des pages de la survie (dessin et zones de toucher) | `1.8` |
| `QUEST3D_ECHELLE_BARRES` | taille des barres d'action du bas ; plus grand, elles passent sous les boutons du pouce | `1.3` |
| `QUEST3D_WGPU_SANS` | fonctions du GPU à ne pas employer, séparées par des virgules ; `NATIF` pour toutes celles du pilote, `!NOM` pour en garder une, vide pour tout garder | `INDIRECT_FIRST_INSTANCE` |
| `QUEST3D_SANS_EFFETS_GPU` | `0` garde les effets de particules, `1` les retire | retirés |

## Limites connues

- **Pas de particules** : les effets de particules simulés par le GPU (fumées, sorts, projectiles) sont retirés,
  car ils bloquent puis perdent le GPU de certains téléphones. `QUEST3D_SANS_EFFETS_GPU=0` les remet, à vos
  risques.
- **Pas de direct Twitch ni de traduction** : l'APK est construit sans ces fonctions.
- **Vue du dessus désactivée par défaut**, en survie comme ailleurs : le bouton « Vue » l'active.
- La copie du dossier `Data` est longue et prend plusieurs dizaines de Go selon le client ; vérifiez la place
  libre avant.
