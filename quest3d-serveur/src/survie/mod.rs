//! TSK-1041 : mode survie solo, original, servi par le serveur local
//! (fiche `quest-manager/docs/conception/mode-survie.md`).
//!
//! - `regles` : chiffres de la partie, modeles de classe, alea deterministe ;
//! - `butin` : raretes, legendaires, ensembles, tables par source (`butin.json`) ;
//! - `evenements` : vagues, boss et bannieres decrits dans `evenements.json` (TSK-1047) ;
//! - `partie` : la simulation pas a pas, qui rend des evenements a traduire en paquets ;
//! - `adaptateur` : ces evenements en paquets WoW pour la session (TSK-1044 C02) ;
//! - `zones` : les zones (31 depuis TSK-1427, donjons et raids compris), leurs boss et leur ouverture ;
//! - `chemin` : grille praticable d'une instance et chemins des ennemis autour des murs (TSK-1427) ;
//! - `session` : la partie tenue par une session (choix des ennemis, modele de classe, pas).

pub mod adaptateur;
pub mod arbre;
pub mod archetypes;
pub mod butin;
pub mod chemin;
pub mod evenements;
pub mod interface;
pub mod partie;
pub mod profil;
pub mod regles;
pub mod session;
pub mod zones;
