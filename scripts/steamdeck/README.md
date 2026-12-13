# Quest3D sur Steam Deck

Ce dossier contient Quest3D construit pour SteamOS 3 (Steam Deck LCD et OLED) : le binaire `quest3d`,
ses `assets/`, les bases de la partie solo (`tests_data/acore`), le script `lancer.sh` et la liste des
bibliotheques dynamiques controlees a la construction (`bibliotheques-quest3d.txt`).

Il faut aussi les donnees d'un client World of Warcraft 3.3.5a (dossier `Data`, environ 17 Go). Elles
ne sont pas fournies.

## 1. Copier sur le Deck

En mode Bureau (bouton Steam > Alimentation > Passer en mode Bureau) :

1. Copier le dossier `quest3d-steamdeck/` (ou l'archive `quest3d-steamdeck.tar.gz`, a extraire par
   clic droit > Extraire ici) dans `/home/deck/Games/` : cle USB, carte SD, ou depuis un PC par le
   reseau (`scp -r quest3d-steamdeck deck@steamdeck:Games/` apres avoir defini un mot de passe avec
   `passwd` et active `sudo systemctl start sshd`).
2. Copier le dossier du client WoW, par exemple dans `/home/deck/Games/World of Warcraft/`. Sur une
   carte SD, il se trouve ensuite sous `/run/media/deck/<nom de la carte>/World of Warcraft/`.
3. Verifier que `lancer.sh` est executable : clic droit > Proprietes > Permissions > « Est executable »,
   ou dans Konsole `chmod +x ~/Games/quest3d-steamdeck/lancer.sh`.

## 2. Indiquer les donnees du client WoW

`lancer.sh` cherche le dossier `Data` dans cet ordre : la variable `QUEST3D_MPQ_CLIENT`, puis
`quest3d-steamdeck/Data`, `~/Games/World of Warcraft/Data`, `~/World of Warcraft/Data` et la carte SD
(`/run/media/.../World of Warcraft/Data`). Pour un autre emplacement, copier
`quest3d-steamdeck.conf.exemple` en `quest3d-steamdeck.conf` et y decommenter la ligne :

    QUEST3D_MPQ_CLIENT=/chemin/vers/World of Warcraft/Data

Le meme fichier regle le serveur (`QUEST3D_SERVEUR=hote:port`) et les options ajoutees a chaque
lancement (`QUEST3D_ARGUMENTS=--solo` pour la partie solo, sans serveur). Le nom de compte est retenu
par l'ecran de connexion ; le mot de passe se saisit au clavier Steam (bouton Steam + X).

## 3. Premier essai en mode Bureau

Dans Konsole : `~/Games/quest3d-steamdeck/lancer.sh` (ou `lancer.sh --solo`). Le jeu s'ouvre en plein
ecran. `lancer.sh --a-blanc` affiche les dossiers et la commande retenus sans lancer le jeu. Les
journaux sont dans `quest3d-steamdeck/logs/`.

En mode Bureau, les commandes integrees du Deck pilotent la souris tant que le jeu n'est pas lance
par Steam : pour jouer a la manette, passer par Steam (etape 4), meme en mode Bureau.

## 4. Ajouter a Steam et jouer en mode Jeu

1. En mode Bureau, ouvrir Steam > Jeux > « Ajouter un jeu non-Steam a ma bibliotheque » > Parcourir,
   choisir `/home/deck/Games/quest3d-steamdeck/lancer.sh` (type de fichier : Tous les fichiers),
   puis « Ajouter les programmes selectionnes ».
2. Dans la bibliotheque, clic droit sur `lancer.sh` > Proprietes :
   - Nom : `Quest3D` ;
   - Dossier de lancement : `"/home/deck/Games/quest3d-steamdeck/"` ;
   - Options de lancement : vide pour l'ecran de connexion, `--solo` pour la partie solo. On peut y
     poser des variables, par exemple
     `QUEST3D_MPQ_CLIENT="/run/media/deck/SD/World of Warcraft/Data" %command% --solo`.
   - Ne pas activer de couche de compatibilite (Proton) : c'est un jeu Linux natif.
3. Revenir en mode Jeu (icone « Retour au mode Jeu » du bureau) et lancer Quest3D depuis la
   bibliotheque (onglet « Non-Steam »).

## Ce que fait le jeu sur le Deck

Le Deck est reconnu (carte mere « Jupiter » ou « Galileo », `SteamDeck=1` pose par Steam, ou SteamOS ;
`QUEST3D_STEAMDECK=0` ou `1` force la reponse). Les reglages graphiques que le joueur n'a jamais
changes prennent alors les valeurs « Steam Deck » : ni ombres en cascades, ni SSAO, ni bloom, ni
volumetrique, FXAA, distance de vue 3, eau a vagues simples, 40 images/s (15 en arriere-plan) et
manette active. Tout se change dans le menu du jeu (Options > Quest3D) ; un reglage change est
enregistre et garde ensuite. Pour 60 images/s : glissiere « Images par seconde au plus », et dans le
menu rapide de Steam (bouton ...) > Performances, limite d'images et frequence de l'ecran a 60.

Pour la plus longue autonomie : menu rapide > Performances, frequence de rafraichissement 40 Hz et
limite d'images 40.

## Construire ce dossier

Depuis le depot Quest3D : `scripts/steamdeck/construire.sh [--archive] [--serveur]`. La construction
officielle se fait dans le Steam Runtime 3 « sniper » (docker ou podman, image
`registry.gitlab.steamos.cloud/steamrt/sniper/sdk`) ; sans conteneur, sur l'hote, a condition que sa
glibc ne depasse pas 2.31 (le script le verifie et refuse sinon).
