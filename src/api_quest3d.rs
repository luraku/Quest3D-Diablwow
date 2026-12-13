//! TSK-979 -- pont hote de l'API `Quest3D_*` des addons (api `quest3d.rs`) : lectures (meteo,
//! heure, trame, memoire, chronos) poussees dans `LuaGameState` chaque trame ; ordres
//! (`meteo`, `heure`, `record`, `replay`) appliques ; paquets recus ecoutes en lecture seule
//! (`quest3d_net::world::replay::ecouter`) et remis a `Quest3D_DispatchPacket`.

use std::collections::HashSet;
use std::sync::Mutex;

use bevy::diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin};
use bevy::prelude::*;

#[derive(Resource, Default)]
#[allow(clippy::type_complexity)] // TSK-1417 : type compose conserve tel quel (alias hors perimetre)
pub struct EcoutePaquets {
    pub opcodes: HashSet<u16>,
    pub reception: Option<Mutex<std::sync::mpsc::Receiver<(u16, Vec<u8>)>>>,
    pub trames: u32,
    pub globales_posees: bool,
}

/// `meteo <type> <intensite>` -> (type, intensite) ; `heure <h>` -> h.
pub fn lire_la_meteo(arg: &str) -> Option<(u32, f32)> {
    let mut m = arg.split_whitespace();
    let genre = m.next()?.parse().ok()?;
    let intensite = m.next().and_then(|v| v.parse().ok()).unwrap_or(1.0f32).clamp(0.0, 1.0);
    Some((genre, intensite))
}

#[allow(clippy::too_many_arguments)]
pub fn pont_api_quest3d_system(
    time: Res<Time<Real>>,
    diagnostics: Res<DiagnosticsStore>,
    meteo: Res<crate::sky::WeatherState>,
    mut reglages_meteo: ResMut<crate::sky::WeatherSettings>,
    mut heure: ResMut<crate::sky::GameTimeState>,
    mut enregistrement: ResMut<crate::enregistrement_video::Enregistrement>,
    replay: Option<Res<crate::replay::ReplayEnCours>>,
    mut ecoute: ResMut<EcoutePaquets>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut chat: Option<ResMut<crate::chat_ui::ChatLog>>,
) {
    let Some(rt) = lua_runtime.as_ref() else { return };
    let Ok(engine) = rt.0.read() else { return };
    ecoute.trames = ecoute.trames.wrapping_add(1);
    if !ecoute.globales_posees {
        ecoute.globales_posees = true;
        let _ = engine.lua.globals().set(
            "Quest3D_OpcodeNumber",
            engine.lua.create_function(|_, nom: String| Ok(quest3d_net::world::replay::numero_de_l_opcode(&nom))).ok(),
        );
        let _ = engine.lua.globals().set(
            "Quest3D_OpcodeName",
            engine.lua.create_function(|_, opcode: u16| Ok(quest3d_net::world::replay::nom_de_l_opcode(opcode))).ok(),
        );
    }
    // Lectures.
    let mut ordres = Vec::new();
    let opcodes_voulus;
    {
        let mut st = engine.state.write();
        st.meteo_lue = (meteo.weather_type, meteo.current_grade);
        st.heure_lue = heure.time_of_day_secs / 3600.0;
        let fps = diagnostics.get(&FrameTimeDiagnosticsPlugin::FPS).and_then(|d| d.smoothed()).unwrap_or(0.0);
        let ms = diagnostics.get(&FrameTimeDiagnosticsPlugin::FRAME_TIME).and_then(|d| d.smoothed()).unwrap_or(0.0);
        st.trame_lue = (ms, fps);
        if let Some(m) = diagnostics.iter().find(|d| d.path().as_str() == "process/mem_usage").and_then(|d| d.value()) {
            st.memoire_lue = m;
        }
        if ecoute.trames.is_multiple_of(30) {
            let lignes = crate::profil_systemes::instantane();
            if !lignes.is_empty() {
                st.profil_lu = lignes.into_iter().map(|l| (l.nom.to_string(), l.appels, l.moyenne_ms, l.pire_ms)).collect();
            }
        }
        st.intentions_quest3d.retain(|(c, a)| {
            if matches!(c.as_str(), "meteo" | "heure" | "record" | "replay") {
                ordres.push((c.clone(), a.clone()));
                false
            } else {
                true
            }
        });
        opcodes_voulus = st.opcodes_ecoutes.clone();
    }
    // Ordres.
    for (c, a) in ordres {
        let message = match c.as_str() {
            "meteo" => match lire_la_meteo(&a) {
                Some((genre, intensite)) => {
                    reglages_meteo.manual_override = true;
                    reglages_meteo.manual_type = genre;
                    reglages_meteo.manual_grade = intensite;
                    None
                }
                None => Some(format!("meteo illisible : {a}")),
            },
            "heure" => match a.trim().parse::<f32>() {
                Ok(h) => {
                    heure.time_of_day_secs = h.rem_euclid(24.0) * 3600.0;
                    None
                }
                Err(_) => Some(format!("heure illisible : {a}")),
            },
            "record" => match a.trim() {
                "start" if enregistrement.en_cours.is_none() => {
                    let f = enregistrement.demarrer(time.elapsed_secs_f64());
                    Some(format!("enregistrement demarre par un addon : {}", f.display()))
                }
                "stop" if enregistrement.en_cours.is_some() => {
                    enregistrement.arreter(time.elapsed_secs_f64());
                    Some("enregistrement arrete par un addon".to_string())
                }
                _ => None,
            },
            _ => match replay.as_ref() {
                Some(r) => {
                    use quest3d_net::world::replay::CommandeReplay as C;
                    let mut mots = a.split_whitespace();
                    let commande = match (mots.next().unwrap_or(""), mots.next()) {
                        ("pause", _) => Some(C::Pause(true)),
                        ("play" | "resume", _) => Some(C::Pause(false)),
                        ("speed", Some(v)) => v.parse().ok().map(C::Vitesse),
                        ("seek", Some(v)) => v.parse::<f32>().ok().map(|s| C::Sauter((s * 1000.0) as u32)),
                        _ => None,
                    };
                    match commande {
                        Some(cmd) => {
                            let _ = r.commandes.send(cmd);
                            None
                        }
                        None => Some(format!("ordre de replay inconnu : {a}")),
                    }
                }
                None => Some("aucun replay en cours".to_string()),
            },
        };
        if let Some(m) = message {
            info!("[api] {m}");
            if let Some(ch) = chat.as_deref_mut() {
                ch.push_system(&format!("Quest3D : {m}"));
            }
        }
    }
    // Paquets.
    if opcodes_voulus != ecoute.opcodes {
        ecoute.opcodes = opcodes_voulus.clone();
        ecoute.reception = if opcodes_voulus.is_empty() {
            quest3d_net::world::replay::ne_plus_ecouter();
            None
        } else {
            Some(Mutex::new(quest3d_net::world::replay::ecouter(opcodes_voulus)))
        };
    }
    if let Some(r) = ecoute.reception.as_ref().and_then(|m| m.lock().ok()) {
        let Ok(dispatch) = engine.lua.globals().get::<quest3d_lua::mlua::Function>("Quest3D_DispatchPacket") else { return };
        for _ in 0..200 {
            let Ok((opcode, octets)) = r.try_recv() else { break };
            let Ok(chaine) = engine.lua.create_string(&octets) else { break };
            if let Err(e) = dispatch.call::<u32>((opcode, chaine)) {
                warn!("[api] ecouteur de paquets : {e}");
            }
        }
    }
}

pub struct ApiQuest3DPlugin;

impl Plugin for ApiQuest3DPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<EcoutePaquets>().add_systems(Update, pont_api_quest3d_system);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordres_de_meteo() {
        assert_eq!(lire_la_meteo("2 0.5"), Some((2, 0.5)));
        assert_eq!(lire_la_meteo("3"), Some((3, 1.0)));
        assert_eq!(lire_la_meteo("1 7"), Some((1, 1.0)));
        assert_eq!(lire_la_meteo("x"), None);
    }
}
