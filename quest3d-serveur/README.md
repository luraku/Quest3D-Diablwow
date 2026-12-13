# quest3d-serveur

Serveur local 3.3.5a minimal pour jouer hors ligne avec Quest3D, sans AzerothCore (TSK-984).
Jamais un serveur de production : il ecoute sur l'adresse de bouclage, garde un compte en memoire
et ne persiste que le fichier JSON des personnages.

## Lancer

```
cargo run -p quest3d-serveur -- --zone elwynn --bots 3
```

Options : `--zone elwynn|durotar` (base : `--base chemin`, sinon `QUEST3D_SERVEUR_BASE`, sinon la
base complete `tests_data/acore/monde_complet.sqlite` si elle existe, sinon `tests_data/acore/<zone>.sqlite` ;
`QUEST3D_SERVEUR_DONNEES` remplace `tests_data/acore` ; la base complete se genere par
`scripts/importer_acore.py` sans `--zone`, voir `docs/conception/mode-survie.md` § 2),
`--compte NOM:MOTDEPASSE` (defaut `quest3d:quest3d`), `--port-auth 3724`, `--port-monde 8085`,
`--adresse 127.0.0.1`, `--personnages WTF/serveur/personnages.json`, `--royaume Quest3D`,
`--bots N` (joueurs factices autour de chaque joueur).

Cote client : royaume `127.0.0.1`, compte et mot de passe du `--compte`, puis creation d'un
personnage sur l'ecran de selection.

## Ce qu'il fait

- Authentification SRP6 (cote serveur de `quest3d_net::auth::srp6`), liste des royaumes.
- Monde : en-tetes RC4, personnages (creation, suppression, JSON), entree en jeu, creatures et
  objets de la base a moins de 100 yards (errance, chemins de `waypoint_data`), gabarits
  (`CMSG_CREATURE_QUERY`, `CMSG_GAMEOBJECT_QUERY`), noms, ping, heure, chat local renvoye.
- Quetes : dialogues (`gossip_menu`, `npc_text`), offre selon la chaine `RewardNextQuest`,
  journal par les champs `PLAYER_QUEST_LOG`, fiche, rendu avec experience, argent et niveau.
- Combat de melee : riposte, poursuite, mort, pillage de l'argent, experience, credit des cibles
  de quete, reapparition apres 30 s ; le joueur vaincu est releve sur place. Caracteristiques du
  joueur (force, agilite, endurance, intelligence, esprit, armure, puissance d'attaque) par classe
  et niveau, degats de l'arme de depart de la classe (visible en main droite) ; les creatures
  tiennent les armes de `creature_equip_template`.
- Butin en objets : tables `creature_loot_template` et `reference_loot_template`, gabarits
  `item_template` (`CMSG_ITEM_QUERY_SINGLE`), sac a dos de seize cases sauve dans le JSON, objets
  du sac crees a l'entree en jeu et `SMSG_ITEM_PUSH_RESULT` au ramassage. Les tables
  `item_template` et `reference_loot_template` doivent etre exportees par
  `scripts/importer_acore.py` (les bases de `tests_data/acore` ne les ont pas : butin en argent
  seulement, objet inconnu a la requete).
- Bots : joueurs factices qui courent autour du joueur et parlent.
- Objets : `CMSG_GAMEOBJ_USE` ouvre ou ferme une porte, un coffre, un levier (etat annonce par
  VALUES, tenu par session ; TSK-989).

Le monde est partage (TSK-990) : les creatures, leurs deplacements, leur vie et leurs cadavres
sont communs a toutes les sessions ; les joueurs se voient, se voient bouger, combattre et parler
(dire, crier) ; chaque compte (`--compte`, repetable) a ses personnages. Les bots restent propres
a chaque session.

## Tests

```
cargo test -p quest3d-serveur
```

Le test `tests/bout_en_bout.rs` joue tout le parcours avec le client reseau de `quest3d-net`
(authentification, creation de personnage, entree en jeu, quete 783 puis 7, un kobold tue et
pille, deux bots, deconnexion sauvegardee) en une vingtaine de secondes.
