//! L'interface FrameXML en ecran partage.
//!
//! - [`curseur`] : conversion d'une position de la fenetre en coordonnees d'une interface dessinee
//!   dans une zone de la fenetre (viewport), dupliquee de `quest3d_gui::input::window_to_screen` qui
//!   suppose l'interface centree dans toute la fenetre. Servira aux deux joueurs (moitie gauche
//!   aujourd'hui, moitie droite pour l'interface du joueur 2).
//! - [`joueur_1`] : la souris du joueur 1 dans sa moitie (decision 8 du 2026-12-02), par des
//!   systemes qui prennent la place de `gui_input_system` et `gui_mouse_wheel_system` tant que
//!   l'interface du joueur 1 est dans un viewport, sans toucher `quest3d-gui` (decision 5).
//! - [`souris`] : les autres lecteurs de la souris du joueur 1 (binaire : `GetCursorPosition`, lacher
//!   dans le monde, redimensionnement, molette du formateur, doigt, harnais, rayon du monde) :
//!   conversions a repli strict hors ecran partage, rapportees a la moitie gauche sinon, `None` dans
//!   la moitie droite (decision 3 du 2026-12-02).
//! - [`projection`] : les projections monde -> ecran du joueur 1 (icones de role, fleches de recolte,
//!   bulles, `!`/`?`, plaques de nom) rapportees a sa moitie, masquees hors d'elle ; calcul d'avant
//!   hors ecran partage.
//! - [`joueur_2`] : l'instance FrameXML du joueur 2 : VM Lua reduite chargee hors du thread principal
//!   et sa mesure (etape 5), pile du joueur 2 (etape 6), camera d'interface 2, ecran virtuel de la
//!   moitie droite, manette sur l'interface (etapes 7 et 8).
//! - [`rendu`] : le rendu FrameXML du joueur 2 (etape 7), copie de celui de `quest3d-gui` sur ses
//!   propres entites (`WidgetDuJoueur2`) et sa propre couche.

pub mod curseur;
pub mod joueur_1;
pub mod joueur_2;
pub mod projection;
pub mod rendu;
pub mod souris;
