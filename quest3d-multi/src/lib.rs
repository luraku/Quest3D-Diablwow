//! Multi-joueur local de Quest3D : ecran partage a deux joueurs (TSK-991, TSK-751).
//!
//! Decisions de l'utilisateur du 2026-12-02 : `quest3d-gui` n'est pas modifie (decision 5) et « multi
//! c'est a part » : le code propre au multi-joueur local vit dans ce crate, jamais dans un crate
//! commun, quitte a dupliquer. Le crate ne depend pas du binaire : il porte les fonctions pures et
//! les systemes qui n'ont besoin que de Bevy et des crates communs (`quest3d-gui`, `quest3d-net`),
//! lus sans etre modifies. Le binaire (`src/ecran_partage.rs`, `src/hud_joueur_2.rs`,
//! `src/routage_joueur_2.rs`, `src/sessions.rs`, `src/tiles.rs`) garde le branchement a
//! l'application (ressources du client, avatars, contexte du joueur 2).
//!
//! Organisation :
//! - [`vues`] : partage de la fenetre (viewports, format de la moitie, ordre de la camera 2) et vue
//!   du joueur 2 (jeu, autre carte, en attente) ;
//! - [`entrees`] : manette du joueur 2 (deplacement relatif a sa camera, transitions de marche,
//!   vibration par joueur) ;
//! - [`monde`] : monde charge autour des deux joueurs (union des tuiles, rayon par joueur) ;
//! - [`cartes`] : deux cartes reellement jouees (etape 4 ter) : origine decalee et couche de rendu
//!   de la carte du joueur 2, passages d'un etat a l'autre, memoire de ce que voit la session 2 ;
//! - [`contexte`] : echange des ressources d'un joueur sans marque de changement (pile du joueur 2,
//!   etape 6) ;
//! - [`routage`] : evenements de la session 2 (classement, file, deux cartes, royaume) ;
//! - [`connexion`] : connexion du joueur 2 vers un royaume distant (etape 4 bis) : refus et coupures
//!   expliques dans sa moitie, choix du personnage, reconnexion a la manette ;
//! - [`hud`] : modele du HUD natif du joueur 2 ;
//! - [`prereglage`] : preregleur graphique impose pendant l'ecran partage ;
//! - [`mesure`] : cout par image de la passe de la carte 2 et de la pile du joueur 2 (journal) ;
//! - [`son`] : attenuation des sons localises au plus proche des deux joueurs (etape 9), sons de combat
//!   du joueur 2 dedoublonnes (decision 19) ;
//! - [`ciel`] : ciel, lumiere, brouillard et meteo propres a chaque joueur (decision 17) : couches de
//!   rendu du ciel de chaque vue ;
//! - [`interface`] : l'interface FrameXML en ecran partage. Aujourd'hui la souris du joueur 1 dans
//!   sa moitie ([`interface::curseur`], [`interface::joueur_1`]) et, pour les autres lecteurs de la
//!   souris du binaire (minicarte, lacher, redimensionnement, formateur, doigt, harnais, rayon du
//!   monde), [`interface::souris`]. Demain (etapes 5 a 8 de la
//!   conception) l'instance FrameXML du joueur 2, que la conception du 30/11 placait dans un crate
//!   `quest3d-gui-joueur2` : elle viendra ici en `interface::joueur_2` (rendu et entrees filtres
//!   par canal, duplique de `quest3d-gui`), avec la meme conversion du curseur appliquee au
//!   viewport droit. Un seul crate pour le multi garde ensemble ce qui change ensemble (viewports,
//!   curseur, HUD, routage) ; s'il devenait trop lourd a compiler, `interface` se detacherait tel quel.

pub mod cartes;
pub mod ciel;
pub mod connexion;
pub mod contexte;
pub mod entrees;
pub mod hud;
pub mod interface;
pub mod mesure;
pub mod monde;
pub mod prereglage;
pub mod routage;
pub mod son;
pub mod vues;
