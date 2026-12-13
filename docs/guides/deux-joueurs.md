# Deux joueurs sur un écran

Deux joueurs partagent une fenêtre : le joueur 1 au clavier et à la souris, le joueur 2 à la manette. Chacun joue
son propre personnage, sur son propre compte, sur le même serveur et le même royaume. Le code est dans
`src/ecran_partage.rs` (écran partagé), `src/vue_dessus_deux.rs` et `quest3d-vue-dessus/src/deux.rs` (caméra
commune en vue du dessus).

Compilation : voir [Installation](../INSTALLATION.md). Le jeu à deux est réservé au client WotLK 3.3.5a.

## Ce qu'il faut

- **Deux comptes différents** sur le serveur : AzerothCore et le serveur local refusent le même compte deux fois.
- **Un serveur** : un AzerothCore (ou compatible), ou le serveur local `quest3d-serveur` avec les deux comptes :

  ```bash
  cargo run --release -p quest3d-serveur -- --zone elwynn --compte joueur1:secret1 --compte joueur2:secret2
  ```

- **Une manette** pour le joueur 2. Sans manette, son personnage reste immobile.

## Lancer depuis le launcher

1. Onglet **Compte** : renseignez le serveur et le compte du joueur 1.
2. Même onglet, groupe **Deux joueurs (écran partagé)** :

   | Réglage | Rôle |
   |---|---|
   | Joueur 2 : compte | un autre compte que celui du joueur 1 |
   | Joueur 2 : mot de passe | gardé tant que le launcher est ouvert, jamais enregistré |
   | Joueur 2 : personnage | vide : le premier personnage du compte |
   | Joueur 2 : manette | `1` à `4` ; vide : la première branchée |
   | Disposition | verticale : joueur 1 à gauche, joueur 2 à droite |

3. Cliquez sur **Jouer à deux**. Si le serveur local est demandé dans le profil, le launcher le démarre d'abord.
   Le joueur 1 entre son mot de passe et choisit son personnage sur l'écran de connexion ; le joueur 2 entre en
   jeu avec lui.

« Jouer à deux » est le seul lancement qui transmet ces réglages. Le bouton reste grisé, avec la raison, tant
qu'il manque le client, le compte ou le mot de passe du joueur 2, ou si les deux comptes sont identiques.

## Lancer en ligne de commande

Le launcher ne fait que poser des variables d'environnement :

| Variable | Rôle |
|---|---|
| `QUEST3D_ECRAN_PARTAGE` | `1` pour l'écran partagé |
| `QUEST3D_SESSION2_COMPTE` | compte du joueur 2 |
| `QUEST3D_SESSION2_MDP` | mot de passe du joueur 2 |
| `QUEST3D_SESSION2_PERSONNAGE` | nom du personnage du joueur 2 (facultatif) |
| `QUEST3D_MANETTE_JOUEUR2` | numéro de la manette du joueur 2, à partir de 1 (facultatif) |

```bash
QUEST3D_ECRAN_PARTAGE=1 \
QUEST3D_SESSION2_COMPTE=joueur2 QUEST3D_SESSION2_MDP=secret2 \
cargo run --release --bin quest3d
```

La seconde session s'ouvre quand le joueur 1 entre en jeu.

## Manette du joueur 2

En écran partagé, la manette appartient au joueur 2, même si la manette du joueur 1 (CVar `quest3dGamepad`) est
désactivée.

| Commande | Effet |
|---|---|
| Stick gauche | déplacement |
| Stick droit | caméra |
| A | saut |
| X | attaque (cible la créature la plus proche et frappe) |
| Y | interagir (butin, objet, PNJ) |
| B | cible suivante ; gâchette gauche + B : cible précédente ; après une erreur, ferme la session du joueur 2 |
| Croix haut, droite, bas, gauche | emplacements 1 à 4 de la barre d'action (7 à 10 avec la gâchette gauche tenue) |
| RB, RT | emplacements 5 et 6 |
| Clic du stick droit | curseur virtuel (A et B font alors clic gauche et clic droit) |
| Start | menu du joueur 2 |

Le joueur 2 a sa propre moitié d'écran, sa caméra de suivi et un affichage minimal (nom, vie, cible).

## Caméra commune en vue du dessus

Quand la [vue du dessus](vue-diablo.md) est active (`F6`, joueur 1) en écran partagé, les deux joueurs partagent
une seule image, centrée entre les deux héros :

- le zoom recule avec l'écart entre les héros ;
- une laisse de 30 yards empêche un héros de trop s'éloigner de l'autre ;
- le stick gauche du joueur 2 devient relatif à l'écran, comme celui du joueur 1 ;
- si les héros sont sur deux cartes différentes ou à plus de 45 yards (téléportation, résurrection au
  cimetière), l'écran partagé normal revient ; la caméra commune reprend quand ils sont de nouveau à portée.

Sans vue du dessus, l'écran partagé reste un écran partagé classique, sans laisse.
