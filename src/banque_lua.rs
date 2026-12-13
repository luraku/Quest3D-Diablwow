//! Banque personnelle sous le FrameXML (TSK-545) : `BankFrame.xml` s'ouvre sur
//! `SMSG_SHOW_BANK`, son contenu vient des conteneurs (`gui_host`, banque et
//! sacs de banque), ses gestes repartent au serveur.

use bevy::prelude::*;
use quest3d_gui::GuiState;
use quest3d_lua::state::{IntentionBanque, SAC_BANQUE};
use quest3d_formats::dbc::DbcTable;
use quest3d_mpq::MpqSet;
use quest3d_net::world::WorldCommand;

use crate::bank_ui::BankWindowState;
use crate::gui_host::{UiFamily, UiFamilyRegistry};
use crate::net_entities::PlayerStats;

/// Prix des sacs de banque, lus dans le client (`BankBagSlotPrices.dbc` :
/// identifiant, prix en cuivre).
#[derive(Resource, Default)]
pub struct PrixDesSacsDeBanque(pub Vec<u32>);

impl PrixDesSacsDeBanque {
    pub fn load(mpq: &MpqSet) -> Self {
        let prix = mpq
            .read("DBFilesClient\\BankBagSlotPrices.dbc")
            .and_then(|o| DbcTable::parse(&o).ok())
            .filter(|t| t.field_count == 2)
            .map(|t| (0..t.record_count).filter_map(|i| t.get_row_by_index(i)).map(|r| r.get_u32(1)).collect())
            .unwrap_or_default();
        Self(prix)
    }
}

#[derive(Default)]
pub struct EtatBanqueLua {
    ouverte: bool,
    contenu: String,
}

#[allow(clippy::too_many_arguments)]
pub fn sync_lua_banque_system(
    registry: Option<Res<UiFamilyRegistry>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut banque: ResMut<BankWindowState>,
    stats: Res<PlayerStats>,
    prix: Option<Res<PrixDesSacsDeBanque>>,
    world_conn: Res<crate::net_movement::WorldConnection>,
    windows: Query<&Window>,
    mut gui_state: ResMut<GuiState>,
    mut etat: Local<EtatBanqueLua>,
) {
    if !registry.is_some_and(|r| r.is_lua(UiFamily::Bank)) {
        return;
    }
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };

    {
        let mut st = engine.state.write();
        st.sacs_de_banque_achetes = stats.bank_bag_slots_purchased.unwrap_or(0) as u32;
        if let Some(p) = prix.as_ref() {
            if st.prix_des_sacs_de_banque != p.0 {
                st.prix_des_sacs_de_banque = p.0.clone();
            }
        }
    }

    // Gestes du joueur.
    let gestes = std::mem::take(&mut engine.state.write().intentions_banque);
    for geste in gestes {
        match geste {
            IntentionBanque::AcheterSac => {
                info!("[banque] achat d'un sac de banque (banquier {:#x})", banque.banker_guid);
                world_conn.send(WorldCommand::BuyBankSlot(banque.banker_guid));
            }
            IntentionBanque::Fermer => banque.open = false,
        }
    }

    // Ouverture et fermeture : le serveur ouvre, le joueur (ou le FrameXML) ferme.
    if banque.open != etat.ouverte {
        etat.ouverte = banque.open;
        engine.state.write().banque_ouverte = banque.open;
        let ev = if banque.open { "BANKFRAME_OPENED" } else { "BANKFRAME_CLOSED" };
        info!("[banque] {ev}");
        if let Err(err) = engine.fire_event(ev, &[]) {
            warn!("[banque] {ev} en echec : {err}");
        }
    }

    // Reexport quand le contenu bouge pendant que la banque est ouverte : les
    // textures changent sans `Show`/`Hide`, que suit le reexport generique.
    let contenu = if banque.open {
        let st = engine.state.read();
        let cases = st.bags.get(&SAC_BANQUE).map(|c| {
            c.iter().map(|o| o.as_ref().map(|i| format!("{}x{}", i.id, i.count)).unwrap_or_default()).collect::<Vec<_>>().join(",")
        });
        let curseur = st.cursor_bag_slot.map(|(b, c)| format!("{b}:{c}")).unwrap_or_default();
        format!("{cases:?}|{}|{curseur}", st.sacs_de_banque_achetes)
    } else {
        String::new()
    };
    if contenu == etat.contenu {
        return;
    }
    etat.contenu = contenu;
    if let Ok(window) = windows.single() {
        let screen = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());
        let racines = UiFamily::Bank.root_frames();
        let sub = crate::gui_host::build_widget_arena_from_lua(&engine.lua, &racines);
        crate::gui_host::merge_lua_sub_arena_into_gui_state(&mut gui_state, sub, &racines, screen);
    }
}
