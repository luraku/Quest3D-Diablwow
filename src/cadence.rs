//! TSK-971 -- cadence d'affichage : synchronisation verticale (`quest3dVSync` -> `PresentMode`),
//! limiteur d'images par seconde (`quest3dMaxFps`, 0 = sans limite) et cadence reduite quand la
//! fenetre n'a pas le focus (`quest3dBackgroundFps`). Le limiteur dort a la fin de chaque trame
//! (`Last`) jusqu'a l'echeance, en finissant par une attente active d'une milliseconde pour un
//! pas regulier (le `sleep` de Windows a une granularite d'environ 1,5 ms).

use quest3d_plateforme::time::{Duration, Instant};

use bevy::prelude::*;
use bevy::window::{PresentMode, PrimaryWindow};

#[derive(Resource, Debug, Clone, PartialEq)]
pub struct Cadence {
    /// 0 : sans vsync (`Immediate`), 1 : vsync (`AutoVsync`, Fifo), 2 : adaptatif (`AutoNoVsync`,
    /// Mailbox quand le pilote l'offre, sinon Immediate).
    pub vsync: u8,
    /// Images par seconde au plus, fenetre active ; 0 = sans limite.
    pub max_fps: u32,
    /// Images par seconde quand la fenetre n'a pas le focus ; 0 = comme `max_fps`.
    pub fond_fps: u32,
    /// Dernier mode applique a la fenetre.
    applique: Option<u8>,
    /// Fin de la trame precedente.
    derniere: Option<Instant>,
}

impl Default for Cadence {
    fn default() -> Self {
        Self { vsync: 1, max_fps: 0, fond_fps: 30, applique: None, derniere: None }
    }
}

pub fn present_mode_de(vsync: u8) -> PresentMode {
    match vsync {
        0 => PresentMode::Immediate,
        1 => PresentMode::AutoVsync,
        _ => PresentMode::AutoNoVsync,
    }
}

/// Duree minimale d'une trame selon le focus ; `None` = sans limite.
pub fn duree_minimale(cadence: &Cadence, focus: bool) -> Option<Duration> {
    let fps = if focus {
        cadence.max_fps
    } else if cadence.fond_fps > 0 {
        cadence.fond_fps
    } else {
        cadence.max_fps
    };
    (fps > 0).then(|| Duration::from_secs_f64(1.0 / f64::from(fps)))
}

/// Attend jusqu'a `echeance` : sommeil jusqu'a 1 ms avant, puis attente active.
pub fn attendre_jusqu_a(echeance: Instant) {
    // TSK-1202 : pas de sommeil dans le navigateur (il panique) ; il cadence lui-meme les images.
    if cfg!(target_arch = "wasm32") {
        return;
    }
    let marge = Duration::from_millis(1);
    loop {
        let maintenant = Instant::now();
        if maintenant >= echeance {
            return;
        }
        let reste = echeance - maintenant;
        if reste > marge {
            std::thread::sleep(reste - marge);
        } else {
            std::hint::spin_loop();
        }
    }
}

/// Applique le mode de presentation quand il change, puis limite la cadence.
pub fn appliquer_la_cadence_system(mut cadence: ResMut<Cadence>, mut fenetres: Query<&mut Window, With<PrimaryWindow>>) {
    let mut focus = true;
    if let Ok(mut w) = fenetres.single_mut() {
        focus = w.focused;
        if cadence.applique != Some(cadence.vsync) {
            w.present_mode = present_mode_de(cadence.vsync);
            cadence.applique = Some(cadence.vsync);
            info!("[cadence] presentation : {:?}", w.present_mode);
        }
    }
    let maintenant = Instant::now();
    if let (Some(minimale), Some(derniere)) = (duree_minimale(&cadence, focus), cadence.derniere) {
        let echeance = derniere + minimale;
        if echeance > maintenant {
            attendre_jusqu_a(echeance);
        }
    }
    cadence.derniere = Some(Instant::now());
}

pub struct CadencePlugin;

impl Plugin for CadencePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Cadence>().add_systems(Last, appliquer_la_cadence_system);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_et_durees() {
        assert_eq!(present_mode_de(0), PresentMode::Immediate);
        assert_eq!(present_mode_de(1), PresentMode::AutoVsync);
        assert_eq!(present_mode_de(2), PresentMode::AutoNoVsync);
        let c = Cadence { max_fps: 60, fond_fps: 30, ..Default::default() };
        assert_eq!(duree_minimale(&c, true), Some(Duration::from_secs_f64(1.0 / 60.0)));
        assert_eq!(duree_minimale(&c, false), Some(Duration::from_secs_f64(1.0 / 30.0)));
        let libre = Cadence { max_fps: 0, fond_fps: 0, ..Default::default() };
        assert_eq!(duree_minimale(&libre, true), None);
        assert_eq!(duree_minimale(&libre, false), None);
        // Sans limite au premier plan mais 30 i/s en fond.
        let fond = Cadence { max_fps: 0, fond_fps: 30, ..Default::default() };
        assert_eq!(duree_minimale(&fond, true), None);
        assert!(duree_minimale(&fond, false).is_some());
    }

    #[test]
    fn l_attente_respecte_l_echeance() {
        let debut = Instant::now();
        attendre_jusqu_a(debut + Duration::from_millis(8));
        let ecoule = debut.elapsed();
        assert!(ecoule >= Duration::from_millis(8), "{ecoule:?}");
        assert!(ecoule < Duration::from_millis(60), "{ecoule:?}");
    }
}
