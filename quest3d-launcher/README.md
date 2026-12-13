# quest3d-launcher

Fenetre de reglages et de lancement de Quest3D (TSK-988), en Rust avec `eframe` / `egui`, sans
Bevy. `cargo run -p quest3d-launcher`.

## Ce qu'elle fait

- **Neuf onglets** : Compte et serveur, Client et donnees, Affichage, Qualite graphique, Son, Jeu,
  Outils, Direct (Twitch), Addons. Chaque reglage a son widget (case, glissiere avec les memes
  bornes que le panneau d'options du client, liste, texte, secret masque, chemin, entier) et une
  infobulle qui dit ou il vit et son defaut. Un champ filtre les reglages par mot.
- **Une seule table** (`src/reglages.rs`) decrit les 68 CVars Quest3D de `src/options_quest3d.rs`
  du client (un test echoue si l'une manque d'un cote ou de l'autre), les variables
  d'environnement (`QUEST3D_MPQ_CLIENT`, `QUEST3D_TEXTURE_PACK`, `QUEST3D_LOGS_DIR`...), les
  options de ligne de commande (`--data-source`, `--hidden-window`, `--replay`, `--scenario-lua`,
  `--profile`), l'ecran de connexion (`host`, `port`, `username`, `pipeline_mode`), les fichiers
  `WTF/texturepack.txt` et `WTF/stream.json`, et les parametres du serveur local.
- **Profils** : jeux de reglages nommes dans `<config>/quest3d/launcher/<nom>.json` (creer,
  enregistrer, supprimer, importer, exporter) ; « Relire le client » reprend ce que les fichiers
  du client contiennent. Un profil ne garde que les ecarts aux defauts.
- **Ecriture** la ou le client lit : `<config>/quest3d/cvars.json` (les CVars revenues au defaut
  en sont retirees, les autres cles sont conservees), `connection.json` (`mpq_dir` suit
  `QUEST3D_MPQ_CLIENT`), `WTF/texturepack.txt`, `WTF/stream.json` (fusion champ par champ).
- **Lancement** : « Jouer » ecrit les reglages puis lance `quest3d` avec ses variables et options ;
  si « Serveur local : lancer avec le client » est coche, `quest3d-serveur` part d'abord et le
  launcher attend son port d'authentification (10 s). Boutons « Serveur local » / « Arreter »,
  « Replay » et « Scenario » (chemins de l'onglet Outils), « Ecrire les reglages » seul. Les
  executables sont cherches a cote du launcher, puis dans `target/release` et `target/debug`
  de la racine (`BEVY_ASSET_ROOT` ou le dossier courant), puis dans le PATH.
- **Journal** : les quarante dernieres lignes de chaque processus lance, code de fin signale.
- **Detection** : dossier `Data` du client, `ffmpeg`, `piper`, executables trouves.

## Tests

`cargo test -p quest3d-launcher` : couverture des CVars du client, unicite et defauts valides de
la table, enregistrement et relecture d'un profil, ecriture de `cvars.json` / `connection.json` /
`WTF` puis relecture, arguments et environnement du client et du serveur, journal et arret d'un
processus, format des nombres.

## Deux sessions (TSK-990) et ecran partage (TSK-991)

Onglet Compte, groupe « Deux joueurs (ecran partage) » (TSK-991 etape 10, WotLK seulement) : compte,
mot de passe, personnage et manette du joueur 2 (`QUEST3D_SESSION2_COMPTE`, `QUEST3D_SESSION2_MDP`,
`QUEST3D_SESSION2_PERSONNAGE`, `QUEST3D_MANETTE_JOUEUR2`), disposition (`QUEST3D_ECRAN_PARTAGE`,
verticale seulement). La carte « Jouer a deux » est le seul lancement qui les transmet
(`Profil::projete_a_deux`) : le joueur 1 garde clavier et souris a gauche, la manette joue le
personnage 2 a droite, sur le meme serveur et le meme royaume (AzerothCore distant ou serveur
local ; ce dernier demande aussi le second compte `compte2` sous Avance). Le mot de passe du
joueur 2 n'est jamais ecrit (profil, export, journal) : il reste en memoire du launcher. Un profil
d'avant qui posait `QUEST3D_ECRAN_PARTAGE=1` ne coupe plus l'ecran par « Jouer WotLK ».

## Non fait

- Boite de dialogue de fichiers (`rfd`, bouton « ... » des chemins) non ouverte ici (pas de
  portail xdg dans l'environnement de developpement) ; logo peint par egui seulement (pas
  d'icone de fenetre) ; les CVars Blizzard (`Sound_*`, `gxWindow`...) ne sont pas exposees ; pas
  d'arret propre du client (le processus est tue) ; non ouvert en fenetre ici (aucun ecran).
