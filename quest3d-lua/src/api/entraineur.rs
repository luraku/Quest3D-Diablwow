//! TSK-1421 -- entraineur du client (`Blizzard_TrainerUI`, `ClassTrainerFrame`).
//!
//! L'hote (`src/entraineur_lua.rs`) range ici la liste de `SMSG_TRAINER_LIST` (sorts, couts, niveaux, competences
//! et sorts requis, noms et icones de `Spell.dbc`) ; ces fonctions la servent au FrameXML, filtree par les trois
//! filtres du client (disponible, indisponible, deja appris). `BuyTrainerService` et `CloseTrainer` deposent un geste
//! que l'hote envoie au serveur (`CMSG_TRAINER_BUY_SPELL`). La liste n'a pas d'en-tetes : `GetTrainerServiceInfo`
//! ne rend jamais `header`, et deplier ou replier une ligne ne change rien.

use std::sync::Arc;

use mlua::prelude::*;
use parking_lot::RwLock;

use crate::state::LuaGameState;

/// Un sort propose par l'entraineur.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ServiceDEntraineur {
    pub sort: u32,
    pub nom: String,
    pub rang: String,
    pub icone: String,
    pub description: String,
    /// 0 disponible, 1 indisponible, 2 deja appris.
    pub etat: u8,
    /// Prix en cuivre.
    pub cout: u32,
    /// 1 si le sort est le premier rang d'un metier principal (le client demande confirmation).
    pub points_de_metier: u32,
    pub niveau: u32,
    /// Competence requise : nom, rang, atteinte.
    pub competence: Option<(String, u32, bool)>,
    /// Sorts requis : nom, connu.
    pub prerequis: Vec<(String, bool)>,
    /// Ligne de competence du sort (`GetTrainerServiceSkillLine`).
    pub ligne: String,
}

/// L'entraineur ouvert.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct EntraineurLua {
    pub ouvert: bool,
    pub guid: u64,
    /// Entraineur de metier (`trainer_type` 2).
    pub metier: bool,
    pub salutation: String,
    pub services: Vec<ServiceDEntraineur>,
    /// Filtres disponible, indisponible, appris (`TRAINER_FILTER_*` du client : 1, 1, 0).
    pub filtres: [bool; 3],
    /// Sort choisi dans la liste.
    pub selection: Option<u32>,
}

impl Default for EntraineurLua {
    fn default() -> Self {
        Self {
            ouvert: false,
            guid: 0,
            metier: false,
            salutation: String::new(),
            services: Vec::new(),
            filtres: [true, true, false],
            selection: None,
        }
    }
}

impl EntraineurLua {
    /// Services montres, dans l'ordre du serveur, apres filtrage.
    pub fn visibles(&self) -> Vec<&ServiceDEntraineur> {
        self.services.iter().filter(|s| self.filtres[usize::from(s.etat.min(2))]).collect()
    }

    fn service(&self, index: usize) -> Option<&ServiceDEntraineur> {
        index.checked_sub(1).and_then(|i| self.visibles().get(i).copied())
    }

    /// `GetTrainerSelectionIndex` : le sort choisi s'il est montre, sinon le premier disponible, sinon le premier.
    pub fn index_choisi(&self) -> Option<usize> {
        let v = self.visibles();
        if v.is_empty() {
            return None;
        }
        self.selection
            .and_then(|sort| v.iter().position(|s| s.sort == sort))
            .or_else(|| v.iter().position(|s| s.etat == 0))
            .or(Some(0))
            .map(|i| i + 1)
    }
}

/// Geste du joueur, envoye au serveur par l'hote.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum IntentionEntraineur {
    Acheter(u32),
    Fermer,
}

fn genre(etat: u8) -> &'static str {
    match etat {
        0 => "available",
        2 => "used",
        _ => "unavailable",
    }
}

fn indice_de_filtre(nom: &str) -> Option<usize> {
    match nom {
        "available" => Some(0),
        "unavailable" => Some(1),
        "used" => Some(2),
        _ => None,
    }
}

fn index(v: &LuaValue) -> usize {
    match v {
        LuaValue::Integer(i) => usize::try_from(*i).unwrap_or(0),
        LuaValue::Number(n) if *n > 0.0 => *n as usize,
        _ => 0,
    }
}

fn vrai(v: &LuaValue) -> bool {
    match v {
        LuaValue::Nil | LuaValue::Boolean(false) => false,
        LuaValue::Integer(i) => *i != 0,
        LuaValue::Number(n) => *n != 0.0,
        _ => true,
    }
}

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let globals = lua.globals();

    let st = state.clone();
    globals.set("GetNumTrainerServices", lua.create_function(move |_, ()| Ok(st.read().entraineur.visibles().len()))?)?;
    let st = state.clone();
    globals.set(
        "GetTrainerServiceInfo",
        lua.create_function(move |lua, i: LuaValue| {
            let s = st.read();
            let Some(sv) = s.entraineur.service(index(&i)) else { return Ok(LuaMultiValue::new()) };
            Ok(LuaMultiValue::from_vec(vec![
                LuaValue::String(lua.create_string(&sv.nom)?),
                LuaValue::String(lua.create_string(&sv.rang)?),
                LuaValue::String(lua.create_string(genre(sv.etat))?),
                LuaValue::Nil,
            ]))
        })?,
    )?;
    let st = state.clone();
    globals.set(
        "GetTrainerServiceCost",
        lua.create_function(move |_, i: LuaValue| {
            let s = st.read();
            Ok(s.entraineur.service(index(&i)).map_or((0, 0, 0), |sv| (sv.cout, 0, sv.points_de_metier)))
        })?,
    )?;
    let st = state.clone();
    globals.set(
        "GetTrainerServiceIcon",
        lua.create_function(move |_, i: LuaValue| Ok(st.read().entraineur.service(index(&i)).map(|sv| sv.icone.clone())))?,
    )?;
    let st = state.clone();
    globals.set(
        "GetTrainerServiceDescription",
        lua.create_function(move |_, i: LuaValue| Ok(st.read().entraineur.service(index(&i)).map(|sv| sv.description.clone())))?,
    )?;
    let st = state.clone();
    globals.set(
        "GetTrainerServiceLevelReq",
        lua.create_function(move |_, i: LuaValue| Ok(st.read().entraineur.service(index(&i)).map_or(0, |sv| sv.niveau)))?,
    )?;
    let st = state.clone();
    globals.set(
        "GetTrainerServiceSkillLine",
        lua.create_function(move |_, i: LuaValue| {
            Ok(st.read().entraineur.service(index(&i)).map(|sv| sv.ligne.clone()).filter(|l| !l.is_empty()))
        })?,
    )?;
    // GetTrainerServiceSkillReq(i) -> competence, rang, atteinte (rien si aucune)
    let st = state.clone();
    globals.set(
        "GetTrainerServiceSkillReq",
        lua.create_function(move |lua, i: LuaValue| {
            let s = st.read();
            let Some((nom, rang, ok)) = s.entraineur.service(index(&i)).and_then(|sv| sv.competence.clone()) else {
                return Ok(LuaMultiValue::new());
            };
            Ok(LuaMultiValue::from_vec(vec![
                LuaValue::String(lua.create_string(&nom)?),
                LuaValue::Integer(rang as mlua::Integer),
                if ok { LuaValue::Integer(1) } else { LuaValue::Nil },
            ]))
        })?,
    )?;
    let st = state.clone();
    globals.set(
        "GetTrainerServiceNumAbilityReq",
        lua.create_function(move |_, i: LuaValue| Ok(st.read().entraineur.service(index(&i)).map_or(0, |sv| sv.prerequis.len())))?,
    )?;
    let st = state.clone();
    globals.set(
        "GetTrainerServiceAbilityReq",
        lua.create_function(move |lua, (i, k): (LuaValue, LuaValue)| {
            let s = st.read();
            let Some((nom, ok)) = s.entraineur.service(index(&i)).and_then(|sv| index(&k).checked_sub(1).and_then(|k| sv.prerequis.get(k).cloned())) else {
                return Ok(LuaMultiValue::new());
            };
            Ok(LuaMultiValue::from_vec(vec![
                LuaValue::String(lua.create_string(&nom)?),
                if ok { LuaValue::Integer(1) } else { LuaValue::Nil },
            ]))
        })?,
    )?;
    // Les paliers (« step ») n'existent que pour quelques sorts de metier : le serveur n'en dit rien.
    globals.set("GetTrainerServiceStepReq", lua.create_function(|_, _: LuaMultiValue| Ok(LuaMultiValue::new()))?)?;
    let st = state.clone();
    globals.set("GetTrainerSelectionIndex", lua.create_function(move |_, ()| Ok(st.read().entraineur.index_choisi()))?)?;
    let st = state.clone();
    globals.set(
        "SelectTrainerService",
        lua.create_function(move |_, i: LuaValue| {
            let mut s = st.write();
            let sort = s.entraineur.service(index(&i)).map(|sv| sv.sort);
            if sort.is_some() {
                s.entraineur.selection = sort;
            }
            Ok(())
        })?,
    )?;
    let st = state.clone();
    globals.set(
        "BuyTrainerService",
        lua.create_function(move |_, i: LuaValue| {
            let mut s = st.write();
            // Le serveur refuse aussi un sort indisponible ; le bouton du client est grise, mais un addon peut appeler.
            let Some(sort) = s.entraineur.service(index(&i)).filter(|sv| sv.etat == 0).map(|sv| sv.sort) else { return Ok(()) };
            s.intentions_entraineur.push(IntentionEntraineur::Acheter(sort));
            Ok(())
        })?,
    )?;
    let st = state.clone();
    globals.set(
        "CloseTrainer",
        lua.create_function(move |_, ()| {
            let mut s = st.write();
            if s.entraineur.ouvert {
                s.entraineur.ouvert = false;
                s.intentions_entraineur.push(IntentionEntraineur::Fermer);
            }
            Ok(())
        })?,
    )?;
    let st = state.clone();
    globals.set("IsTradeskillTrainer", lua.create_function(move |_, ()| Ok(st.read().entraineur.metier))?)?;
    let st = state.clone();
    globals.set("GetTrainerGreetingText", lua.create_function(move |_, ()| Ok(st.read().entraineur.salutation.clone()))?)?;
    let st = state.clone();
    globals.set(
        "GetTrainerServiceTypeFilter",
        lua.create_function(move |_, genre: String| {
            Ok(indice_de_filtre(&genre).filter(|&i| st.read().entraineur.filtres[i]).map(|_| 1))
        })?,
    )?;
    let st = state.clone();
    globals.set(
        "__quest3d_filtre_d_entraineur",
        lua.create_function(move |_, (genre, actif, exclusif): (String, LuaValue, LuaValue)| {
            let Some(i) = indice_de_filtre(&genre) else { return Ok(()) };
            let mut s = st.write();
            if vrai(&exclusif) {
                s.entraineur.filtres = [false; 3];
            }
            s.entraineur.filtres[i] = vrai(&actif);
            Ok(())
        })?,
    )?;
    let st = state;
    globals.set(
        "__quest3d_points_de_metier",
        lua.create_function(move |_, ()| Ok(st.read().entraineur.services.iter().map(|s| s.points_de_metier).max().unwrap_or(0)))?,
    )?;
    for nom in ["ExpandTrainerSkillLine", "CollapseTrainerSkillLine"] {
        globals.set(nom, lua.create_function(|_, _: LuaMultiValue| Ok(()))?)?;
    }
    // Le client previent la fenetre (`TRAINER_UPDATE`) quand un filtre change. Les points de metier : le serveur ne
    // marque le premier rang d'un metier principal que si le joueur peut encore en apprendre un (AzerothCore,
    // `SendTrainerList`) ; le second point de personnage vaut donc au moins ce marquage.
    lua.load(
        r#"
        function SetTrainerServiceTypeFilter(genre, actif, exclusif)
            __quest3d_filtre_d_entraineur(genre, actif, exclusif)
            if ClassTrainerFrame and ClassTrainerFrame_OnEvent then
                ClassTrainerFrame_OnEvent(ClassTrainerFrame, "TRAINER_UPDATE")
            end
        end
        local points_avant = UnitCharacterPoints
        function UnitCharacterPoints(unite)
            local talents, metiers = 0, 0
            if points_avant then talents, metiers = points_avant(unite) end
            return talents or 0, math.max(metiers or 0, __quest3d_points_de_metier())
        end
        "#,
    )
    .set_name("quest3d_entraineur")
    .exec()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LuaEngine;

    fn service(sort: u32, nom: &str, etat: u8) -> ServiceDEntraineur {
        ServiceDEntraineur { sort, nom: nom.into(), rang: "Rank 1".into(), etat, cout: 100, niveau: 4, ..Default::default() }
    }

    #[test]
    fn tsk1421_filtres_selection_et_achat() {
        let e = LuaEngine::new().unwrap();
        {
            let mut s = e.state.write();
            s.entraineur = EntraineurLua {
                ouvert: true,
                guid: 42,
                salutation: "Bonjour".into(),
                services: vec![service(1, "Appris", 2), service(2, "Rouge", 1), service(3, "Vert", 0)],
                ..Default::default()
            };
            s.entraineur.services[1].competence = Some(("First Aid".into(), 40, false));
            s.entraineur.services[1].prerequis = vec![("Bandage".into(), true)];
        }
        let eval = |code: &str| e.lua.load(code).eval::<String>().unwrap();
        assert_eq!(eval("return tostring(GetNumTrainerServices())"), "2", "le deja appris est masque par defaut");
        assert_eq!(eval("local n, r, t = GetTrainerServiceInfo(1) return n..'|'..r..'|'..t"), "Rouge|Rank 1|unavailable");
        assert_eq!(eval("return tostring(GetTrainerSelectionIndex())"), "2", "premier sort disponible");
        assert_eq!(eval("local s, r, ok = GetTrainerServiceSkillReq(1) return s..r..tostring(ok)"), "First Aid40nil");
        assert_eq!(eval("local a, ok = GetTrainerServiceAbilityReq(1, 1) return a..tostring(ok)"), "Bandage1");
        assert_eq!(eval("return GetTrainerServiceCost(2)..'|'..GetTrainerServiceLevelReq(2)..'|'..GetTrainerGreetingText()"), "100|4|Bonjour");

        // Achat : un indisponible ne part pas, un disponible si.
        e.lua.load("BuyTrainerService(1) BuyTrainerService(2)").exec().unwrap();
        assert_eq!(std::mem::take(&mut e.state.write().intentions_entraineur), vec![IntentionEntraineur::Acheter(3)]);

        // Filtres : tout montrer, puis seulement les appris (exclusif).
        e.lua.load("SetTrainerServiceTypeFilter('used', 1)").exec().unwrap();
        assert_eq!(eval("return tostring(GetNumTrainerServices())"), "3");
        assert_eq!(eval("return tostring(GetTrainerServiceTypeFilter('used'))"), "1");
        e.lua.load("SetTrainerServiceTypeFilter('used', 1, 1)").exec().unwrap();
        assert_eq!(eval("local n, _, t = GetTrainerServiceInfo(1) return GetNumTrainerServices()..n..t"), "1Apprisused");
        assert_eq!(eval("return tostring(GetTrainerServiceTypeFilter('available'))"), "nil");

        e.lua.load("SelectTrainerService(1) CloseTrainer() CloseTrainer()").exec().unwrap();
        let s = e.state.read();
        assert_eq!(s.entraineur.selection, Some(1));
        assert!(!s.entraineur.ouvert);
        assert_eq!(s.intentions_entraineur, vec![IntentionEntraineur::Fermer], "une seule fermeture");
    }

    #[test]
    fn tsk1421_premier_rang_de_metier_et_points() {
        let e = LuaEngine::new().unwrap();
        assert_eq!(e.lua.load("local a, b = UnitCharacterPoints('player') return b").eval::<u32>().unwrap(), 0);
        e.state.write().entraineur.services = vec![ServiceDEntraineur { points_de_metier: 1, ..service(3273, "First Aid", 0) }];
        assert_eq!(e.lua.load("local a, b = UnitCharacterPoints('player') return b").eval::<u32>().unwrap(), 1);
        assert_eq!(e.lua.load("local m, c1, c2 = GetTrainerServiceCost(1) return c2").eval::<u32>().unwrap(), 1);
    }
}
