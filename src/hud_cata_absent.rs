//! TSK-1308 : client compile sans la feature `cata` : le HUD 4.4 (`hud_cata.rs`) n'existe pas. Memes noms, jamais
//! actifs, pour que le programme ne porte pas de `cfg` a chaque usage.

use bevy::prelude::*;

#[derive(Resource, Default)]
#[allow(dead_code)]
pub struct HudCataMonte(pub bool);

#[derive(Resource, Default)]
pub struct MonnaiesCata(pub std::collections::BTreeMap<u32, i32>);

pub fn cata_actif() -> bool {
    false
}

pub fn fusion_admise(_racines: &[&str]) -> bool {
    true
}

pub fn monter_le_hud_cata_system() {}
pub fn oublier_le_hud_cata_system() {}
pub fn suivre_la_page_de_forme_system() {}
pub fn publier_les_monnaies_system() {}
pub fn reexporter_le_hud_cata_system() {}
pub fn basculer_les_sacs_system() {}
