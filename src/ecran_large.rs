//! TSK-970 -- ecrans larges : interface bornee a un format (`quest3dUIAspect` : suit la fenetre,
//! 16:9, 16:10) et champ de vision horizontal (`quest3dFovMode`) : le `fov` vertical de la camera
//! vaut `2 atan(tan(h/2) / format)`, la scene garde la meme largeur de vue quel que soit le format.
//! La fenetre redimensionnee ou le format change rebatissent la mise en page de l'interface.

use bevy::prelude::*;
use bevy::window::PrimaryWindow;

#[derive(Resource, Debug, Clone, PartialEq)]
pub struct ChampDeVision {
    /// Vrai : `degres` est un champ horizontal ; faux : vertical (comportement d'origine).
    pub horizontal: bool,
    pub degres: f32,
}

impl Default for ChampDeVision {
    fn default() -> Self {
        Self { horizontal: false, degres: 60.0 }
    }
}

/// 0 : suit la fenetre, 1 : 16:9 au plus, 2 : 16:10 au plus.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FormatDeLInterface(pub u8);

pub fn format_max_de(mode: u8) -> Option<f32> {
    match mode {
        1 => Some(16.0 / 9.0),
        2 => Some(16.0 / 10.0),
        _ => None,
    }
}

/// Le champ vertical (radians) a poser sur la camera.
pub fn fov_vertical(champ: &ChampDeVision, format: f32) -> f32 {
    let d = champ.degres.clamp(30.0, 150.0).to_radians();
    if champ.horizontal && format > 0.0 {
        2.0 * ((d * 0.5).tan() / format).atan()
    } else {
        d
    }
}

/// Applique le champ de vision quand il change ou que le format de la fenetre change.
pub fn appliquer_le_champ_de_vision_system(
    champ: Res<ChampDeVision>,
    fenetres: Query<&Window, With<PrimaryWindow>>,
    mut projections: Query<&mut Projection, (With<Camera3d>, With<crate::split_screen::PrimaryCamera>)>,
    mut dernier: Local<Option<(ChampDeVision, u32)>>,
) {
    let Ok(w) = fenetres.single() else { return };
    let format = if w.height() > 0.0 { w.width() / w.height() } else { 4.0 / 3.0 };
    let cle = (champ.clone(), format.to_bits());
    if dernier.as_ref() == Some(&cle) {
        return;
    }
    *dernier = Some(cle);
    if let Some(mut p) = projections.iter_mut().next() {
        if let Projection::Perspective(pp) = &mut *p {
            pp.fov = fov_vertical(&champ, format);
        }
    }
}

/// Mode, largeur, hauteur, format impose (ecran partage), echelle : ce qui rebatit la mise en page.
type CleDuFormat = (u8, u32, u32, u32, u32);

/// Rebatit la mise en page quand la fenetre ou le format borne change (l'arene est conservee).
pub fn suivre_le_format_system(
    format: Res<FormatDeLInterface>,
    fenetres: Query<&Window, With<PrimaryWindow>>,
    mut gui_state: ResMut<quest3d_gui::GuiState>,
    partage: Option<Res<crate::ecran_partage::FormatDuJoueur1>>,
    mut dernier: Local<Option<CleDuFormat>>,
) {
    let Ok(w) = fenetres.single() else { return };
    // TSK-991 : en ecran partage, l'interface du joueur 1 prend le format de sa moitie de fenetre.
    let impose = partage.and_then(|p| p.0);
    quest3d_gui::ui_scale::borner_le_format(impose.or(format_max_de(format.0)));
    let cle = (
        format.0,
        w.width().to_bits(),
        w.height().to_bits(),
        impose.map_or(0, f32::to_bits),
        quest3d_gui::ui_scale::echelle().to_bits(),
    );
    if dernier.as_ref() == Some(&cle) {
        return;
    }
    let premiere = dernier.is_none();
    *dernier = Some(cle);
    if premiere || gui_state.arena.nodes.is_empty() {
        return;
    }
    let ecran = quest3d_gui::ui_scale::ecran_virtuel(w.width(), w.height());
    if (ecran.w - gui_state.screen.w).abs() > 0.5 || (ecran.h - gui_state.screen.h).abs() > 0.5 {
        let arene = gui_state.arena.clone();
        gui_state.load(arene, ecran);
    }
}

pub struct EcranLargePlugin;

impl Plugin for EcranLargePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ChampDeVision>()
            .init_resource::<FormatDeLInterface>()
            .add_systems(Update, (appliquer_le_champ_de_vision_system, suivre_le_format_system));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn champ_horizontal_et_formats() {
        let v = ChampDeVision { horizontal: false, degres: 60.0 };
        assert!((fov_vertical(&v, 2.39) - 60f32.to_radians()).abs() < 1e-6);
        let h = ChampDeVision { horizontal: true, degres: 90.0 };
        // 90 degres horizontaux en 16:9 -> 58,7 degres verticaux ; en 21:9 moins encore.
        let en_16_9 = fov_vertical(&h, 16.0 / 9.0).to_degrees();
        let en_21_9 = fov_vertical(&h, 21.0 / 9.0).to_degrees();
        assert!((en_16_9 - 58.72).abs() < 0.1, "{en_16_9}");
        assert!(en_21_9 < en_16_9 && en_21_9 > 40.0, "{en_21_9}");
        assert_eq!(format_max_de(0), None);
        assert!((format_max_de(1).unwrap() - 1.7778).abs() < 1e-3);
        assert!((format_max_de(2).unwrap() - 1.6).abs() < 1e-6);
    }
}
