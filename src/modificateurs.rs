//! TSK-750 -- etat des modificateurs (Maj, Ctrl, Alt) vers le Lua.
//!
//! `IsShiftKeyDown`, `IsControlKeyDown`, `IsAltKeyDown` et `IsModifiedClick`
//! lisent `__QUEST3D_MODS__`, que ce systeme met a jour quand l'etat d'une
//! touche change. Ne s'ecrit qu'au changement : une sonde de test peut donc
//! poser l'etat a la main sans qu'il soit ecrase a chaque image.
//!
//! A chaque touche qui change, `MODIFIER_STATE_CHANGED(cle, etat)` part comme dans le client 3.3.5
//! (`LSHIFT`, `RSHIFT`, `LCTRL`, `RCTRL`, `LALT`, `RALT` ; 1 enfoncee, 0 relachee) : c'est lui qui
//! ouvre ou ferme les infobulles de comparaison a l'instant du Maj.

use bevy::prelude::*;

/// Les six touches, dans l'ordre de l'etat retenu, et le nom que leur donne le client.
const TOUCHES: [(KeyCode, &str); 6] = [
    (KeyCode::ShiftLeft, "LSHIFT"),
    (KeyCode::ShiftRight, "RSHIFT"),
    (KeyCode::ControlLeft, "LCTRL"),
    (KeyCode::ControlRight, "RCTRL"),
    (KeyCode::AltLeft, "LALT"),
    (KeyCode::AltRight, "RALT"),
];

/// Les touches qui ont change entre deux etats : (nom du client, 1 ou 0).
pub fn changements(avant: [bool; 6], maintenant: [bool; 6]) -> Vec<(&'static str, i64)> {
    TOUCHES
        .iter()
        .enumerate()
        .filter(|(i, _)| avant[*i] != maintenant[*i])
        .map(|(i, (_, nom))| (*nom, maintenant[i] as i64))
        .collect()
}

pub fn modificateurs_system(
    touches: Res<ButtonInput<KeyCode>>,
    runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut avant: Local<[bool; 6]>,
) {
    let maintenant = TOUCHES.map(|(t, _)| touches.pressed(t));
    if maintenant == *avant {
        return;
    }
    let change = changements(*avant, maintenant);
    *avant = maintenant;
    let Some(runtime) = runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };
    let Ok(table) = engine.lua.globals().get::<quest3d_lua::mlua::Table>("__QUEST3D_MODS__") else { return };
    let _ = table.set("shift", maintenant[0] || maintenant[1]);
    let _ = table.set("ctrl", maintenant[2] || maintenant[3]);
    let _ = table.set("alt", maintenant[4] || maintenant[5]);
    for (nom, etat) in change {
        let args = quest3d_lua::mlua::MultiValue::from_vec(vec![
            quest3d_lua::mlua::Value::String(match engine.lua.create_string(nom) {
                Ok(s) => s,
                Err(_) => continue,
            }),
            // `mlua::Integer` : i32 en wasm32 (Lua 5.1), i64 ailleurs ; etat vaut 0 ou 1.
            quest3d_lua::mlua::Value::Integer(etat as quest3d_lua::mlua::Integer),
        ]);
        if let Err(e) = engine.fire_event_with_values("MODIFIER_STATE_CHANGED", args) {
            warn!("[modificateurs] MODIFIER_STATE_CHANGED {nom} : {e}");
        }
    }
}

pub fn plugin(app: &mut App) {
    app.add_systems(Update, modificateurs_system);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tsk750_chaque_touche_qui_change_part_avec_son_nom_et_son_etat() {
        let rien = [false; 6];
        let mut maj = rien;
        maj[0] = true;
        assert_eq!(changements(rien, maj), vec![("LSHIFT", 1)]);
        assert_eq!(changements(maj, rien), vec![("LSHIFT", 0)]);
        let mut deux = rien;
        deux[1] = true;
        deux[5] = true;
        assert_eq!(changements(maj, deux), vec![("LSHIFT", 0), ("RSHIFT", 1), ("RALT", 1)]);
        assert!(changements(maj, maj).is_empty());
    }

    /// L'evenement atteint un cadre qui l'ecoute, avec ses deux arguments.
    #[test]
    fn tsk750_le_cadre_recoit_modifier_state_changed() {
        let mut app = App::new();
        app.add_plugins(bevy::input::InputPlugin);
        let moteur = quest3d_lua::LuaEngine::new().unwrap();
        moteur
            .lua
            .load(r#"
                __QUEST3D_MODS__ = __QUEST3D_MODS__ or {}
                RECU = {}
                local f = CreateFrame("Frame")
                f:RegisterEvent("MODIFIER_STATE_CHANGED")
                f:SetScript("OnEvent", function(_, ev, cle, etat) RECU[#RECU + 1] = ev .. ":" .. cle .. "=" .. etat end)
            "#)
            .exec()
            .unwrap();
        app.insert_resource(crate::gui_bridge::LuaRuntime(std::sync::Arc::new(std::sync::RwLock::new(moteur))));
        app.add_systems(Update, modificateurs_system);
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::ShiftLeft);
        app.update();
        let runtime = app.world().resource::<crate::gui_bridge::LuaRuntime>();
        let moteur = runtime.0.read().unwrap();
        let recu: Vec<String> = moteur.lua.load("return RECU").eval().unwrap();
        assert_eq!(recu, vec!["MODIFIER_STATE_CHANGED:LSHIFT=1".to_string()]);
        let maj: bool = moteur.lua.load("return IsShiftKeyDown() and true or false").eval().unwrap();
        assert!(maj);
    }
}
