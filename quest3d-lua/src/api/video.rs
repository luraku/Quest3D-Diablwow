//! TSK-593 -- Bindings des options vidéo (GetScreenResolutions, SetScreenResolution...)
//!
//! Le panneau `VideoOptionsResolutionPanel` du FrameXML lit la liste par
//! `GetScreenResolutions()`, qui renvoie **une valeur par résolution** et non
//! une table : `select("#", ...)` est utilisé pour la parcourir. La liste
//! elle-même est remplie par le moteur (modes réels des moniteurs, cf.
//! `display_mode.rs`), Lua ne fait que la restituer.

use std::sync::Arc;
use parking_lot::RwLock;
use mlua::prelude::*;
use crate::state::LuaGameState;

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    // TSK-652 : le curseur de luminosite et « Okay » du panneau video.
    // `SetGamma` retient la valeur dans le CVar ; `RestartGx` (le client
    // relance son rendu pour appliquer resolution et synchro) n'a pas
    // d'equivalent ici : les reglages sont lus par l'hote au fil de l'eau.
    {
        let g = lua.globals();
        g.set("SetGamma", lua.create_function(|lua, v: f32| {
            let set_cvar: LuaFunction = lua.globals().get("SetCVar")?;
            set_cvar.call::<()>(("gamma", v.to_string()))
        })?)?;
        g.set("GetGamma", lua.create_function(|lua, ()| {
            let get_cvar: LuaFunction = lua.globals().get("GetCVar")?;
            Ok(get_cvar.call::<Option<String>>("gamma")?.and_then(|v| v.parse::<f32>().ok()).unwrap_or(1.0))
        })?)?;
        g.set("RestartGx", lua.create_function(|_, ()| Ok(()))?)?;
        // Detail du terrain (glissiere « Terrain Detail »), garde dans un CVar.
        g.set("GetTerrainMip", lua.create_function(|lua, ()| {
            let get_cvar: LuaFunction = lua.globals().get("GetCVar")?;
            Ok(get_cvar.call::<Option<String>>("terrainMipLevel")?.and_then(|v| v.parse::<i64>().ok()).unwrap_or(1))
        })?)?;
        g.set("SetTerrainMip", lua.create_function(|lua, v: i64| {
            let set_cvar: LuaFunction = lua.globals().get("SetCVar")?;
            set_cvar.call::<()>(("terrainMipLevel", v.to_string()))
        })?)?;
    }
    let globals = lua.globals();

    // GetScreenResolutions() -> "800x600", "1024x768", ...
    let st = state.clone();
    globals.set(
        "GetScreenResolutions",
        lua.create_function(move |_, ()| {
            Ok(LuaVariadic::from_iter(st.read().screen_resolutions.clone()))
        })?,
    )?;

    // GetCurrentResolution() -> index 1-based, 0 si aucune ne correspond
    let st = state.clone();
    globals.set(
        "GetCurrentResolution",
        lua.create_function(move |_, ()| Ok(st.read().current_resolution))?,
    )?;

    // SetScreenResolution(index) -- le moteur applique, Lua ne fait que demander.
    let st = state.clone();
    globals.set(
        "SetScreenResolution",
        lua.create_function(move |_, index: u32| {
            let mut s = st.write();
            if index >= 1 && (index as usize) <= s.screen_resolutions.len() {
                s.pending_resolution = Some(index);
            }
            Ok(())
        })?,
    )?;

    // GetRefreshRates() -> 60, 120, ... Le panneau appelle ce verbe juste apres
    // la liste des resolutions ; son absence interrompait tout le chargement.
    let st = state.clone();
    globals.set(
        "GetRefreshRates",
        lua.create_function(move |_, ()| {
            Ok(LuaVariadic::from_iter(st.read().refresh_rates.clone()))
        })?,
    )?;

    // Multi-echantillonnage. Quest3D ne l'expose pas encore : un seul format,
    // « 1x », declare courant. Ces verbes doivent exister, faute de quoi
    // l'`OnLoad` du menu deroulant correspondant s'interrompt et emporte avec
    // lui la suite du chargement du panneau.
    globals.set(
        "GetMultisampleFormats",
        lua.create_function(|_, ()| Ok(LuaVariadic::from_iter([32u32, 24, 0])))?,
    )?;
    globals.set(
        "GetCurrentMultisampleFormat",
        lua.create_function(|_, ()| Ok(1u32))?,
    )?;
    globals.set(
        "SetMultisampleFormat",
        lua.create_function(|_, _index: u32| Ok(()))?,
    )?;

    // Stereoscopie 3D : absente de Quest3D. Le panneau dedie interroge ce
    // verbe des son chargement.
    globals.set(
        "IsStereoVideoAvailable",
        lua.create_function(|_, ()| Ok(false))?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vm() -> (Lua, Arc<RwLock<LuaGameState>>) {
        let lua = Lua::new();
        let state = Arc::new(RwLock::new(LuaGameState::default()));
        {
            let mut s = state.write();
            s.screen_resolutions = vec!["1280x720".into(), "1920x1080".into()];
            s.current_resolution = 2;
            s.refresh_rates = vec![60];
        }
        register(&lua, state.clone()).expect("enregistrement");
        (lua, state)
    }

    #[test]
    fn les_resolutions_sont_rendues_une_par_valeur() {
        // Le FrameXML les parcourt avec select("#", ...) : une table casserait
        // `VideoOptionsResolutionPanelResolutionDropDown_LoadResolutions`.
        let (lua, _) = vm();
        let n: i32 = lua.load("return select('#', GetScreenResolutions())").eval().unwrap();
        assert_eq!(n, 2);
        let second: String = lua.load("return select(2, GetScreenResolutions())").eval().unwrap();
        assert_eq!(second, "1920x1080");
        assert_eq!(lua.load("return GetCurrentResolution()").eval::<u32>().unwrap(), 2);
    }

    #[test]
    fn set_screen_resolution_depose_une_intention_et_refuse_les_index_hors_liste() {
        let (lua, state) = vm();
        lua.load("SetScreenResolution(1)").exec().unwrap();
        assert_eq!(state.read().pending_resolution, Some(1));

        state.write().pending_resolution = None;
        lua.load("SetScreenResolution(0); SetScreenResolution(99)").exec().unwrap();
        assert_eq!(state.read().pending_resolution, None);
    }
}
