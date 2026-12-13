//! TSK-169 / TSK-184 / TSK-190 -- État de bascule de la fiche de personnage
//! et utilitaires partagés (noms de race/classe, couleurs de qualité d'objet).
//!
//! TSK-454 étape 2.4 : le rendu egui de la fiche (paperdoll, onglets
//! Équipement/Stats/Compétences/Réputations/Devise) a été retiré et remplacé
//! par le portage FrameXML natif `character_native::character_native_ui_system`
//! (`CharacterFrame`). Ce module ne conserve que l'état de bascule d'ouverture
//! et les fonctions utilitaires encore utilisées ailleurs (`gossip_ui`,
//! `player_frame`, `character_native`).

use bevy::prelude::*;

use crate::keybindings::{action_just_pressed, Action, KeyBindings};

#[derive(Resource, Default)]
pub struct PlayerSheetOpen(pub bool);

pub fn player_sheet_toggle_system(
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Res<KeyBindings>,
    mut open: ResMut<PlayerSheetOpen>,
) {
    if action_just_pressed(&bindings, &keys, Action::TogglePlayerSheet) {
        open.0 = !open.0;
    }
}

pub fn race_name(race: u8) -> &'static str {
    match race {
        1 => "Humain",
        2 => "Orc",
        3 => "Nain",
        4 => "Elfe de la Nuit",
        5 => "Mort-vivant",
        6 => "Tauren",
        7 => "Gnome",
        8 => "Troll",
        10 => "Elfe de Sang",
        11 => "Draenei",
        _ => "Aventurier",
    }
}

pub fn class_name(class: u8) -> &'static str {
    match class {
        1 => "Guerrier",
        2 => "Paladin",
        3 => "Chasseur",
        4 => "Voleur",
        5 => "Prêtre",
        6 => "Chevalier de la Mort",
        7 => "Chaman",
        8 => "Mage",
        9 => "Démoniste",
        11 => "Druide",
        _ => "Aventurier",
    }
}

