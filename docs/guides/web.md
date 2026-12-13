# Navigateur (WebAssembly)

Le client se compile aussi en module WebAssembly et se joue dans un navigateur, en mode connecté : il rejoint un
serveur 3.3.5a par un relais WebSocket. Le joueur choisit le dossier `Data` de **son** client dans la page ; les
fichiers restent sur son ordinateur et sont lus par morceaux, rien n'est envoyé. Sources : `web/` (la page),
`scripts/web/` (construction) et `quest3d-relais/` (relais et serveur de la page).

Faites d'abord les étapes 1 à 4 de l'[Installation](../INSTALLATION.md).

## 1. Outils

```bash
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version <version de wasm-bindgen dans Cargo.lock>
```

Il faut aussi :

- **clang de LLVM 18 ou plus récent**, avec `llvm-ar` à côté : Lua et SQLite se compilent en wasm32 ;
- **binaryen** (`wasm-opt`), pour réduire le module (facultatif : `OPT=0` saute cette étape).

Le script prend le clang de LLVM de Homebrew par défaut. Ailleurs, indiquez le vôtre :

```bash
export CC_wasm32_unknown_unknown=/chemin/vers/llvm/bin/clang
```

`llvm-ar` est alors cherché dans le même dossier (sinon `AR_wasm32_unknown_unknown`).

## 2. Construire

Depuis la racine du dépôt :

```bash
./scripts/web/construire.sh
```

Le script compile le client pour `wasm32-unknown-unknown` (sans le direct Twitch ni la traduction) dans
`target-q3d-wasm/`, produit la colle JavaScript avec `wasm-bindgen`, optimise le module avec `wasm-opt -Oz`
(plusieurs minutes) et copie la page. Tout ce qu'il faut servir est alors dans `target-q3d-wasm/web/` :
`index.html`, `lancement.js`, `lecteur.js`, `tranches.js`, `quest3d.js` et `quest3d_bg.wasm`.

## 3. Le relais

Un navigateur n'ouvre pas de connexion TCP. Le client ouvre `ws://<relais>/relay?host=H&port=P`, et
`quest3d-relais` recopie les octets entre ce WebSocket et `H:P` en TCP. Il sert aussi la page, avec les en-têtes
COOP/COEP qu'elle exige.

```bash
cargo build --release -p quest3d-relais
./target/release/quest3d-relais --page target-q3d-wasm/web --assets assets \
    --autoriser 127.0.0.1:3724,127.0.0.1:8085
```

| Option | Rôle | Défaut |
|---|---|---|
| `--ecoute ADRESSE:PORT` | adresse d'écoute (page et relais) | `127.0.0.1:8090` |
| `--autoriser HOTE:PORT,...` | seules cibles joignables : le port d'authentification **et** le port du monde du serveur | `127.0.0.1:3724,127.0.0.1:8085` |
| `--page DOSSIER` | sert la page du client sur `/` | aucune page |
| `--assets DOSSIER` | sert les ressources du dépôt sur `/assets/` | aucune |

La liste blanche empêche le relais de devenir un proxy TCP ouvert. Hors de la machine locale, placez-le derrière
TLS (`wss://`).

## 4. Jouer

1. Démarrez un serveur 3.3.5a, par exemple le serveur local :

   ```bash
   cargo run --release -p quest3d-serveur -- --zone elwynn
   ```

2. Démarrez le relais (étape 3).
3. Ouvrez <http://127.0.0.1:8090/> dans Chrome.
4. Choisissez le dossier `Data` de votre client 3.3.5a (ou le dossier du client), indiquez le serveur
   d'authentification (`127.0.0.1:3724` pour le serveur local ci-dessus), puis **Jouer**.

Au premier lancement, la page prépare l'interface depuis les archives : comptez quelques minutes.

Les options de la ligne de commande du bureau se passent par l'adresse : `?args=...`.

## Limites

- La page est faite pour le jeu connecté : elle joint un serveur par le relais.
- Pas de direct Twitch ni de traduction.
- La page refuse de démarrer si elle n'est pas servie avec les en-têtes COOP/COEP : servez-la par
  `quest3d-relais --page`, pas par un simple serveur de fichiers.
