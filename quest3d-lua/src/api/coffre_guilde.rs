//! TSK-545 / TSK-456 -- API du coffre de guilde pour `Blizzard_GuildBankUI`.
//!
//! L'hote recopie le coffre ouvert (`SMSG_GUILD_BANK_LIST`, onglet par onglet) dans
//! [`CoffreGuildeLua`] et tire `GUILDBANKFRAME_OPENED`, `GUILDBANKBAGSLOTS_CHANGED`,
//! `GUILDBANK_UPDATE_MONEY`, `GUILDBANK_UPDATE_TABS` et `GUILDBANKFRAME_CLOSED`. Les gestes du
//! joueur partent en [`IntentionCoffre`] ; rien ne change ici avant la reponse du serveur, seul
//! juge des droits de rang, des retraits du jour et des sacs pleins. Les indices de la 3.3.5a
//! (onglets, cases) partent de 1 ; ceux du serveur de 0.

use std::collections::HashMap;
use std::sync::Arc;

use mlua::prelude::*;
use parking_lot::RwLock;

use crate::state::{IntentionGuilde, LuaGameState};

/// Prix des onglets 1 a 6 en cuivre (AC `GuildBankTabPrice`, `Guild.cpp`).
pub const PRIX_DES_ONGLETS: [u32; 6] = [1_000_000, 2_500_000, 5_000_000, 10_000_000, 25_000_000, 50_000_000];

/// Un objet d'une case du coffre ; nom, icone et qualite viennent du cache d'objets de l'hote.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ObjetCoffreLua {
    pub entree: u32,
    pub nombre: u32,
    pub icone: String,
    pub nom: String,
    pub qualite: u32,
}

/// Un geste du joueur sur le coffre ouvert (indices du serveur, de 0 ; sacs et cases du Lua, de 1).
#[derive(Debug, Clone, PartialEq)]
pub enum IntentionCoffre {
    Onglet(u8),
    DeposerOr(u32),
    RetirerOr(u32),
    AcheterOnglet(u8),
    Fermer,
    /// Objet du sac (`sac`, `case` du Lua) depose dans une case du coffre.
    DepuisLeSac { onglet: u8, emplacement: u8, sac: u32, case: u32, nombre: u32 },
    /// Objet du coffre retire vers une case precise du sac.
    VersUneCase { onglet: u8, emplacement: u8, sac: u32, case: u32, nombre: u32 },
    /// `SetGuildBankTabInfo` : nom et icone (sans chemin) d'un onglet (de 0).
    ModifierOnglet { onglet: u8, nom: String, icone: String },
}

/// Le coffre ouvert, tel que le Lua le lit.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CoffreGuildeLua {
    pub ouvert: bool,
    pub argent: u64,
    /// Onglets achetes : (nom, icone sans chemin).
    pub onglets: Vec<(String, String)>,
    /// Onglet courant, de 1 (0 avant toute selection : lu comme 1).
    pub onglet_courant: u32,
    /// (onglet, case) de 0 -> objet.
    pub objets: HashMap<(u8, u8), ObjetCoffreLua>,
    /// Retraits d'objets restants par onglet de 0 (`withdrawAmount` du dernier envoi de l'onglet).
    pub retraits_restants: HashMap<u8, i32>,
    /// Objet du coffre pris sur le curseur : (onglet, case de 0, nombre a separer, 0 = la pile).
    pub en_main: Option<(u8, u8, u32)>,
    pub intentions: Vec<IntentionCoffre>,
}

impl CoffreGuildeLua {
    pub fn onglet(&self) -> u32 {
        self.onglet_courant.max(1)
    }
}

fn indices(onglet: i64, case: i64) -> Option<(u8, u8)> {
    let o = u8::try_from(onglet.checked_sub(1)?).ok()?;
    let c = u8::try_from(case.checked_sub(1)?).ok()?;
    (o < 6 && c < 98).then_some((o, c))
}

fn chef(s: &LuaGameState) -> bool {
    s.guilde.dans_guilde && s.guilde.rang_local == Some(0)
}

/// Droits d'un onglet (de 0) : voir, deposer, retraits par jour (-1 illimite). Le chef a tout ;
/// sans `MSG_GUILD_PERMISSIONS` recu, l'onglet est montre et le serveur tranchera.
pub fn droits(s: &LuaGameState, onglet: u8) -> (bool, bool, i32) {
    if chef(s) {
        return (true, true, -1);
    }
    match s.guilde.permissions.as_ref().and_then(|p| p.onglets.get(onglet as usize)) {
        Some(&(d, r)) => (d & 0x01 != 0, d & 0x02 != 0, r as i32),
        None => (true, true, 0),
    }
}

/// Lien d'objet d'une case, dans la couleur de sa qualite.
pub fn lien(o: &ObjetCoffreLua) -> String {
    let couleur = match o.qualite {
        0 => "ff9d9d9d",
        2 => "ff1eff00",
        3 => "ff0070dd",
        4 => "ffa335ee",
        5 => "ffff8000",
        6 | 7 => "ffe6cc80",
        _ => "ffffffff",
    };
    format!("|c{couleur}|Hitem:{}:0:0:0:0:0:0:0:0|h[{}]|h|r", o.entree, o.nom)
}

/// Prend un objet du coffre, le pose dans le coffre ou y depose l'objet du curseur.
fn prendre_ou_poser(s: &mut LuaGameState, onglet: u8, case: u8, separer: Option<u32>) {
    // Un objet du sac sur le curseur : depot dans cette case.
    if let Some((sac, case_sac)) = s.cursor_bag_slot.take() {
        let nombre = s.cursor_split_count.take().unwrap_or(0);
        s.cursor_item = None;
        s.coffre_guilde.intentions.push(IntentionCoffre::DepuisLeSac { onglet, emplacement: case, sac, case: case_sac, nombre });
        return;
    }
    // Un objet du coffre sur le curseur : deplacement interne (reposer sur place annule).
    if let Some((de_onglet, de_case, nombre)) = s.coffre_guilde.en_main.take() {
        s.cursor_item = None;
        if (de_onglet, de_case) != (onglet, case) {
            s.intentions_guilde.push(IntentionGuilde::CoffreDeplacer { de_onglet, de_emplacement: de_case, onglet, emplacement: case, nombre: nombre as i32 });
        }
        return;
    }
    let Some(o) = s.coffre_guilde.objets.get(&(onglet, case)).cloned() else { return };
    s.coffre_guilde.en_main = Some((onglet, case, separer.unwrap_or(0).min(o.nombre)));
    s.cursor_item = Some(crate::state::ItemData { id: o.entree, name: o.nom, icon: o.icone, quality: o.qualite, count: separer.unwrap_or(o.nombre), ..Default::default() });
}

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let g = lua.globals();

    let st = state.clone();
    g.set("GetNumGuildBankTabs", lua.create_function(move |_, _: LuaMultiValue| {
        let s = st.read();
        let n = s.coffre_guilde.onglets.len();
        Ok(if n > 0 { n as u32 } else { s.guilde.permissions.as_ref().map_or(0, |p| u32::from(p.onglets_achetes)) })
    })?)?;
    // GetGuildBankTabInfo(onglet) -> nom, icone, visible, depot, retraits par jour, retraits restants.
    let st = state.clone();
    g.set("GetGuildBankTabInfo", lua.create_function(move |lua, onglet: i64| {
        let s = st.read();
        let Some(o) = u8::try_from(onglet - 1).ok() else { return Ok(LuaMultiValue::new()) };
        let Some((nom, icone)) = s.coffre_guilde.onglets.get(o as usize) else { return Ok(LuaMultiValue::new()) };
        let icone = if icone.is_empty() { "Interface\\Icons\\INV_Misc_QuestionMark".to_string() } else if icone.contains('\\') { icone.clone() } else { format!("Interface\\Icons\\{icone}") };
        let (voir, deposer, retraits) = droits(&s, o);
        let restants = s.coffre_guilde.retraits_restants.get(&o).copied().unwrap_or(retraits);
        (nom.clone(), icone, voir, deposer, retraits, restants).into_lua_multi(lua)
    })?)?;
    // GetGuildBankItemInfo(onglet, case) -> texture, nombre, verrouille.
    let st = state.clone();
    g.set("GetGuildBankItemInfo", lua.create_function(move |lua, (onglet, case): (i64, i64)| {
        let s = st.read();
        let Some(o) = indices(onglet, case).and_then(|k| s.coffre_guilde.objets.get(&k)) else { return Ok(LuaMultiValue::new()) };
        let pris = s.coffre_guilde.en_main.is_some_and(|(a, b, _)| indices(onglet, case) == Some((a, b)));
        (o.icone.clone(), o.nombre, pris).into_lua_multi(lua)
    })?)?;
    let st = state.clone();
    g.set("GetGuildBankItemLink", lua.create_function(move |_, (onglet, case): (i64, i64)| {
        let s = st.read();
        Ok(indices(onglet, case).and_then(|k| s.coffre_guilde.objets.get(&k)).map(lien))
    })?)?;
    let st = state.clone();
    g.set("GetGuildBankMoney", lua.create_function(move |_, ()| Ok(st.read().coffre_guilde.argent as f64))?)?;
    let st = state.clone();
    g.set("GetCurrentGuildBankTab", lua.create_function(move |_, ()| Ok(st.read().coffre_guilde.onglet()))?)?;
    let st = state.clone();
    g.set("SetCurrentGuildBankTab", lua.create_function(move |_, onglet: u32| {
        if (1..=6).contains(&onglet) {
            st.write().coffre_guilde.onglet_courant = onglet;
        }
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("QueryGuildBankTab", lua.create_function(move |_, onglet: i64| {
        let mut s = st.write();
        if let Some(o) = u8::try_from(onglet - 1).ok().filter(|o| (*o as usize) < s.coffre_guilde.onglets.len().max(1)) {
            s.coffre_guilde.intentions.push(IntentionCoffre::Onglet(o));
        }
        Ok(())
    })?)?;
    // PickupGuildBankItem(onglet, case) et SplitGuildBankItem(onglet, case, nombre).
    let st = state.clone();
    g.set("PickupGuildBankItem", lua.create_function(move |_, (onglet, case): (i64, i64)| {
        if let Some((o, c)) = indices(onglet, case) {
            prendre_ou_poser(&mut st.write(), o, c, None);
        }
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("SplitGuildBankItem", lua.create_function(move |_, (onglet, case, nombre): (i64, i64, u32)| {
        if let Some((o, c)) = indices(onglet, case).filter(|_| nombre > 0) {
            let mut s = st.write();
            s.coffre_guilde.en_main = None;
            prendre_ou_poser(&mut s, o, c, Some(nombre));
        }
        Ok(())
    })?)?;
    for (nom, deposer) in [("DepositGuildBankMoney", true), ("WithdrawGuildBankMoney", false)] {
        let st = state.clone();
        g.set(nom, lua.create_function(move |_, cuivre: f64| {
            let cuivre = cuivre.clamp(0.0, f64::from(u32::MAX)) as u32;
            if cuivre > 0 {
                st.write().coffre_guilde.intentions.push(if deposer { IntentionCoffre::DeposerOr(cuivre) } else { IntentionCoffre::RetirerOr(cuivre) });
            }
            Ok(())
        })?)?;
    }
    // Or retirable : le chef toujours, sinon le plafond du rang ou ce qu'il reste du jour.
    let st = state.clone();
    g.set("CanWithdrawGuildBankMoney", lua.create_function(move |_, ()| {
        let s = st.read();
        Ok(chef(&s) || s.retrait_restant_guilde != 0 || s.guilde.permissions.as_ref().is_some_and(|p| p.retrait_or != 0))
    })?)?;
    let st = state.clone();
    g.set("GetGuildBankTabCost", lua.create_function(move |_, ()| {
        let s = st.read();
        let n = s.coffre_guilde.onglets.len();
        Ok(PRIX_DES_ONGLETS.get(n).copied())
    })?)?;
    let st = state.clone();
    g.set("BuyGuildBankTab", lua.create_function(move |_, ()| {
        let mut s = st.write();
        let n = s.coffre_guilde.onglets.len();
        if n < 6 {
            s.coffre_guilde.intentions.push(IntentionCoffre::AcheterOnglet(n as u8));
        }
        Ok(())
    })?)?;
    // SetGuildBankTabInfo(onglet, nom, icone) : `GuildBankPopupFrame` passe l'indice de `GetMacroItemIconInfo`
    // (ou un chemin) ; le serveur garde le nom de l'icone sans chemin, comme il le renvoie.
    let st = state.clone();
    g.set("SetGuildBankTabInfo", lua.create_function(move |lua, (onglet, nom, icone): (i64, Option<String>, LuaValue)| {
        let Some(o) = u8::try_from(onglet - 1).ok().filter(|o| *o < 6) else { return Ok(()) };
        let chemin = match icone {
            LuaValue::Integer(_) | LuaValue::Number(_) => match lua.globals().get::<Option<LuaFunction>>("GetMacroItemIconInfo")? {
                Some(f) => f.call::<Option<String>>(icone)?.unwrap_or_default(),
                None => String::new(),
            },
            LuaValue::String(s) => s.to_string_lossy(),
            _ => String::new(),
        };
        let icone = chemin.rsplit(['\\', '/']).next().unwrap_or("").to_string();
        let mut s = st.write();
        let icone = if icone.is_empty() { s.coffre_guilde.onglets.get(o as usize).map(|t| t.1.clone()).unwrap_or_default() } else { icone };
        s.coffre_guilde.intentions.push(IntentionCoffre::ModifierOnglet { onglet: o, nom: nom.unwrap_or_default(), icone });
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("CanEditGuildTabInfo", lua.create_function(move |_, _: LuaMultiValue| Ok(chef(&st.read())))?)?;
    let st = state.clone();
    g.set("CloseGuildBankFrame", lua.create_function(move |_, ()| {
        let mut s = st.write();
        if s.coffre_guilde.ouvert {
            s.coffre_guilde.intentions.push(IntentionCoffre::Fermer);
        }
        if s.coffre_guilde.en_main.take().is_some() {
            s.cursor_item = None;
        }
        Ok(())
    })?)?;
    Ok(())
}

/// `PickupContainerItem` : un objet du coffre pris en main se retire vers cette case du sac.
/// Rend vrai si le geste est consomme.
pub fn retirer_vers_le_sac(s: &mut LuaGameState, sac: u32, case: u32) -> bool {
    let Some((onglet, emplacement, nombre)) = s.coffre_guilde.en_main.take() else { return false };
    s.cursor_item = None;
    s.coffre_guilde.intentions.push(IntentionCoffre::VersUneCase { onglet, emplacement, sac, case, nombre });
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::LuaEngine;

    fn coffre(e: &LuaEngine) {
        let mut s = e.state.write();
        s.coffre_guilde.ouvert = true;
        s.coffre_guilde.argent = 123_456;
        s.coffre_guilde.onglets = vec![("Butin".into(), "INV_Misc_Bag_08".into()), ("Metiers".into(), String::new())];
        s.coffre_guilde.objets.insert((0, 4), ObjetCoffreLua { entree: 2589, nombre: 12, icone: "Interface\\Icons\\INV_Fabric_Linen_01".into(), nom: "Linen Cloth".into(), qualite: 1 });
        s.coffre_guilde.retraits_restants.insert(0, 3);
    }

    /// TSK-545 : onglets, cases, argent et lien lus par le FrameXML.
    #[test]
    fn tsk545_le_coffre_se_lit_par_l_api_du_client() {
        let e = LuaEngine::new().unwrap();
        coffre(&e);
        let (n, nom, icone, voir, restants): (u32, String, String, bool, i32) = e
            .lua
            .load("local nom, icone, voir, _, _, r = GetGuildBankTabInfo(1) return GetNumGuildBankTabs(), nom, icone, voir, r")
            .eval()
            .unwrap();
        assert_eq!((n, nom.as_str(), icone.as_str(), voir, restants), (2, "Butin", "Interface\\Icons\\INV_Misc_Bag_08", true, 3));
        let (tex, nombre, pris): (String, u32, bool) = e.lua.load("return GetGuildBankItemInfo(1, 5)").eval().unwrap();
        assert_eq!((tex.as_str(), nombre, pris), ("Interface\\Icons\\INV_Fabric_Linen_01", 12, false));
        let vide: LuaValue = e.lua.load("return GetGuildBankItemInfo(1, 6)").eval().unwrap();
        assert!(vide.is_nil());
        let lien: String = e.lua.load("return GetGuildBankItemLink(1, 5)").eval().unwrap();
        assert_eq!(lien, "|cffffffff|Hitem:2589:0:0:0:0:0:0:0:0|h[Linen Cloth]|h|r");
        let (argent, cout): (f64, u32) = e.lua.load("return GetGuildBankMoney(), GetGuildBankTabCost()").eval().unwrap();
        assert_eq!((argent, cout), (123_456.0, 5_000_000));
        e.lua.load("SetCurrentGuildBankTab(2) QueryGuildBankTab(GetCurrentGuildBankTab())").exec().unwrap();
        assert_eq!(e.state.read().coffre_guilde.intentions, vec![IntentionCoffre::Onglet(1)]);
    }

    /// TSK-545 : retrait (coffre -> case du sac), depot (sac -> coffre), deplacement interne et or.
    #[test]
    fn tsk545_depot_et_retrait_d_objets_deviennent_des_intentions() {
        let e = LuaEngine::new().unwrap();
        coffre(&e);
        // Retrait : prise dans le coffre, pose sur la case 3 du sac 1.
        e.lua.load("PickupGuildBankItem(1, 5)").exec().unwrap();
        assert!(e.state.read().cursor_item.as_ref().is_some_and(|i| i.id == 2589));
        let (_, _, pris): (LuaValue, u32, bool) = e.lua.load("return GetGuildBankItemInfo(1, 5)").eval().unwrap();
        assert!(pris, "la case prise est grisee");
        assert!(retirer_vers_le_sac(&mut e.state.write(), 1, 3));
        assert_eq!(e.state.read().coffre_guilde.intentions.last(), Some(&IntentionCoffre::VersUneCase { onglet: 0, emplacement: 4, sac: 1, case: 3, nombre: 0 }));
        assert!(e.state.read().cursor_item.is_none());
        // Depot : un objet du sac sur le curseur pose dans la case 10 de l'onglet 2.
        {
            let mut s = e.state.write();
            s.cursor_bag_slot = Some((0, 2));
            s.cursor_split_count = Some(5);
        }
        e.lua.load("PickupGuildBankItem(2, 10)").exec().unwrap();
        assert_eq!(e.state.read().coffre_guilde.intentions.last(), Some(&IntentionCoffre::DepuisLeSac { onglet: 1, emplacement: 9, sac: 0, case: 2, nombre: 5 }));
        assert!(e.state.read().cursor_bag_slot.is_none());
        // Separation puis pose ailleurs dans le coffre : deplacement interne de 4.
        e.lua.load("SplitGuildBankItem(1, 5, 4) PickupGuildBankItem(1, 7)").exec().unwrap();
        assert_eq!(
            e.state.read().intentions_guilde.last(),
            Some(&IntentionGuilde::CoffreDeplacer { de_onglet: 0, de_emplacement: 4, onglet: 0, emplacement: 6, nombre: 4 })
        );
        // Or, achat d'onglet et fermeture.
        e.lua.load("DepositGuildBankMoney(5000) WithdrawGuildBankMoney(100) BuyGuildBankTab() CloseGuildBankFrame()").exec().unwrap();
        let i = e.state.read().coffre_guilde.intentions.clone();
        assert_eq!(&i[i.len() - 4..], &[IntentionCoffre::DeposerOr(5000), IntentionCoffre::RetirerOr(100), IntentionCoffre::AcheterOnglet(2), IntentionCoffre::Fermer]);
        // Renommer un onglet : l'icone choisie par son indice perd son chemin.
        e.lua.load("GetMacroItemIconInfo = function(i) return i == 3 and 'Interface/Icons/INV_Misc_Gem_01' or nil end SetGuildBankTabInfo(2, 'Gemmes', 3) SetGuildBankTabInfo(1, 'Butin2')").exec().unwrap();
        let i = e.state.read().coffre_guilde.intentions.clone();
        assert_eq!(
            &i[i.len() - 2..],
            &[
                IntentionCoffre::ModifierOnglet { onglet: 1, nom: "Gemmes".into(), icone: "INV_Misc_Gem_01".into() },
                IntentionCoffre::ModifierOnglet { onglet: 0, nom: "Butin2".into(), icone: "INV_Misc_Bag_08".into() },
            ]
        );
        // Une case vide prise ne met rien en main ; un retrait sans prise n'est pas consomme.
        e.lua.load("PickupGuildBankItem(1, 50)").exec().unwrap();
        assert!(!retirer_vers_le_sac(&mut e.state.write(), 1, 1));
    }
}
