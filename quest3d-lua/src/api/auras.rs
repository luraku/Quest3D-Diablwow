//! API C des auras (`BuffFrame`, `TargetFrame`, TSK-541) : `UnitAura` et ses
//! raccourcis, retrait d'une aura benefique.
//!
//! L'hote tient `auras` de chaque unite a jour et tire `UNIT_AURA` ; un
//! retrait part en `auras_a_annuler` (`CMSG_CANCEL_AURA`).

use std::sync::Arc;

use mlua::prelude::*;
use parking_lot::RwLock;

use crate::state::{AuraLua, LuaGameState, UnitData};

fn unite<'a>(s: &'a LuaGameState, unit: &str) -> Option<&'a UnitData> {
    match unit.to_ascii_lowercase().as_str() {
        "player" | "vehicle" => Some(&s.player),
        "target" => s.target.as_ref(),
        "focus" => s.focus.as_ref(),
        "pet" => s.pet.as_ref(),
        _ => None,
    }
}

/// Auras retenues par un filtre du client : `HELPFUL` ou `HARMFUL` (par
/// defaut `HELPFUL`), `PLAYER` pour celles du joueur, `CANCELABLE`.
fn filtrer<'a>(auras: &'a [AuraLua], filtre: &str) -> Vec<&'a AuraLua> {
    let f = filtre.to_ascii_uppercase();
    let nefaste = f.contains("HARMFUL");
    let du_joueur = f.contains("PLAYER");
    auras
        .iter()
        .filter(|a| a.nefaste == nefaste)
        .filter(|a| !du_joueur || a.lanceur.as_deref() == Some("player"))
        .collect()
}

/// name, rank, icon, count, debuffType, duration, expirationTime,
/// unitCaster, isStealable, shouldConsolidate, spellId.
fn rendre(lua: &Lua, a: &AuraLua) -> LuaResult<LuaMultiValue> {
    let v: Vec<LuaValue> = vec![
        LuaValue::String(lua.create_string(&a.nom)?),
        LuaValue::String(lua.create_string(&a.rang)?),
        LuaValue::String(lua.create_string(&a.icone)?),
        LuaValue::Integer(if a.empilement > 1 { a.empilement as mlua::Integer } else { 0 }),
        match &a.dissipation {
            Some(d) => LuaValue::String(lua.create_string(d)?),
            None => LuaValue::Nil,
        },
        LuaValue::Number(a.duree),
        LuaValue::Number(a.expiration),
        match &a.lanceur {
            Some(l) => LuaValue::String(lua.create_string(l)?),
            None => LuaValue::Nil,
        },
        LuaValue::Boolean(false),
        LuaValue::Nil,
        LuaValue::Integer(a.spell_id as mlua::Integer),
    ];
    Ok(LuaMultiValue::from_vec(v))
}

/// `index` : rang 1.. dans le filtre, ou nom de l'aura.
fn chercher(s: &LuaGameState, unit: &str, index: &LuaValue, filtre: &str) -> Option<AuraLua> {
    let auras = filtrer(&unite(s, unit)?.auras, filtre);
    match index {
        LuaValue::Integer(i) => auras.get((*i as usize).checked_sub(1)?).map(|a| (*a).clone()),
        LuaValue::Number(n) => auras.get((*n as usize).checked_sub(1)?).map(|a| (*a).clone()),
        LuaValue::String(nom) => {
            let nom = nom.to_str().ok()?.to_string();
            auras.into_iter().find(|a| a.nom == nom).cloned()
        }
        _ => None,
    }
}

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let g = lua.globals();

    // UnitAura(unit, index|nom [, rang] [, filtre]) : le troisieme argument
    // est un filtre quand il n'y en a pas de quatrieme.
    let st = state.clone();
    g.set("UnitAura", lua.create_function(move |lua, (unit, index, a3, a4): (String, LuaValue, Option<String>, Option<String>)| {
        let filtre = a4.or(a3).unwrap_or_else(|| "HELPFUL".into());
        match chercher(&st.read(), &unit, &index, &filtre) {
            Some(a) => rendre(lua, &a),
            None => Ok(LuaMultiValue::new()),
        }
    })?)?;
    for (nom, genre) in [("UnitBuff", "HELPFUL"), ("UnitDebuff", "HARMFUL")] {
        let st = state.clone();
        g.set(nom, lua.create_function(move |lua, (unit, index, a3, a4): (String, LuaValue, Option<String>, Option<String>)| {
            // UnitDebuff(unit, i, 1) : « dissipables » dans le client ;
            // seul `PLAYER` change le tri ici.
            let extra = a4.or(a3).unwrap_or_default();
            let filtre = format!("{genre}|{extra}");
            match chercher(&st.read(), &unit, &index, &filtre) {
                Some(a) => rendre(lua, &a),
                None => Ok(LuaMultiValue::new()),
            }
        })?)?;
    }

    // Seules les auras benefiques du joueur se retirent.
    let st = state.clone();
    g.set("CancelUnitBuff", lua.create_function(move |_, (unit, index, filtre): (String, LuaValue, Option<String>)| {
        let filtre = filtre.unwrap_or_else(|| "HELPFUL".into());
        let mut s = st.write();
        if unit.eq_ignore_ascii_case("player") && !filtre.to_ascii_uppercase().contains("HARMFUL") {
            if let Some(a) = chercher(&s, &unit, &index, &filtre) {
                s.auras_a_annuler.push(a.spell_id);
            }
        }
        // TSK-1001 : une aura benefique du familier se retire aussi (`CMSG_PET_CANCEL_AURA`).
        if unit.eq_ignore_ascii_case("pet") && !filtre.to_ascii_uppercase().contains("HARMFUL") {
            if let Some(a) = chercher(&s, &unit, &index, &filtre) {
                s.auras_du_familier_a_annuler.push(a.spell_id);
            }
        }
        Ok(())
    })?)?;

    // Enchantements temporaires d'arme : non suivis, aucun a montrer.
    // TSK-994 : `SMSG_ITEM_ENCHANT_TIME_UPDATE` par entree de l'arme equipee (main droite 16, main gauche 17).
    let st = state.clone();
    g.set("GetWeaponEnchantInfo", lua.create_function(move |_, ()| {
        let s = st.read();
        let info = |case: usize| -> (bool, u32, u32) {
            let Some(item) = s.equipment.get(case).and_then(|i| i.as_ref()) else { return (false, 0, 0) };
            match s.enchantements_temporaires.get(&item.id) {
                Some((emplacement, fin)) if *fin > s.current_time as f64 => (true, ((*fin - s.current_time as f64) * 1000.0) as u32, *emplacement),
                _ => (false, 0, 0),
            }
        };
        let (d, dm, de) = info(15);
        let (g, gm, ge) = info(16);
        Ok((d, dm, de, g, gm, ge))
    })?)?;
    // TSK-1001 : `CancelItemTempEnchantment(slot)` (main droite 16, main gauche 17) -> `CMSG_CANCEL_TEMP_ENCHANTMENT`.
    let st = state.clone();
    g.set("CancelItemTempEnchantment", lua.create_function(move |_, emplacement: Option<u32>| {
        if let Some(e) = emplacement.filter(|e| (1..=19).contains(e)) {
            st.write().intentions_requete.push(crate::state::IntentionRequete::AnnulerEnchantementTemporaire(e - 1));
        }
        Ok(())
    })?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::state::AuraLua;
    use crate::LuaEngine;

    fn aura(id: u32, nom: &str, nefaste: bool, lanceur: Option<&str>) -> AuraLua {
        AuraLua { spell_id: id, nom: nom.into(), icone: "Interface\\Icons\\X".into(), nefaste, lanceur: lanceur.map(Into::into), ..Default::default() }
    }

    #[test]
    fn les_filtres_rangent_les_auras_comme_le_client() {
        let e = LuaEngine::new().unwrap();
        e.state.write().player.auras = vec![
            aura(1459, "Arcane Intellect", false, Some("player")),
            aura(589, "Shadow Word: Pain", true, None),
            aura(21562, "Power Word: Fortitude", false, None),
        ];
        let (a, b, c, d): (String, String, Option<String>, String) = e
            .lua
            .load("return UnitBuff('player', 2), UnitDebuff('player', 1), UnitAura('player', 2, 'HELPFUL|PLAYER'), (select(11, UnitAura('player', 'Arcane Intellect')))")
            .eval()
            .map(|(a, b, c, d): (String, String, Option<String>, i64)| (a, b, c, d.to_string()))
            .unwrap();
        assert_eq!((a.as_str(), b.as_str(), c, d.as_str()), ("Power Word: Fortitude", "Shadow Word: Pain", None, "1459"));
    }

    #[test]
    fn retirer_une_aura_benefique_part_pour_le_serveur() {
        let e = LuaEngine::new().unwrap();
        e.state.write().player.auras = vec![aura(1459, "Arcane Intellect", false, None), aura(589, "Pain", true, None)];
        e.lua.load("CancelUnitBuff('player', 1) CancelUnitBuff('player', 1, 'HARMFUL') CancelUnitBuff('target', 1)").exec().unwrap();
        assert_eq!(e.state.read().auras_a_annuler, vec![1459]);
    }

    /// TSK-761 : survoler un buff demandait `GameTooltip:SetUnitAura`, absent ; il remplit l'infobulle.
    #[test]
    fn l_infobulle_d_un_buff_porte_son_nom() {
        let e = LuaEngine::new().unwrap();
        e.state.write().player.auras = vec![aura(1459, "Arcane Intellect", false, None)];
        e.lua.load("GameTooltip:SetUnitAura('player', 1, 'HELPFUL'); GameTooltip:SetUnitBuff('player', 1)").exec().expect("SetUnitAura");
        let ligne: String = e.lua.load("return GameTooltip.lines[1].text").eval().unwrap();
        assert_eq!(ligne, "Arcane Intellect");
    }
}
