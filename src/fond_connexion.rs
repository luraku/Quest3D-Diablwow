//! Fond de l'ecran de connexion : image remplacable `ui/fond_connexion.png`,
//! posee sous l'interface GlueXML (profondeur negative, le HUD commence a 1).
//! Visible sur la connexion et la liste des royaumes seulement : la selection
//! de personnage garde son decor 3D.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use bevy::prelude::*;

use crate::AppState;

const IMAGE: &str = "ui/fond_connexion.png";
const IMAGE_LARGEUR: f32 = 1536.0;
const IMAGE_HAUTEUR: f32 = 1024.0;

#[derive(Component)]
pub struct FondConnexion;

/// Panneau noir translucide derriere les textes de l'ecran de connexion
/// (lisibilite sur l'image). `Gauche`/`Droite` suivent le bord de l'ecran, les
/// autres restent au centre ; positions mesurees sur une capture a 1280x720
/// (espace virtuel de 768 de haut).
#[derive(Component, Clone, Copy)]
pub enum PanneauLogin {
    Formulaire,
    ColonneGauche,
    ColonneDroite,
    Copyright,
    Version,
}

impl PanneauLogin {
    /// (centre x, centre y, largeur, hauteur) pour un ecran virtuel de largeur `l`.
    fn boite(self, l: f32) -> (f32, f32, f32, f32) {
        match self {
            Self::Formulaire => (0.0, -120.0, 260.0, 295.0),
            Self::ColonneGauche => (-l / 2.0 + 90.0, -226.0, 160.0, 125.0),
            Self::ColonneDroite => (l / 2.0 - 80.0, -161.0, 120.0, 145.0),
            Self::Copyright => (0.0, -367.0, 400.0, 22.0),
            Self::Version => (-l / 2.0 + 125.0, -363.0, 250.0, 32.0),
        }
    }
}

fn ecran_a_fond(ecran: &str) -> bool {
    matches!(ecran, "login" | "realmlist")
}

/// `OnEnter(MainMenu)` : un seul sprite, masque par defaut.
pub fn poser_le_fond(mut commands: Commands, asset_server: Res<AssetServer>, existant: Query<(), With<FondConnexion>>) {
    if !existant.is_empty() {
        return;
    }
    let racine = quest3d_plateforme::env::var("BEVY_ASSET_ROOT").unwrap_or_else(|_| ".".into());
    if !std::path::Path::new(&racine).join("assets").join(IMAGE).existe() {
        info!("[connexion] {IMAGE} absent : fond d'origine");
        return;
    }
    commands
        .spawn((
            FondConnexion,
            Sprite::from_image(asset_server.load(IMAGE)),
            Transform::from_xyz(0.0, 0.0, -500.0),
            Visibility::Hidden,
        ))
        .with_children(|p| {
            for panneau in [
                PanneauLogin::Formulaire,
                PanneauLogin::ColonneGauche,
                PanneauLogin::ColonneDroite,
                PanneauLogin::Copyright,
                PanneauLogin::Version,
            ] {
                p.spawn((
                    panneau,
                    Sprite::from_color(Color::srgba(0.0, 0.0, 0.0, 0.88), Vec2::ONE),
                    Transform::from_xyz(0.0, 0.0, 10.0),
                ));
            }
        });
}

/// Cadre l'image en « cover » sur l'espace virtuel et la montre selon l'ecran Glue.
pub fn fond_connexion_system(
    runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    windows: Query<&Window>,
    mut fond: Query<(&mut Sprite, &mut Visibility), With<FondConnexion>>,
    mut panneaux: Query<(&PanneauLogin, &mut Sprite, &mut Transform, &mut Visibility), Without<FondConnexion>>,
) {
    let (Some(runtime), Ok((mut sprite, mut visibilite))) = (runtime, fond.single_mut()) else { return };
    let Ok(engine) = runtime.0.read() else { return };
    let ecran: String = engine.lua.load("return GetGlueScreen and GetGlueScreen() or ''").eval().unwrap_or_default();
    let voulue = if ecran_a_fond(&ecran) { Visibility::Inherited } else { Visibility::Hidden };
    if *visibilite != voulue {
        *visibilite = voulue;
    }
    if let Some(w) = windows.iter().next() {
        let h = quest3d_gui::ui_scale::hauteur_virtuelle();
        let l = h * w.width() / w.height().max(1.0);
        // Les panneaux ne vont qu'avec la disposition de la connexion.
        let sur_login = ecran == "login";
        for (p, mut s, mut t, mut v) in &mut panneaux {
            let (x, y, pw, ph) = p.boite(l);
            s.custom_size = Some(Vec2::new(pw, ph));
            t.translation.x = x;
            t.translation.y = y;
            let voulue = if sur_login { Visibility::Inherited } else { Visibility::Hidden };
            if *v != voulue {
                *v = voulue;
            }
        }
        let e = (l / IMAGE_LARGEUR).max(h / IMAGE_HAUTEUR);
        let taille = Some(Vec2::new(IMAGE_LARGEUR * e, IMAGE_HAUTEUR * e));
        if sprite.custom_size != taille {
            sprite.custom_size = taille;
        }
    }
}

pub fn plugin(app: &mut App) {
    // TSK-1031 : seulement avec le decor Quest3D ; le decor d'origine montre la scene du client.
    app.add_systems(OnEnter(AppState::MainMenu), poser_le_fond.run_if(crate::decor_avant_jeu::decor_quest3d))
        .add_systems(Update, fond_connexion_system.run_if(in_state(AppState::MainMenu)).run_if(crate::decor_avant_jeu::decor_quest3d));
}

#[cfg(test)]
mod tests {
    use super::ecran_a_fond;

    #[test]
    fn le_fond_couvre_connexion_et_royaumes_pas_la_selection() {
        assert!(ecran_a_fond("login"));
        assert!(ecran_a_fond("realmlist"));
        assert!(!ecran_a_fond("charselect"));
        assert!(!ecran_a_fond("charcreate"));
        assert!(!ecran_a_fond(""));
    }
}
