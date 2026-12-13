//! Coffre de guilde sous le FrameXML (TSK-545, TSK-456) : `Blizzard_GuildBankUI` s'ouvre au
//! premier `SMSG_GUILD_BANK_LIST` apres `CMSG_GUILD_BANKER_ACTIVATE`, lit le contenu recopie
//! dans `LuaGameState::coffre_guilde`, et ses gestes repartent au serveur vers le coffre ouvert.
//! Le natif (`bank_native::guild_bank_native_ui_system`) ne tourne plus qu'en `--ui-legacy`.

use bevy::prelude::*;
use quest3d_gui::GuiState;
use quest3d_lua::api::coffre_guilde::{IntentionCoffre, ObjetCoffreLua};
use quest3d_lua::state::LuaGameState;
use quest3d_net::world::bank::TransfertCoffre;
use quest3d_net::world::WorldCommand;

use crate::bank_ui::GuildBankWindowState;
use crate::gui_host::{UiFamily, UiFamilyRegistry};

#[derive(Default)]
pub struct EtatCoffreLua {
    ouvert: bool,
    version: u32,
    argent: u64,
    onglets: Vec<(String, String)>,
    objets_decrits: usize,
    curseur: Option<(u8, u8, u32)>,
    demandes: std::collections::HashSet<u32>,
}

/// Ordre reseau d'un geste ; `None` pour un geste local (fermeture) ou une case de sac inconnue.
pub fn ordre_de(vault_guid: u64, i: &IntentionCoffre) -> Option<WorldCommand> {
    let sac_reseau = |sac: u32, case: u32| crate::gui_host::lua_bag_slot_to_network(sac, case);
    Some(match *i {
        IntentionCoffre::Onglet(tab_id) => WorldCommand::GuildBankQueryTab { vault_guid, tab_id, full_update: true },
        IntentionCoffre::DeposerOr(amount) => WorldCommand::GuildBankDepositMoney { vault_guid, amount },
        IntentionCoffre::RetirerOr(amount) => WorldCommand::GuildBankWithdrawMoney { vault_guid, amount },
        IntentionCoffre::AcheterOnglet(tab_id) => WorldCommand::GuildBankBuyTab { vault_guid, tab_id },
        IntentionCoffre::Fermer => return None,
        IntentionCoffre::ModifierOnglet { onglet, ref nom, ref icone } => {
            WorldCommand::GuildBankUpdateTab { banque: vault_guid, onglet, nom: nom.clone(), icone: icone.clone() }
        }
        IntentionCoffre::DepuisLeSac { onglet, emplacement, sac, case, nombre } => {
            let (sac, case) = sac_reseau(sac, case)?;
            WorldCommand::GuildBankSwapItems { vault_guid, transfert: TransfertCoffre::VersLeCoffre { onglet, emplacement, sac, case, nombre: nombre as i32 } }
        }
        IntentionCoffre::VersUneCase { onglet, emplacement, sac, case, nombre } => {
            let (sac, case) = sac_reseau(sac, case)?;
            WorldCommand::GuildBankSwapItems { vault_guid, transfert: TransfertCoffre::VersUneCase { onglet, emplacement, sac, case, nombre: nombre as i32 } }
        }
    })
}

/// Recopie le coffre dans l'etat Lua ; `objet(entree)` rend (nom, icone, qualite) quand l'objet est
/// decrit. Rend les evenements a tirer.
pub fn recopier(
    st: &mut LuaGameState,
    coffre: &GuildBankWindowState,
    objet: &dyn Fn(u32) -> Option<(String, String, u32)>,
) -> Vec<&'static str> {
    let c = &mut st.coffre_guilde;
    let mut evenements = Vec::new();
    let onglets: Vec<(String, String)> = coffre.data.as_ref().map(|d| d.tabs.iter().map(|t| (t.name.clone(), t.icon.clone())).collect()).unwrap_or_default();
    if onglets != c.onglets {
        c.onglets = onglets;
        evenements.push("GUILDBANK_UPDATE_TABS");
    }
    let argent = coffre.data.as_ref().map_or(0, |d| d.money);
    if argent != c.argent {
        c.argent = argent;
        evenements.push("GUILDBANK_UPDATE_MONEY");
    }
    c.retraits_restants = coffre.retraits.clone();
    let mut objets = std::collections::HashMap::new();
    for (onglet, cases) in &coffre.cases {
        for (case, o) in cases {
            let (nom, icone, qualite) = objet(o.item_entry).unwrap_or_else(|| (format!("Item {}", o.item_entry), "Interface\\Icons\\INV_Misc_QuestionMark".into(), 1));
            objets.insert((*onglet, *case), ObjetCoffreLua { entree: o.item_entry, nombre: o.stack_count.max(1), icone, nom, qualite });
        }
    }
    if objets != c.objets {
        c.objets = objets;
        evenements.push("GUILDBANKBAGSLOTS_CHANGED");
    }
    evenements
}

#[allow(clippy::too_many_arguments)]
pub fn sync_lua_coffre_guilde_system(
    registry: Option<Res<UiFamilyRegistry>>,
    lua_runtime: Option<Res<crate::gui_bridge::LuaRuntime>>,
    mut coffre: ResMut<GuildBankWindowState>,
    noms: Res<crate::net_entities::NameCache>,
    icones: Option<Res<crate::icon_cache::IconCache>>,
    world_conn: Res<crate::net_movement::WorldConnection>,
    windows: Query<&Window>,
    mut gui_state: ResMut<GuiState>,
    mut etat: Local<EtatCoffreLua>,
) {
    if !registry.is_some_and(|r| r.is_lua(UiFamily::Bank)) {
        return;
    }
    let Some(runtime) = lua_runtime else { return };
    let Ok(engine) = runtime.0.read() else { return };

    // Gestes du joueur, vers le coffre ouvert seulement (jamais un GUID suppose).
    let gestes = std::mem::take(&mut engine.state.write().coffre_guilde.intentions);
    for geste in gestes {
        if geste == IntentionCoffre::Fermer {
            coffre.fermer();
            continue;
        }
        if !coffre.open || coffre.vault_guid == 0 {
            warn!("[coffre] {geste:?} sans coffre ouvert : ignore");
            continue;
        }
        match ordre_de(coffre.vault_guid, &geste) {
            Some(ordre) => {
                info!("[coffre] {geste:?}");
                world_conn.send(ordre);
            }
            None => warn!("[coffre] {geste:?} : case de sac inconnue"),
        }
    }

    // Contenu : a chaque envoi fusionne, et quand un objet vient d'etre decrit par le serveur.
    let decrits = coffre.cases.values().flat_map(|c| c.values()).filter(|o| noms.items.get(&o.item_entry).is_some_and(|i| i.du_serveur)).count();
    let mut a_tirer = Vec::new();
    if coffre.version != etat.version || decrits != etat.objets_decrits {
        etat.version = coffre.version;
        etat.objets_decrits = decrits;
        for o in coffre.cases.values().flat_map(|c| c.values()) {
            if !noms.items.get(&o.item_entry).is_some_and(|i| i.du_serveur) && etat.demandes.insert(o.item_entry) {
                world_conn.send(WorldCommand::QueryItem { entry: o.item_entry, guid: 0 });
            }
        }
        let objet = |entree: u32| {
            let i = noms.items.get(&entree).filter(|i| i.du_serveur)?;
            let icone = icones.as_deref().and_then(|c| c.get_item_icon_name(i.display_id)).map_or_else(|| "Interface\\Icons\\INV_Misc_QuestionMark".into(), |n| format!("Interface\\Icons\\{n}"));
            Some((i.name.clone(), icone, i.quality as u32))
        };
        a_tirer = recopier(&mut engine.state.write(), &coffre, &objet);
    }

    // Ouverture et fermeture : le serveur ouvre (premier envoi), le joueur ou le FrameXML ferme.
    let mut change = !a_tirer.is_empty();
    if coffre.open != etat.ouvert {
        etat.ouvert = coffre.open;
        change = true;
        {
            let mut st = engine.state.write();
            st.coffre_guilde.ouvert = coffre.open;
            if !coffre.open && st.coffre_guilde.en_main.take().is_some() {
                st.cursor_item = None;
            }
        }
        if coffre.open {
            // Droits du rang par onglet (`GetGuildBankTabInfo`) et or encore retirable.
            world_conn.send(WorldCommand::OrdreGuilde(quest3d_net::world::guilde::OrdreGuilde::Permissions));
        }
        a_tirer.insert(0, if coffre.open { "GUILDBANKFRAME_OPENED" } else { "GUILDBANKFRAME_CLOSED" });
    }
    for ev in a_tirer {
        if !coffre.open && ev != "GUILDBANKFRAME_CLOSED" {
            continue;
        }
        info!("[coffre] {ev}");
        if let Err(err) = engine.fire_event(ev, &[]) {
            warn!("[coffre] {ev} en echec : {err}");
        }
    }

    // L'objet pris en main grise sa case : reexport aussi quand le curseur change.
    let curseur = engine.state.read().coffre_guilde.en_main;
    if curseur != etat.curseur {
        etat.curseur = curseur;
        change = true;
        if coffre.open {
            let _ = engine.fire_event("GUILDBANK_ITEM_LOCK_CHANGED", &[]);
        }
    }
    let argent = engine.state.read().coffre_guilde.argent;
    let onglets = engine.state.read().coffre_guilde.onglets.clone();
    if argent != etat.argent || onglets != etat.onglets {
        etat.argent = argent;
        etat.onglets = onglets;
        change = true;
    }
    if !change {
        return;
    }
    if let Ok(window) = windows.single() {
        let screen = quest3d_gui::ui_scale::ecran_virtuel(window.width(), window.height());
        let racines = UiFamily::Bank.root_frames();
        let sub = crate::gui_host::build_widget_arena_from_lua(&engine.lua, &racines);
        crate::gui_host::merge_lua_sub_arena_into_gui_state(&mut gui_state, sub, &racines, screen);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quest3d_net::world::bank::{GuildBankItemSlot, GuildBankTab};
    use quest3d_net::world::GuildBankList;

    /// TSK-545 : le contenu du serveur arrive au Lua (evenements), les gestes deviennent des ordres
    /// vers le coffre ouvert avec les cases du protocole.
    #[test]
    fn tsk545_le_coffre_du_serveur_arrive_au_lua_et_les_gestes_au_serveur() {
        let mut coffre = GuildBankWindowState { open: true, vault_guid: 0xF11, ..Default::default() };
        coffre.merge_list(GuildBankList {
            money: 9_000,
            tab_id: 0,
            tabs_included: true,
            tabs: vec![GuildBankTab { name: "Butin".into(), icon: "INV_Misc_Bag_08".into() }],
            items: vec![GuildBankItemSlot { slot_id: 4, item_entry: 2589, stack_count: 12, ..Default::default() }],
            ..Default::default()
        });
        let mut st = LuaGameState::default();
        let objet = |e: u32| (e == 2589).then(|| ("Linen Cloth".to_string(), "Interface\\Icons\\INV_Fabric_Linen_01".to_string(), 1));
        let ev = recopier(&mut st, &coffre, &objet);
        assert_eq!(ev, vec!["GUILDBANK_UPDATE_TABS", "GUILDBANK_UPDATE_MONEY", "GUILDBANKBAGSLOTS_CHANGED"]);
        assert_eq!(st.coffre_guilde.objets[&(0, 4)].nom, "Linen Cloth");
        assert!(recopier(&mut st, &coffre, &objet).is_empty(), "rien de neuf, rien a tirer");

        // Depot depuis la case 2 du sac a dos (reseau 255/24) dans la case 10 de l'onglet 1.
        let depot = ordre_de(0xF11, &IntentionCoffre::DepuisLeSac { onglet: 0, emplacement: 9, sac: 0, case: 2, nombre: 0 });
        assert!(matches!(
            depot,
            Some(WorldCommand::GuildBankSwapItems { vault_guid: 0xF11, transfert: TransfertCoffre::VersLeCoffre { onglet: 0, emplacement: 9, sac: 255, case: 24, nombre: 0 } })
        ));
        // Retrait vers la case 3 du sac 1 (reseau 19/2).
        let retrait = ordre_de(0xF11, &IntentionCoffre::VersUneCase { onglet: 0, emplacement: 4, sac: 1, case: 3, nombre: 5 });
        assert!(matches!(
            retrait,
            Some(WorldCommand::GuildBankSwapItems { transfert: TransfertCoffre::VersUneCase { sac: 19, case: 2, nombre: 5, .. }, .. })
        ));
        assert!(matches!(ordre_de(1, &IntentionCoffre::DeposerOr(500)), Some(WorldCommand::GuildBankDepositMoney { amount: 500, .. })));
        assert!(matches!(ordre_de(1, &IntentionCoffre::Onglet(2)), Some(WorldCommand::GuildBankQueryTab { tab_id: 2, full_update: true, .. })));
        assert!(ordre_de(1, &IntentionCoffre::Fermer).is_none());
        assert!(matches!(
            ordre_de(0xF11, &IntentionCoffre::ModifierOnglet { onglet: 1, nom: "Gemmes".into(), icone: "INV_Misc_Gem_01".into() }),
            Some(WorldCommand::GuildBankUpdateTab { banque: 0xF11, onglet: 1, ref nom, ref icone }) if nom == "Gemmes" && icone == "INV_Misc_Gem_01"
        ));
        assert!(ordre_de(1, &IntentionCoffre::DepuisLeSac { onglet: 0, emplacement: 0, sac: 9, case: 99, nombre: 0 }).is_none());
    }

    /// TSK-545 : `Blizzard_GuildBankUI` se monte avec la famille de la banque et s'ouvre a
    /// `GUILDBANKFRAME_OPENED`, cases remplies depuis l'etat recopie.
    #[test]
    fn tsk545_guild_bank_frame_s_ouvre_et_montre_ses_cases() {
        if !crate::chemins::pack_compile_present() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = quest3d_lua::LuaEngine::new().unwrap();
        crate::gui_host::init_ui_family(&engine, UiFamily::Bank, "wotlk-stock").unwrap();
        let mut coffre = GuildBankWindowState { open: true, vault_guid: 7, ..Default::default() };
        coffre.merge_list(GuildBankList {
            money: 1_234_567,
            tab_id: 0,
            tabs_included: true,
            tabs: vec![GuildBankTab { name: "Butin".into(), icon: "INV_Misc_Bag_08".into() }],
            items: vec![GuildBankItemSlot { slot_id: 0, item_entry: 2589, stack_count: 12, ..Default::default() }],
            ..Default::default()
        });
        {
            let mut st = engine.state.write();
            st.guilde.dans_guilde = true;
            st.guilde.rang_local = Some(0);
            st.coffre_guilde.ouvert = true;
            let objet = |_: u32| Some(("Linen Cloth".to_string(), "Interface\\Icons\\INV_Fabric_Linen_01".to_string(), 1));
            recopier(&mut st, &coffre, &objet);
        }
        engine.fire_event("GUILDBANKFRAME_OPENED", &[]).unwrap();
        let (montre, icone, nombre): (bool, Option<String>, String) = engine
            .lua
            .load("local b = GuildBankColumn1Button1 return GuildBankFrame:IsShown(), (_G[b:GetName()..'IconTexture'] or {GetTexture=function() end}):GetTexture(), (_G[b:GetName()..'Count'] and _G[b:GetName()..'Count']:GetText()) or ''")
            .eval()
            .unwrap();
        assert!(montre, "GuildBankFrame reste cache");
        assert!(icone.is_some_and(|t| t.contains("INV_Fabric_Linen_01")), "case 1 sans icone");
        assert_eq!(nombre, "12");
        let arene = crate::gui_host::build_widget_arena_from_lua(&engine.lua, &UiFamily::Bank.root_frames());
        assert!(arene.nodes.iter().any(|n| n.name == "GuildBankFrame" && n.visible), "GuildBankFrame absent de l'arene");
        // Clic droit : rangement automatique dans le sac (geste existant de TSK-545).
        engine.lua.load("AutoStoreGuildBankItem(GetCurrentGuildBankTab(), 1)").exec().unwrap();
        assert!(engine.state.read().intentions_guilde.iter().any(|i| matches!(i, quest3d_lua::state::IntentionGuilde::CoffreVersSac { onglet: 0, emplacement: 0, .. })));
    }
}
