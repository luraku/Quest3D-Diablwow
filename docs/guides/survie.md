# Mode survie

Une partie courte (15 minutes) face à des vagues de créatures et à des boss : on choisit un héros et une zone, les
sorts partent seuls, on gagne des niveaux, des cartes d'amélioration et du butin. La partie est servie par le
serveur local (`quest3d-serveur/src/survie/`) ; l'interface est dans `src/survie_ui.rs`.

Compilation : voir [Installation](../INSTALLATION.md). La survie est réservée au client WotLK 3.3.5a.

## Bases nécessaires

La survie lit le monde dans les bases SQLite construites depuis les fichiers SQL d'AzerothCore : voir
[Installation, section 6](../INSTALLATION.md#6-construire-les-bases-du-solo-et-de-la-survie).

- `tests_data/acore/elwynn.sqlite` ou `durotar.sqlite` suffit pour jouer dans la forêt d'Elwynn ou en Durotar ;
- `tests_data/acore/monde_complet.sqlite` est nécessaire pour les autres zones, les donjons et les raids.

## Lancer une partie

- **Launcher** : carte **Mode survie**.
- **Ligne de commande** : la partie solo avec `--survie` :

  ```bash
  cargo run --release --bin quest3d -- --solo --survie
  cargo run --release --bin quest3d -- --solo --solo-zone durotar --survie
  ```

- **Android** : choix « Mode survie » sur l'écran de démarrage (voir [Android](android.md)).
- **Serveur local partagé** : connecté à `quest3d-serveur`, la touche `F7` ouvre la page de la survie.

Avec `--survie`, le choix du héros s'ouvre dès l'entrée en jeu. La vue du dessus y est active par défaut (CVar
`quest3dVueDessusSurvie`), sauf sur Android et sur le Steam Deck : voir [Vue Diablo](vue-diablo.md).

## Héros

Dix héros, un par classe, chacun avec sa progression propre (niveau, coffre, équipement, éclats) :

| N° | Héros | Style |
|---|---|---|
| 1 | Guerrier orc | tank au contact |
| 2 | Paladin nain | mêlée en plaques, sorts sacrés |
| 3 | Chasseur nain | tirs à longue portée |
| 4 | Voleur humain | mêlée rapide, peu de vie |
| 5 | Prêtre troll | distance, ombre et lumière |
| 6 | Chevalier de la mort humain | mêlée en plaques, givre et maladies |
| 7 | Chamane taurène | distance, foudre et feu |
| 8 | Mage humain | distance, gros dégâts, fragile |
| 9 | Démoniste humaine | distance, dégâts sur la durée |
| 10 | Druide tauren | distance, nature et lune |

Pendant la partie, la barre d'action montre les sorts du héros ; celle du personnage revient à la fin.

## Zones

31 zones, de la forêt d'Elwynn au glacier de la Couronne de glace, avec des donjons et des raids intercalés selon
leur niveau. La progression appartient au compte :

- la première zone est ouverte d'office ;
- la zone suivante s'ouvre pour tous les héros dès qu'un héros quelconque a vaincu le boss final de la précédente ;
- une zone ouverte l'est pour tous les héros, quel que soit leur niveau : la puissance vient des objets et des
  sorts.

Le serveur téléporte le héros au point de départ de la zone choisie.

## Pendant la partie

| Élément | Détail |
|---|---|
| Cartes | à chaque niveau, un choix de cartes : nouveau sort, amélioration d'un sort, Vigueur (+10 % de vie), Célérité (+8 % de vitesse), Magnétisme (+25 % de rayon de ramassage), Précision (+3 % de critique) |
| Coffres | posés dans le monde, ils restent 60 secondes |
| Armurerie | page des objets : objets trouvés, coffre du héros, équipement, ce qu'on peut gagner. Elle met le combat en pause |
| Éclats et arbre des sorts | les éclats gagnés en partie se dépensent dans l'arbre des sorts du héros |
| Bilan | à la fin de la partie |

## Commandes

| Commande | Effet |
|---|---|
| `F7` | ouvre ou ferme la page de la survie |
| `F8`, ou clic du stick gauche à la manette | ouvre ou ferme l'armurerie pendant une partie |
| Bouton tactile « Survie » | lance ou arrête une partie (Android) |
| Bouton « Objets » de la barre de partie | armurerie, au doigt ou à la souris |

L'interface parle au serveur par des commandes `.survie` dites dans la discussion ; on peut les taper soi-même,
par exemple `.survie stop` pour arrêter la partie.

## Sauvegarde

La progression (zones finies, coffres, équipement, niveaux, éclats) est dans `WTF/serveur/survie_profil.json`, à
côté des personnages du serveur local (`WTF/serveur/personnages.json`). Supprimer ce fichier repart de zéro.
