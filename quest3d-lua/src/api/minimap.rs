//! API C de la minicarte (`MinimapCluster`, TSK-541 / TSK-572) : zone du
//! joueur, heure du serveur, orientation.
//!
//! L'hote renseigne `zone_courante`, `heure_de_jeu` et `orientation_joueur` ;
//! le zoom est porte par le cadre `Minimap` lui-meme (`frame.rs`).

use std::sync::Arc;

use mlua::prelude::*;
use parking_lot::RwLock;

use crate::state::LuaGameState;

/// Bits de `FactionGroupMask` (AreaTable.dbc).
const MASQUE_ALLIANCE: u32 = 2;
const MASQUE_HORDE: u32 = 4;

fn masque_du_joueur(race: u8) -> u32 {
    match race {
        1 | 3 | 4 | 7 | 11 => MASQUE_ALLIANCE,
        2 | 5 | 6 | 8 | 10 => MASQUE_HORDE,
        _ => 0,
    }
}

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let g = lua.globals();

    let st = state.clone();
    g.set("GetZoneText", lua.create_function(move |_, ()| Ok(st.read().zone_courante.zone.clone()))?)?;
    let st = state.clone();
    g.set("GetRealZoneText", lua.create_function(move |_, ()| Ok(st.read().zone_courante.zone.clone()))?)?;
    let st = state.clone();
    g.set("GetSubZoneText", lua.create_function(move |_, ()| Ok(st.read().zone_courante.sous_zone.clone()))?)?;
    // La minicarte montre la sous-zone, ou la zone hors de toute sous-zone.
    let st = state.clone();
    g.set("GetMinimapZoneText", lua.create_function(move |_, ()| {
        let s = st.read();
        let z = &s.zone_courante;
        Ok(if z.sous_zone.is_empty() { z.zone.clone() } else { z.sous_zone.clone() })
    })?)?;
    // pvpType, isSubZonePvP, factionName.
    let st = state.clone();
    g.set("GetZonePVPInfo", lua.create_function(move |_, ()| {
        let s = st.read();
        let z = &s.zone_courante;
        let nom = |m: u32| match m {
            MASQUE_ALLIANCE => Some("Alliance"),
            MASQUE_HORDE => Some("Horde"),
            _ => None,
        };
        let joueur = masque_du_joueur(s.player.race_id);
        Ok(if z.sanctuaire {
            (Some("sanctuary"), false, None)
        } else if z.masque_faction == MASQUE_ALLIANCE || z.masque_faction == MASQUE_HORDE {
            let genre = if z.masque_faction == joueur { "friendly" } else { "hostile" };
            (Some(genre), false, nom(z.masque_faction))
        } else if z.zone.is_empty() {
            (None, false, None)
        } else {
            (Some("contested"), false, None)
        })
    })?)?;

    let st = state.clone();
    g.set("GetGameTime", lua.create_function(move |_, ()| Ok(st.read().heure_de_jeu))?)?;
    let st = state.clone();
    g.set("GetPlayerFacing", lua.create_function(move |_, ()| Ok(st.read().orientation_joueur))?)?;

    // `GameTime.lua` : constantes et date du client (fournies en C par le
    // client d'origine). Le calendrier n'est pas suivi : aucune invitation.
    g.set("PI", std::f64::consts::PI)?;
    lua.load("date = date or os.date").exec()?;
    // TSK-668 : le calendrier (date, evenements, edition) vit dans `api/calendrier.rs`.

    // Courrier et donjons : rien a signaler tant que ces donnees ne sont pas
    // suivies ; les cadres correspondants restent caches.
    g.set("IsInLFGDungeon", lua.create_function(|_, ()| Ok(false))?)?;

    // TSK-759 : pistage. Les types (nom, texture, cle) sont donnes par l'hote ; chaque type
    // s'active et se desactive seul (`SetTracking(id)` bascule, `SetTracking(nil)` efface tout),
    // ce que `MiniMapTrackingDropDown_Initialize` (coche `active`, entree « Aucun ») comprend.
    let st = state.clone();
    g.set("GetNumTrackingTypes", lua.create_function(move |_, ()| Ok(st.read().pistage.types.len()))?)?;
    let st = state.clone();
    g.set("GetTrackingInfo", lua.create_function(move |lua, id: Option<usize>| {
        let s = st.read();
        let Some(t) = id.and_then(|i| i.checked_sub(1)).and_then(|i| s.pistage.types.get(i)) else {
            return Ok(LuaMultiValue::new());
        };
        let nom: String = match &t.nom_global {
            Some(g) => lua.globals().get::<Option<String>>(g.as_str())?.unwrap_or_else(|| t.nom.clone()),
            None => t.nom.clone(),
        };
        let actif = s.pistage.actifs.contains(&t.cle);
        Ok(LuaMultiValue::from_iter([
            LuaValue::String(lua.create_string(&nom)?),
            LuaValue::String(lua.create_string(&t.texture)?),
            LuaValue::Boolean(actif),
            LuaValue::String(lua.create_string("other")?),
        ]))
    })?)?;
    let st = state.clone();
    g.set("GetTrackingTexture", lua.create_function(move |_, ()| {
        let s = st.read();
        Ok(s.pistage.types.iter().find(|t| s.pistage.actifs.contains(&t.cle)).map(|t| t.texture.clone()))
    })?)?;
    let st = state.clone();
    g.set("SetTracking", lua.create_function(move |_, id: Option<usize>| {
        let mut s = st.write();
        match id {
            None => s.pistage.actifs.clear(),
            Some(i) => {
                let Some(cle) = i.checked_sub(1).and_then(|i| s.pistage.types.get(i)).map(|t| t.cle.clone()) else {
                    return Ok(());
                };
                if !s.pistage.actifs.remove(&cle) {
                    s.pistage.actifs.insert(cle);
                }
            }
        }
        s.pistage.modifie = true;
        Ok(())
    })?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::state::{TypePistage, ZoneLua};
    use mlua::prelude::*;
    use crate::LuaEngine;

    #[test]
    fn la_zone_et_son_statut_viennent_de_l_hote() {
        let e = LuaEngine::new().unwrap();
        {
            let mut s = e.state.write();
            s.player.race_id = 1;
            s.zone_courante = ZoneLua { aire_racine: 12, zone: "Elwynn Forest".into(), sous_zone: "Northshire Valley".into(), masque_faction: 2, sanctuaire: false };
            s.heure_de_jeu = (21, 7);
        }
        let (z, m, pvp, h, mn): (String, String, String, u32, u32) = e
            .lua
            .load("local p = GetZonePVPInfo() local h, m = GetGameTime() return GetZoneText(), GetMinimapZoneText(), p, h, m")
            .eval()
            .unwrap();
        assert_eq!((z.as_str(), m.as_str(), pvp.as_str(), h, mn), ("Elwynn Forest", "Northshire Valley", "friendly", 21, 7));
        e.state.write().player.race_id = 2;
        let pvp: String = e.lua.load("return (GetZonePVPInfo())").eval().unwrap();
        assert_eq!(pvp, "hostile");
    }

    fn pistage(cle: &str, nom: &str, global: Option<&str>) -> TypePistage {
        TypePistage { cle: cle.into(), nom: nom.into(), nom_global: global.map(Into::into), texture: format!("Interface\\Icons\\{cle}") }
    }

    /// TSK-759 C01 : le menu du client lit `GetTrackingInfo`, coche `active`, appelle
    /// `SetTracking(id)` ; l'aller-retour garde l'etat par type.
    #[test]
    fn le_pistage_fait_l_aller_retour() {
        let e = LuaEngine::new().unwrap();
        e.state.write().pistage.types = vec![pistage("banque", "Banker", Some("MINIMAP_TRACKING_BANKER")), pistage("herbes", "Herbes", None)];
        e.lua.load(r#"MINIMAP_TRACKING_BANKER = "Banquier""#).exec().unwrap();
        let (n, nom, tex, actif, cat): (usize, String, String, bool, String) =
            e.lua.load("local a, b, c, d = GetTrackingInfo(1) return GetNumTrackingTypes(), a, b, c, d").eval().unwrap();
        assert_eq!((n, nom.as_str(), tex.as_str(), actif, cat.as_str()), (2, "Banquier", "Interface\\Icons\\banque", false, "other"));
        // aucun actif : pas de texture
        assert!(e.lua.load("return GetTrackingTexture()").eval::<LuaValue>().unwrap().is_nil());
        e.lua.load("SetTracking(2)").exec().unwrap();
        let (actif1, actif2, tex): (bool, bool, String) = e.lua
            .load("local _, _, a1 = GetTrackingInfo(1) local _, _, a2 = GetTrackingInfo(2) return a1, a2, GetTrackingTexture()")
            .eval().unwrap();
        assert_eq!((actif1, actif2, tex.as_str()), (false, true, "Interface\\Icons\\herbes"));
        assert!(e.state.read().pistage.modifie);
        // les types sont independants : un second type s'ajoute, un clic le retire
        e.lua.load("SetTracking(1)").exec().unwrap();
        assert_eq!(e.state.read().pistage.actifs.len(), 2);
        e.lua.load("SetTracking(2)").exec().unwrap();
        assert!(!e.state.read().pistage.actifs.contains("herbes"));
        // « Aucun » efface tout ; un id hors liste ne fait rien ; un id invalide ne plante pas
        e.lua.load("SetTracking(99) SetTracking(0)").exec().unwrap();
        assert_eq!(e.state.read().pistage.actifs.len(), 1);
        e.lua.load("SetTracking(nil)").exec().unwrap();
        assert!(e.state.read().pistage.actifs.is_empty());
        assert!(e.lua.load("return GetTrackingInfo(7)").eval::<LuaMultiValue>().unwrap().is_empty());
    }
}

