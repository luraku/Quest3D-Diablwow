//! TSK-807 -- API C de l'ecurie du chasseur (`PetStableFrame`) et du familier permanent.
//! Les gestes sont mis en file (`pending_ecurie`) ; l'hote les envoie en `CMSG_STABLE_*`.

use std::sync::Arc;

use mlua::prelude::*;
use parking_lot::RwLock;

use crate::state::{FamilleCreature, IntentionEcurie, LuaGameState};

const ICONE_FAMILIER: &str = "Interface\\Icons\\Ability_Hunter_BeastCall";

/// Famille d'une creature a partir de son entree (template recu, puis `CreatureFamily.dbc`).
fn famille_de(s: &LuaGameState, entree: u32) -> Option<&FamilleCreature> {
    s.famille_par_creature.get(&entree).and_then(|f| s.familles_creature.get(f))
}

/// Famille du familier actif, par l'entree de creature que l'hote lui a trouvee.
fn famille_du_familier(s: &LuaGameState) -> Option<&FamilleCreature> {
    s.pet.as_ref().filter(|u| u.exists)?;
    famille_de(s, s.pet_entree)
}

fn regimes_lua(lua: &Lua, regimes: Option<Vec<&'static str>>) -> LuaResult<LuaMultiValue> {
    let mut v = Vec::new();
    for r in regimes.unwrap_or_default() {
        v.push(LuaValue::String(lua.create_string(r)?));
    }
    Ok(LuaMultiValue::from_vec(v))
}

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let g = lua.globals();

    let st = state.clone();
    g.set("IsAtStableMaster", lua.create_function(move |_, ()| Ok(st.read().ecurie.is_some()))?)?;

    let st = state.clone();
    g.set("GetNumStableSlots", lua.create_function(move |_, ()| {
        Ok(st.read().ecurie.as_ref().map_or(0, |e| e.emplacements as u32))
    })?)?;

    let st = state.clone();
    g.set("GetNumStablePets", lua.create_function(move |_, ()| {
        Ok(st.read().ecurie.as_ref().map_or(0, |e| e.en_ecurie.len() as u32 + e.actif.is_some() as u32))
    })?)?;

    // GetStablePetInfo(i) -> icone, nom, niveau, famille, talent ; rien pour un emplacement vide.
    let st = state.clone();
    g.set("GetStablePetInfo", lua.create_function(move |lua, i: i32| {
        let s = st.read();
        let Some(f) = s.ecurie.as_ref().and_then(|e| e.familier(i)) else { return Ok(LuaMultiValue::new()) };
        Ok(LuaMultiValue::from_vec(vec![
            LuaValue::String(lua.create_string(famille_de(&s, f.creature).map_or(ICONE_FAMILIER, |fam| fam.icone.as_str()))?),
            LuaValue::String(lua.create_string(&f.nom)?),
            LuaValue::Integer(f.niveau as mlua::Integer),
            LuaValue::String(lua.create_string(famille_de(&s, f.creature).map_or("", |fam| fam.nom.as_str()))?),
            LuaValue::String(lua.create_string(famille_de(&s, f.creature).and_then(|fam| fam.arbre()).unwrap_or(""))?),
        ]))
    })?)?;

    let st = state.clone();
    g.set("GetSelectedStablePet", lua.create_function(move |_, ()| {
        Ok(st.read().ecurie.as_ref().map_or(-1, |e| e.selection))
    })?)?;

    let st = state.clone();
    g.set("ClickStablePet", lua.create_function(move |_, i: i32| {
        let mut s = st.write();
        let Some(e) = s.ecurie.as_mut() else { return Ok(false) };
        let (selectionne, ordre) = e.cliquer(i);
        if let Some(o) = ordre {
            s.pending_ecurie.push(o);
        }
        Ok(selectionne)
    })?)?;

    let st = state.clone();
    g.set("PickupStablePet", lua.create_function(move |_, i: i32| {
        if let Some(e) = st.write().ecurie.as_mut() {
            e.ramasser(i);
        }
        Ok(())
    })?)?;

    let st = state.clone();
    g.set("GetNextStableSlotCost", lua.create_function(move |_, ()| {
        Ok(st.read().ecurie.as_ref().map_or(0, |e| e.prix_du_suivant()))
    })?)?;

    let st = state.clone();
    g.set("BuyStableSlot", lua.create_function(move |_, ()| {
        st.write().pending_ecurie.push(IntentionEcurie::AcheterEmplacement);
        Ok(())
    })?)?;

    let st = state.clone();
    g.set("ClosePetStables", lua.create_function(move |_, ()| {
        st.write().ecurie = None;
        Ok(())
    })?)?;

    // Regimes alimentaires (`PetFoodMask` de `CreatureFamily.dbc`) ; rien tant que la famille est inconnue.
    let st = state.clone();
    g.set("GetStablePetFoodTypes", lua.create_function(move |lua, i: i32| {
        let s = st.read();
        let regimes = s.ecurie.as_ref().and_then(|e| e.familier(i)).and_then(|f| famille_de(&s, f.creature)).map(|f| f.regimes());
        regimes_lua(lua, regimes)
    })?)?;
    let st = state.clone();
    g.set("GetPetFoodTypes", lua.create_function(move |lua, ()| {
        let s = st.read();
        regimes_lua(lua, famille_du_familier(&s).map(|f| f.regimes()))
    })?)?;
    g.set("SetPetStablePaperdoll", lua.create_function(|_, _m: LuaValue| Ok(()))?)?;

    let st = state.clone();
    g.set("GetPetIcon", lua.create_function(move |_, ()| {
        let s = st.read();
        Ok(s.pet.as_ref().filter(|u| u.exists).map(|_| famille_du_familier(&s).map_or(ICONE_FAMILIER.to_string(), |f| f.icone.clone())))
    })?)?;
    // GetPetExperience() -> experience actuelle, experience du niveau (rien sans familier).
    let st = state.clone();
    g.set("GetPetExperience", lua.create_function(move |_, ()| {
        let s = st.read();
        Ok(match (s.pet.as_ref().is_some_and(|u| u.exists), s.pet_xp) {
            (true, Some((x, m))) => LuaMultiValue::from_vec(vec![LuaValue::Integer(x as mlua::Integer), LuaValue::Integer(m as mlua::Integer)]),
            _ => LuaMultiValue::new(),
        })
    })?)?;
    // GetPetHappiness() -> bonheur (1..3), % de degats, fidelite ; rien sans familier de chasseur.
    let st = state.clone();
    g.set("GetPetHappiness", lua.create_function(move |_, ()| {
        let s = st.read();
        Ok(match s.pet_bonheur {
            0 => LuaMultiValue::new(),
            h => LuaMultiValue::from_vec(vec![
                LuaValue::Integer(h as mlua::Integer),
                LuaValue::Integer(match h { 3 => 125, 2 => 100, _ => 75 }),
                LuaValue::Integer(0),
            ]),
        })
    })?)?;
    // Famille de creature (`CreatureFamily.dbc` + famille du template recu) : seul le familier est connu.
    let st = state.clone();
    g.set("UnitCreatureFamily", lua.create_function(move |_, u: LuaValue| {
        let s = st.read();
        let est_familier = matches!(&u, LuaValue::String(n) if n.to_str().is_ok_and(|n| n.eq_ignore_ascii_case("pet")));
        Ok(if est_familier { famille_du_familier(&s).map(|f| f.nom.clone()).filter(|n| !n.is_empty()) } else { None })
    })?)?;
    let st = state.clone();
    g.set("GetPetTalentTree", lua.create_function(move |_, ()| {
        Ok(famille_du_familier(&st.read()).and_then(|f| f.arbre()))
    })?)?;

    // Abandon / renommage du familier actif.
    let st = state.clone();
    g.set("PetAbandon", lua.create_function(move |_, ()| {
        st.write().pending_ecurie.push(IntentionEcurie::Abandonner);
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("PetRename", lua.create_function(move |_, nom: String| {
        st.write().pending_ecurie.push(IntentionEcurie::Renommer(nom));
        Ok(())
    })?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{EcurieLua, FamilierEcurie};

    #[test]
    fn l_ecurie_se_lit_et_un_depot_met_un_ordre_en_file() {
        let lua = Lua::new();
        let state = Arc::new(RwLock::new(LuaGameState::default()));
        register(&lua, state.clone()).unwrap();
        assert!(!lua.load("return IsAtStableMaster()").eval::<bool>().unwrap());
        let f = |n: u32, nom: &str| FamilierEcurie { numero: n, creature: 1, niveau: 7, nom: nom.into() };
        state.write().ecurie = Some(EcurieLua { maitre: 9, emplacements: 1, actif: Some(f(1, "Rex")), en_ecurie: vec![], selection: -1, curseur: None });
        assert_eq!(lua.load("return GetNumStableSlots() .. GetNumStablePets()").eval::<String>().unwrap(), "11");
        assert_eq!(lua.load("local _, n, l = GetStablePetInfo(0) return n .. l").eval::<String>().unwrap(), "Rex7");
        assert!(lua.load("return GetStablePetInfo(1) == nil").eval::<bool>().unwrap(), "emplacement vide");
        lua.load("PickupStablePet(0) ClickStablePet(1)").exec().unwrap();
        assert_eq!(state.read().pending_ecurie, vec![IntentionEcurie::MettreEnEcurie]);
        assert_eq!(lua.load("return GetNextStableSlotCost()").eval::<u32>().unwrap(), 50_000);
        lua.load("ClosePetStables()").exec().unwrap();
        assert!(state.read().ecurie.is_none());
    }

    #[test]
    fn la_famille_donne_nom_icone_regimes_et_arbre() {
        let lua = Lua::new();
        let state = Arc::new(RwLock::new(LuaGameState::default()));
        register(&lua, state.clone()).unwrap();
        {
            let mut s = state.write();
            s.familles_creature.insert(
                1,
                FamilleCreature { nom: "Wolf".into(), icone: "Interface\\Icons\\Ability_Hunter_Pet_Wolf".into(), regime: 0b0100_0001, talent: 0 },
            );
            s.famille_par_creature.insert(299, 1);
            s.pet_entree = 299;
            s.pet = Some(crate::state::UnitData { exists: true, ..Default::default() });
            s.ecurie = Some(EcurieLua {
                maitre: 9,
                emplacements: 1,
                actif: None,
                en_ecurie: vec![FamilierEcurie { numero: 1, creature: 299, niveau: 3, nom: "Rex".into() }],
                selection: -1,
                curseur: None,
            });
        }
        assert_eq!(
            lua.load("local i, n, l, f, t = GetStablePetInfo(1) return i .. '|' .. f .. '|' .. t").eval::<String>().unwrap(),
            "Interface\\Icons\\Ability_Hunter_Pet_Wolf|Wolf|Ferocity"
        );
        assert_eq!(lua.load("return table.concat({GetStablePetFoodTypes(1)}, ',')").eval::<String>().unwrap(), "Meat,Raw Meat");
        assert_eq!(lua.load("return UnitCreatureFamily('pet') .. GetPetTalentTree() .. GetPetFoodTypes()").eval::<String>().unwrap(), "WolfFerocityMeat");
        // Sans familier actif, rien n'est invente.
        state.write().pet = None;
        assert!(lua.load("return UnitCreatureFamily('pet') == nil and GetPetTalentTree() == nil").eval::<bool>().unwrap());
    }
}
