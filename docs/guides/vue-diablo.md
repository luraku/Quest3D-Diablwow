# Vue du dessus façon Diablo

La vue du dessus place une caméra fixe au-dessus du héros : angle de 55 degrés, nord en haut de l'écran, aucune
rotation. On se déplace au clic gauche, au stick analogique ou au doigt. Le code est dans la crate
`quest3d-vue-dessus/` (calculs purs) et dans `src/vue_dessus*.rs` (branchement au client).

Compilation et lancement : voir [Installation](../INSTALLATION.md).

## Activer la vue

| Moyen | Effet |
|---|---|
| Touche `F6` | bascule la vue en jeu (action « Vue du dessus (façon Diablo) », modifiable dans les raccourcis) |
| Bouton tactile « Vue » | même bascule sur Android |
| CVar `quest3dVueDessus` | vue voulue en jeu libre (`0` par défaut) |
| CVar `quest3dVueDessusSurvie` | vue voulue en survie (`1` par défaut, sauf sur Android et sur le Steam Deck) |

Le jeu libre et la survie gardent chacun leur choix : `F6` en survie ne change que le réglage de la survie. La
transition entre les deux vues dure 0,4 s.

Les trois CVars sont dans les options du jeu (Quest3D, rubrique Caméra) et dans le launcher (catégorie Jeu).

## Commandes

### Souris

| Geste | Effet |
|---|---|
| Clic gauche sur le sol | le héros y va en ligne droite ; bouton tenu, il suit le curseur |
| Clic gauche sur un ennemi | le cible, s'en approche puis attaque |
| Clic gauche sur un PNJ, un objet ou un cadavre à piller | le cible, s'en approche puis interagit (dialogue, butin, objet) |
| Clic gauche sur un autre joueur | le cible seulement |
| Clic droit | interaction sous le curseur, comme en vue normale ; la caméra ne tourne plus |
| Molette | zoom (caméra entre 36 et 50 yards du héros) |

Une touche de déplacement, le stick ou un `/follow` annulent l'ordre de marche en cours. Un clic sur l'interface
reste à l'interface.

### Manette

| Commande | Effet |
|---|---|
| Stick gauche | déplacement analogique, relatif à l'écran (360 degrés) |
| Stick droit | visée : à l'arrêt, le héros se tourne vers elle |

Avec la CVar `quest3dVueDessusVisee` (`1` par défaut), la visée au stick droit choisit aussi pour cible l'ennemi le
plus pertinent dans sa direction. Les autres boutons gardent leur rôle habituel.

### Tactile (Android)

| Geste | Effet |
|---|---|
| Joystick à gauche | déplacement analogique, relatif à l'écran |
| Tap (joystick posé et levé sans bouger, ou ailleurs sur l'écran) | clic gauche : marcher, attaquer, interagir |
| Double tap | clic droit |
| Bouton « Vue » | bascule la vue (allumé quand elle est active) |

## Décor et lisibilité

- **Fondu du décor** : arbres, décors et parties de bâtiments placés entre la caméra et le héros s'estompent
  (fondu tramé), puis reprennent leur aspect quand ils ne gênent plus.
- **Silhouette** : quand le héros est malgré tout caché, sa silhouette est dessinée par-dessus le décor.
- **Interface** : halo de la cible posé au sol et agrandi, textes de combat qui montent à l'écran, flèche au bord
  de l'écran vers une cible hors champ, plaques de nom mesurées depuis le héros.
- **Falaises** : la caméra se relève jusqu'à 75 degrés pour passer au-dessus d'une falaise, puis se rapproche en
  dernier recours.
- **Rendu** : le ciel est masqué, les ombres sont resserrées autour du héros, et un préréglage graphique allégé
  s'impose tant que la vue est active (une tuile de distance, pas de passe statique) ; tout est restauré à la
  sortie.

## Quand la vue redevient normale

La vue du dessus se suspend d'elle-même, puis revient, dans ces cas :

- à l'intérieur d'un bâtiment ou d'une grotte (groupe intérieur sous les pieds ou au-dessus de la tête) ;
- dans une instance (donjon, raid, champ de bataille, arène) ;
- en vol, en véhicule, sur un trajet imposé ou pendant une cinématique ;
- quand la caméra n'est plus en mode suivi.

## En jeu connecté

La vue est entièrement dans le client : elle marche en solo, en survie, sur le serveur local et sur un serveur
3.3.5a (AzerothCore et compatibles). Le clic sur un ennemi envoie l'attaque normale du protocole, et l'orientation
du héros est transmise au serveur pendant le déplacement.

À deux joueurs sur un écran, la vue du dessus devient une caméra commune : voir [Deux joueurs](deux-joueurs.md).
