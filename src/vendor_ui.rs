//! TSK-210 / TSK-459 : État Marchand / Vendeur et fonctions utilitaires de monnaie.
//! Le rendu de la fenêtre est assuré par `merchant_native::merchant_native_ui_system`.

use bevy::prelude::*;
use quest3d_net::world::VendorList;

/// Onglet actif dans la fenêtre Marchand
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VendorTab {
    #[default]
    Buy,
    Sell,
}

/// État de la fenêtre Marchand / Vendeur
#[derive(Resource, Default)]
pub struct VendorWindowState {
    pub open: bool,
    pub data: Option<VendorList>,
    pub current_tab: VendorTab,
}

/// Convertit une somme de cuivre en po / pa / pc
pub fn format_money(copper: u32) -> String {
    let po = copper / 10000;
    let pa = (copper % 10000) / 100;
    let pc = copper % 100;
    if po > 0 {
        format!("{po} 🪙 {pa} pa {pc} pc")
    } else if pa > 0 {
        format!("{pa} pa {pc} pc")
    } else {
        format!("{pc} pc")
    }
}
