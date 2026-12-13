//! TSK-976 -- accessibilite : filtre de couleur (`quest3dColorFilter`, voir `filtre_couleur`),
//! echelle de l'interface au-dela de celle de Blizzard (`quest3dUIScale`, 0,5 a 2), taille des
//! polices du chat et des bulles (`quest3dChatFontSize`), palette des couleurs de reaction
//! (`quest3dColorPalette` : standard, bleu/orange pour deuteranopie et protanopie, rouge/vert vif
//! pour tritanopie) et reduction des clignotements (`quest3dReduceFlashing`).

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use bevy::prelude::*;

use crate::net_entities::UnitReaction;

static PALETTE: AtomicU32 = AtomicU32::new(0);
static REDUIRE_LE_CLIGNOTEMENT: AtomicBool = AtomicBool::new(false);
static TAILLE_DU_CHAT: AtomicU32 = AtomicU32::new(14f32.to_bits());

#[derive(Resource, Debug, Clone, PartialEq)]
pub struct Accessibilite {
    pub filtre: u8,
    pub echelle_ui: f32,
    pub taille_chat: f32,
    pub palette: u8,
    pub reduire_clignotement: bool,
}

impl Default for Accessibilite {
    fn default() -> Self {
        Self { filtre: 0, echelle_ui: 1.0, taille_chat: 14.0, palette: 0, reduire_clignotement: false }
    }
}

pub fn clignotement_reduit() -> bool {
    REDUIRE_LE_CLIGNOTEMENT.load(Ordering::Relaxed)
}

/// Taille des bulles de dialogue (12 px a la taille de chat par defaut).
pub fn taille_des_bulles() -> f32 {
    12.0 * f32::from_bits(TAILLE_DU_CHAT.load(Ordering::Relaxed)) / 14.0
}

/// La couleur d'une reaction selon la palette active, en RGB 0..1.
pub fn couleur_de_reaction(reaction: UnitReaction) -> (f32, f32, f32) {
    match (PALETTE.load(Ordering::Relaxed), reaction) {
        // Bleu / orange : distinguable pour deuteranopes et protanopes.
        (1, UnitReaction::Hostile) => (1.0, 0.45, 0.0),
        (1, UnitReaction::Neutral) => (1.0, 1.0, 1.0),
        (1, UnitReaction::Friendly) => (0.2, 0.55, 1.0),
        // Tritanopie : rouge vif / vert vif, neutre blanc (le jaune se confond avec le rose).
        (2, UnitReaction::Hostile) => (1.0, 0.1, 0.1),
        (2, UnitReaction::Neutral) => (1.0, 1.0, 1.0),
        (2, UnitReaction::Friendly) => (0.1, 1.0, 0.2),
        (_, UnitReaction::Hostile) => (1.0, 0.0, 0.0),
        (_, UnitReaction::Neutral) => (1.0, 1.0, 0.0),
        (_, UnitReaction::Friendly) => (0.0, 1.0, 0.0),
    }
}

/// Applique les reglages quand ils changent : filtre sur la camera principale, echelle de
/// l'interface (camera d'interface), police du chat (Lua), palette et clignotement (globaux).
pub fn appliquer_system(
    acces: Res<Accessibilite>,
    mut commands: Commands,
    camera: Query<Entity, With<crate::split_screen::PrimaryCamera>>,
    mut camera_ui: Query<&mut Projection, With<quest3d_gui::GuiCamera>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut dernier: Local<Option<Accessibilite>>,
) {
    if dernier.as_ref() == Some(&*acces) {
        return;
    }
    let premiere = dernier.is_none();
    *dernier = Some(acces.clone());
    PALETTE.store(u32::from(acces.palette), Ordering::Relaxed);
    REDUIRE_LE_CLIGNOTEMENT.store(acces.reduire_clignotement, Ordering::Relaxed);
    TAILLE_DU_CHAT.store(acces.taille_chat.to_bits(), Ordering::Relaxed);
    quest3d_gui::ui_scale::regler_l_echelle(acces.echelle_ui);
    if let Ok(mut p) = camera_ui.single_mut() {
        if let Projection::Orthographic(o) = &mut *p {
            o.scaling_mode = bevy::camera::ScalingMode::FixedVertical { viewport_height: quest3d_gui::ui_scale::hauteur_virtuelle() };
        }
    }
    if let Ok(e) = camera.single() {
        match crate::filtre_couleur::matrice_du_reglage(acces.filtre) {
            Some(m) => {
                commands.entity(e).insert(crate::filtre_couleur::FiltreDeCouleur { matrice: m });
            }
            None => {
                commands.entity(e).remove::<crate::filtre_couleur::FiltreDeCouleur>();
            }
        }
    }
    if !premiere || (acces.taille_chat - 14.0).abs() > 0.01 {
        if let Some(rt) = lua_runtime.as_ref() {
            if let Ok(engine) = rt.0.read() {
                crate::gui_host::executer_script_lua(
                    &engine,
                    "accessibilite",
                    &format!(
                        r#"for i = 1, 7 do local f = _G["ChatFrame" .. i] if f and f.SetFont then local chemin, _, drapeaux = f:GetFont() f:SetFont(chemin or "Fonts\\FRIZQT__.TTF", {}, drapeaux) end end"#,
                        acces.taille_chat
                    ),
                );
            }
        }
    }
}

pub struct AccessibilitePlugin;

impl Plugin for AccessibilitePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Accessibilite>().add_plugins(crate::filtre_couleur::FiltreDeCouleurPlugin).add_systems(Update, appliquer_system);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palettes_et_globaux() {
        PALETTE.store(0, Ordering::Relaxed);
        assert_eq!(couleur_de_reaction(UnitReaction::Hostile), (1.0, 0.0, 0.0));
        PALETTE.store(1, Ordering::Relaxed);
        let (r, g, b) = couleur_de_reaction(UnitReaction::Friendly);
        assert!(b > r && b > g, "amical bleu en palette 1");
        let (r, _, b) = couleur_de_reaction(UnitReaction::Hostile);
        assert!(r > b, "hostile orange en palette 1");
        PALETTE.store(0, Ordering::Relaxed);
        TAILLE_DU_CHAT.store(21f32.to_bits(), Ordering::Relaxed);
        assert!((taille_des_bulles() - 18.0).abs() < 1e-5);
        TAILLE_DU_CHAT.store(14f32.to_bits(), Ordering::Relaxed);
    }
}
