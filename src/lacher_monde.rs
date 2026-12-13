//! TSK-747 -- lacher d'un objet du curseur dans le monde.
//!
//! Le client d'origine, quand le curseur porte un objet et que le bouton gauche
//! est relache hors de toute interface, declenche l'evenement
//! `DELETE_ITEM_CONFIRM` (arg1 nom de l'objet, arg2 qualite) ; `UIParent` ouvre
//! alors la fenetre `DELETE_ITEM` (ou `DELETE_GOOD_ITEM` des la qualite 3), dont
//! l'acceptation appelle `DeleteCursorItem()` et le refus `ClearCursor()`.

use bevy::prelude::*;
use quest3d_gui::GuiState;
use quest3d_lua::mlua::{MultiValue, Value};

use crate::AppState;

/// Vrai si un lacher a cet endroit propose la destruction : curseur portant un
/// objet de sac et aucun widget visible sous le pointeur.
pub fn doit_proposer_la_destruction(curseur_porte_un_objet: bool, widget_sous_le_pointeur: bool) -> bool {
    curseur_porte_un_objet && !widget_sous_le_pointeur
}

pub fn lacher_dans_le_monde_system(
    mouse: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window>,
    gui: Res<GuiState>,
    runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut portait: Local<bool>,
    moitie: crate::souris_du_joueur_1::MoitieDuJoueur1,
) {
    let (Some(runtime), Ok(window)) = (runtime, windows.single()) else { return };
    let Ok(engine) = runtime.0.read() else { return };
    let objet = {
        let s = engine.state.read();
        s.cursor_item.clone().filter(|_| s.cursor_bag_slot.is_some())
    };
    // Le relachement qui a pose l'objet sur le curseur (prise au clic) ne compte pas :
    // il faut que le curseur le portait deja a l'image precedente.
    let portait_avant = std::mem::replace(&mut *portait, objet.is_some());
    if !mouse.just_released(MouseButton::Left) || !portait_avant {
        return;
    }
    let Some(objet) = objet else { return };
    // TSK-991 : en ecran partage, rapporte a la moitie du joueur 1 (rien depuis la moitie droite).
    let Some(point) = crate::souris_du_joueur_1::point_d_interface(window, &moitie) else { return };
    let sous_le_pointeur = quest3d_gui::topmost_widget_at(&gui, point).is_some();
    if !doit_proposer_la_destruction(true, sous_le_pointeur) {
        return;
    }
    let Ok(nom) = engine.lua.create_string(&objet.name) else { return };
    let args = MultiValue::from_vec(vec![Value::String(nom), Value::Integer(objet.quality as quest3d_lua::mlua::Integer)]);
    match engine.fire_event_with_values("DELETE_ITEM_CONFIRM", args) {
        Ok(n) => info!("[lacher] {:?} lache dans le monde : DELETE_ITEM_CONFIRM envoye a {n} cadre(s)", objet.name),
        Err(e) => warn!("[lacher] DELETE_ITEM_CONFIRM : {e}"),
    }
}

pub fn plugin(app: &mut App) {
    app.add_systems(Update, lacher_dans_le_monde_system.run_if(in_state(AppState::InGame)));
}

#[cfg(test)]
mod tests {
    use super::doit_proposer_la_destruction;

    #[test]
    fn la_destruction_n_est_proposee_que_dans_le_monde() {
        assert!(doit_proposer_la_destruction(true, false), "objet au curseur, hors interface");
        assert!(!doit_proposer_la_destruction(true, true), "sur un widget : pas de destruction");
        assert!(!doit_proposer_la_destruction(false, false), "curseur vide");
    }
}
