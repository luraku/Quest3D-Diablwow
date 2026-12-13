//! TSK-1165 : debusquer les dependances d'ordre implicites entre systemes.
//!
//! - `QUEST3D_AMBIGUITES=1` : Bevy liste au demarrage les paires de systemes en conflit d'acces
//!   sans ordre declare (detection statique, tous les builds).
//! - `QUEST3D_ORDRE_ALEATOIRE=<graine>` (ou `auto`) : Bevy 0.20 melange l'ordre des systemes en
//!   respectant les contraintes declarees ; un bug qui n'apparait qu'avec certaines graines tient a
//!   un ordre implicite. Exige le build `--features ordre-aleatoire` (`bevy/debug`). La graine est
//!   journalisee pour rejouer le meme ordre.
//!
//! Limite (Bevy) : les acces caches (verrou du moteur Lua derriere `Res<LuaRuntime>`) ne sont vus ni
//! par l'une ni par l'autre.

use bevy::ecs::schedule::{LogLevel, ScheduleBuildSettings, ScheduleLabel};
use bevy::prelude::*;

/// La graine demandee : un nombre, ou `auto` (horloge).
pub fn graine(valeur: &str) -> Option<u64> {
    match valeur.trim() {
        "" => None,
        "auto" => Some(quest3d_plateforme::time::SystemTime::now().duration_since(quest3d_plateforme::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1)),
        n => n.parse().ok(),
    }
}

fn regler(app: &mut App, label: impl ScheduleLabel + Clone, ambiguites: bool, melange: Option<u64>) {
    app.edit_schedule(label, |s| {
        let mut r: ScheduleBuildSettings = s.get_build_settings();
        if ambiguites {
            r.ambiguity_detection = LogLevel::Warn;
        }
        #[cfg(feature = "ordre-aleatoire")]
        {
            r.shuffle_seed = melange;
        }
        #[cfg(not(feature = "ordre-aleatoire"))]
        let _ = melange;
        s.set_build_settings(r);
    });
}

/// Applique les deux variables aux plannings de chaque image.
pub fn configurer(app: &mut App) {
    let ambiguites = quest3d_plateforme::env::var("QUEST3D_AMBIGUITES").is_ok_and(|v| v == "1");
    let melange = quest3d_plateforme::env::var("QUEST3D_ORDRE_ALEATOIRE").ok().and_then(|v| graine(&v));
    if !ambiguites && melange.is_none() {
        return;
    }
    if let Some(g) = melange {
        if cfg!(feature = "ordre-aleatoire") {
            info!("[ordre] systemes melanges, graine {g} (QUEST3D_ORDRE_ALEATOIRE={g} pour rejouer)");
        } else {
            warn!("[ordre] QUEST3D_ORDRE_ALEATOIRE ignore : build sans --features ordre-aleatoire");
        }
    }
    if ambiguites {
        info!("[ordre] detection des ambiguites d'ordre active (WARN au premier passage de chaque planning)");
    }
    regler(app, PreUpdate, ambiguites, melange);
    regler(app, Update, ambiguites, melange);
    regler(app, PostUpdate, ambiguites, melange);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_graine_se_lit() {
        assert_eq!(graine("42"), Some(42));
        assert_eq!(graine(""), None);
        assert_eq!(graine("x"), None);
        assert!(graine("auto").is_some());
    }

    /// Une app de test : la detection se pose sans casser le planning.
    #[test]
    fn les_plannings_acceptent_les_reglages() {
        let mut app = App::new();
        app.add_systems(Update, || {});
        regler(&mut app, Update, true, Some(7));
        app.update();
        let r = app.get_schedule(Update).map(|s| s.get_build_settings().ambiguity_detection);
        assert!(matches!(r, Some(LogLevel::Warn)));
    }
}
