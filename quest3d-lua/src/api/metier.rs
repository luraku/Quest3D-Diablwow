//! API C des metiers (`Blizzard_TradeSkillUI`, TSK-547).
//!
//! L'hote pose le metier ouvert (recettes connues, composants portes) et tire
//! `TRADE_SKILL_SHOW`, `TRADE_SKILL_UPDATE`, `TRADE_SKILL_CLOSE`. Une
//! fabrication part en `intentions_metier` : l'hote lance le sort, autant de
//! fois que demande, et les sacs ne bougent qu'a la reponse du serveur.
//! Pas d'en-tete de categorie : ce client ne range pas les recettes par
//! sous-classe d'objet.

use std::sync::Arc;

use mlua::prelude::*;
use parking_lot::RwLock;

use crate::state::{IntentionMetier, LuaGameState, RecetteLua};

/// Les recettes que montre la liste : celles qui passent les filtres. Les indices de l'API
/// (`GetTradeSkillInfo(i)`, `DoTradeSkill(i)`) sont ceux de cette liste, comme dans le client.
fn visibles(s: &LuaGameState) -> Vec<&RecetteLua> {
    s.metier.as_ref().map_or_else(Vec::new, |m| m.recettes.iter().filter(|r| s.metier_filtre.garde(r)).collect())
}

fn recette(st: &Arc<RwLock<LuaGameState>>, i: Option<usize>) -> Option<RecetteLua> {
    let s = st.read();
    let i = i.unwrap_or(s.metier_selection);
    visibles(&s).get(i.checked_sub(1)?).map(|r| (*r).clone())
}

fn lien(objet: u32, nom: &str) -> String {
    format!("|cffffffff|Hitem:{objet}:0:0:0:0:0:0:0:0|h[{nom}]|h|r")
}

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let g = lua.globals();

    // GetTradeSkillLine() -> nom, rang, rang max
    let st = state.clone();
    g.set("GetTradeSkillLine", lua.create_function(move |_, ()| {
        let s = st.read();
        Ok(match &s.metier {
            Some(m) => (Some(m.nom.clone()), m.rang, m.rang_max),
            // Comme le client : « UNKNOWN » hors metier (le titre du cadre
            // le formate sans garde, retour du 28/09).
            None => (Some("UNKNOWN".to_string()), 0, 0),
        })
    })?)?;
    let st = state.clone();
    g.set("GetNumTradeSkills", lua.create_function(move |_, ()| Ok(visibles(&st.read()).len()))?)?;

    // GetTradeSkillInfo(i) -> nom, type, fabricables, deplie, verbe
    let st = state.clone();
    g.set("GetTradeSkillInfo", lua.create_function(move |lua, i: usize| {
        let Some(r) = recette(&st, Some(i)) else { return Ok(LuaMultiValue::new()) };
        Ok(LuaMultiValue::from_vec(vec![
            LuaValue::String(lua.create_string(&r.nom)?),
            LuaValue::String(lua.create_string(&r.difficulte)?),
            LuaValue::Integer(r.fabricables as mlua::Integer),
            LuaValue::Boolean(false),
            LuaValue::Nil,
        ]))
    })?)?;
    let st = state.clone();
    g.set("GetTradeSkillSelectionIndex", lua.create_function(move |_, ()| Ok(st.read().metier_selection))?)?;
    let st = state.clone();
    g.set("SelectTradeSkill", lua.create_function(move |_, i: usize| {
        st.write().metier_selection = i;
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("GetTradeSkillIcon", lua.create_function(move |_, i: usize| Ok(recette(&st, Some(i)).map(|r| r.icone)))?)?;
    let st = state.clone();
    g.set("GetTradeSkillNumMade", lua.create_function(move |_, i: usize| {
        Ok(recette(&st, Some(i)).map_or((0, 0), |r| (r.nombre_min, r.nombre_max)))
    })?)?;
    let st = state.clone();
    g.set("GetTradeSkillNumReagents", lua.create_function(move |_, i: usize| Ok(recette(&st, Some(i)).map_or(0, |r| r.composants.len())))?)?;
    // GetTradeSkillReagentInfo(i, n) -> nom, icone, requis, possede
    let st = state.clone();
    g.set("GetTradeSkillReagentInfo", lua.create_function(move |lua, (i, n): (usize, usize)| {
        let Some((nom, icone, requis, possede)) = recette(&st, Some(i)).and_then(|r| r.composants.get(n.checked_sub(1)?).cloned()) else {
            return Ok(LuaMultiValue::new());
        };
        Ok(LuaMultiValue::from_vec(vec![
            LuaValue::String(lua.create_string(&nom)?),
            LuaValue::String(lua.create_string(&icone)?),
            LuaValue::Integer(requis as mlua::Integer),
            LuaValue::Integer(possede as mlua::Integer),
        ]))
    })?)?;
    let st = state.clone();
    g.set("GetTradeSkillItemLink", lua.create_function(move |_, i: usize| Ok(recette(&st, Some(i)).map(|r| lien(r.objet, &r.nom))))?)?;
    let st = state.clone();
    g.set("GetTradeSkillRecipeLink", lua.create_function(move |_, i: usize| {
        Ok(recette(&st, Some(i)).map(|r| format!("|cffffd000|Henchant:{}|h[{}]|h|r", r.sort, r.nom)))
    })?)?;
    g.set("GetTradeSkillReagentItemLink", lua.create_function(|_, _: LuaMultiValue| Ok(LuaValue::Nil))?)?;
    // GetTradeSkillTools(i) -> nom, possede, nom, possede... (forge, enclume, marteau).
    // Sans outil : aucune valeur, pas `nil` : `BuildColoredListString(GetTradeSkillTools(id))`
    // compte ses arguments, et un `nil` explicite y devenait un outil sans nom --
    // `TRADE_SKILL_SHOW` s'arretait avant de retenir le metier ouvert, et chaque mise a jour
    // suivante coupait la repetition.
    let st = state.clone();
    g.set("GetTradeSkillTools", lua.create_function(move |lua, i: usize| {
        let mut v = Vec::new();
        for (nom, a) in recette(&st, Some(i)).map(|r| r.outils).unwrap_or_default() {
            v.push(LuaValue::String(lua.create_string(&nom)?));
            v.push(LuaValue::Boolean(a));
        }
        Ok(LuaMultiValue::from_vec(v))
    })?)?;
    // Temps de recharge, description : non lus dans les tables.
    for nom in ["GetTradeSkillCooldown", "GetTradeSkillDescription", "GetTradeSkillListLink"] {
        g.set(nom, lua.create_function(|_, _: LuaMultiValue| Ok(LuaMultiValue::new()))?)?;
    }
    // Premiere recette (pas d'en-tete dans ce client) : 1 s'il y en a une.
    let st = state.clone();
    g.set("GetFirstTradeSkill", lua.create_function(move |_, ()| {
        Ok(usize::from(!visibles(&st.read()).is_empty()))
    })?)?;
    // Temps de jeu limite (comptes chinois) : jamais applique ici.
    g.set("GetBillingTimeRested", lua.create_function(|_, ()| Ok(0))?)?;
    g.set("IsTradeSkillLinked", lua.create_function(|_, ()| Ok(false))?)?;

    // Fabrication.
    let st = state.clone();
    g.set("DoTradeSkill", lua.create_function(move |_, (i, nombre): (usize, Option<u32>)| {
        let Some(r) = recette(&st, Some(i)) else { return Ok(()) };
        st.write().intentions_metier.push(IntentionMetier::Fabriquer { sort: r.sort, nombre: nombre.unwrap_or(1).max(1) });
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("StopTradeSkillRepeat", lua.create_function(move |_, ()| {
        st.write().intentions_metier.push(IntentionMetier::Arreter);
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("GetTradeskillRepeatCount", lua.create_function(move |_, ()| Ok(st.read().metier_repetitions.max(1)))?)?;
    let st = state.clone();
    g.set("CloseTradeSkill", lua.create_function(move |_, ()| {
        st.write().intentions_metier.push(IntentionMetier::Fermer);
        Ok(())
    })?)?;

    // Filtres « composants disponibles », nom et niveau : la liste se refait, l'hote tire
    // `TRADE_SKILL_FILTER_UPDATE` (le cadre revient alors a la premiere recette). Un reglage
    // identique ne tire rien.
    fn filtrer(st: &Arc<RwLock<LuaGameState>>, f: impl FnOnce(&mut crate::state::FiltreMetier)) {
        let mut s = st.write();
        let avant = s.metier_filtre.clone();
        f(&mut s.metier_filtre);
        if s.metier_filtre != avant {
            s.metier_filtre_change = true;
        }
    }
    let st = state.clone();
    g.set("TradeSkillOnlyShowMakeable", lua.create_function(move |_, v: LuaValue| {
        let oui = !matches!(v, LuaValue::Nil | LuaValue::Boolean(false)) && !matches!(v, LuaValue::Integer(0));
        filtrer(&st, |f| f.fabricables_seuls = oui);
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("SetTradeSkillItemNameFilter", lua.create_function(move |_, t: Option<String>| {
        filtrer(&st, |f| f.nom = t.unwrap_or_default());
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("SetTradeSkillItemLevelFilter", lua.create_function(move |_, (min, max): (Option<u32>, Option<u32>)| {
        filtrer(&st, |f| f.niveau = (min.unwrap_or(0), max.unwrap_or(0)));
        Ok(())
    })?)?;
    // Sous-classes et emplacements : ce client ne range pas les recettes par categorie
    // d'objet ; une seule categorie, tout emplacement, reglages sans effet.
    g.set("GetTradeSkillSubClasses", lua.create_function(|_, ()| Ok(LuaMultiValue::new()))?)?;
    g.set("GetTradeSkillInvSlots", lua.create_function(|_, ()| Ok(LuaMultiValue::new()))?)?;
    for nom in ["GetTradeSkillSubClassFilter", "GetTradeSkillInvSlotFilter"] {
        g.set(nom, lua.create_function(|_, _: LuaMultiValue| Ok(true))?)?;
    }
    for nom in ["SetTradeSkillSubClassFilter", "SetTradeSkillInvSlotFilter", "ExpandTradeSkillSubClass", "CollapseTradeSkillSubClass"] {
        g.set(nom, lua.create_function(|_, _: LuaMultiValue| Ok(()))?)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::state::{IntentionMetier, MetierLua, RecetteLua};
    use crate::LuaEngine;

    #[test]
    fn metier_lu_et_fabrication_demandee() {
        let e = LuaEngine::new().unwrap();
        e.state.write().metier = Some(MetierLua {
            nom: "First Aid".into(),
            rang: 1,
            rang_max: 75,
            recettes: vec![RecetteLua {
                sort: 3275,
                objet: 1251,
                nom: "Linen Bandage".into(),
                difficulte: "optimal".into(),
                nombre_min: 1,
                nombre_max: 1,
                composants: vec![("Linen Cloth".into(), "Interface\\Icons\\INV_Fabric_Linen_01".into(), 1, 10)],
                fabricables: 10,
                ..Default::default()
            }],
        });
        let (nom, rang, n, recette, genre, fab, cnom, requis, possede): (String, u32, u32, String, String, u32, String, u32, u32) = e
            .lua
            .load(r#"
                local nom, rang = GetTradeSkillLine()
                local r, genre, fab = GetTradeSkillInfo(1)
                local cnom, _, requis, possede = GetTradeSkillReagentInfo(1, 1)
                return nom, rang, GetNumTradeSkills(), r, genre, fab, cnom, requis, possede
            "#)
            .eval()
            .unwrap();
        assert_eq!((nom.as_str(), rang, n, recette.as_str(), genre.as_str(), fab), ("First Aid", 1, 1, "Linen Bandage", "optimal", 10));
        assert_eq!((cnom.as_str(), requis, possede), ("Linen Cloth", 1, 10));
        e.lua.load("DoTradeSkill(1, 3)").exec().unwrap();
        assert_eq!(e.state.read().intentions_metier, vec![IntentionMetier::Fabriquer { sort: 3275, nombre: 3 }]);
    }

    fn recette(sort: u32, nom: &str, fabricables: u32, niveau: u32, outils: Vec<(String, bool)>) -> RecetteLua {
        RecetteLua { sort, nom: nom.into(), difficulte: "optimal".into(), fabricables, niveau, outils, ..Default::default() }
    }

    /// Filtres : la liste et ses indices suivent « composants disponibles », le nom et le
    /// niveau ; `DoTradeSkill(i)` vise la i-eme recette visible ; un changement est signale.
    #[test]
    fn les_filtres_refont_la_liste_et_ses_indices() {
        let e = LuaEngine::new().unwrap();
        e.state.write().metier = Some(MetierLua {
            nom: "First Aid".into(),
            rang: 40,
            rang_max: 75,
            recettes: vec![recette(3276, "Heavy Linen Bandage", 0, 10, vec![]), recette(3275, "Linen Bandage", 4, 1, vec![])],
        });
        let n = |code: &str| -> u32 { e.lua.load(code).eval().unwrap() };
        assert_eq!(n("return GetNumTradeSkills()"), 2);
        e.lua.load("TradeSkillOnlyShowMakeable(1)").exec().unwrap();
        assert!(std::mem::take(&mut e.state.write().metier_filtre_change));
        assert_eq!(n("return GetNumTradeSkills()"), 1);
        let nom: String = e.lua.load("return (GetTradeSkillInfo(1))").eval().unwrap();
        assert_eq!(nom, "Linen Bandage");
        e.lua.load("DoTradeSkill(1, 2)").exec().unwrap();
        assert_eq!(e.state.read().intentions_metier, vec![IntentionMetier::Fabriquer { sort: 3275, nombre: 2 }]);
        e.lua.load("TradeSkillOnlyShowMakeable(1)").exec().unwrap();
        assert!(!e.state.read().metier_filtre_change, "meme reglage : rien a signaler");
        e.lua.load("TradeSkillOnlyShowMakeable(nil); SetTradeSkillItemNameFilter('heavy')").exec().unwrap();
        let nom: String = e.lua.load("return (GetTradeSkillInfo(1))").eval().unwrap();
        assert_eq!((n("return GetNumTradeSkills()"), nom.as_str()), (1, "Heavy Linen Bandage"));
        e.lua.load("SetTradeSkillItemNameFilter(nil); SetTradeSkillItemLevelFilter(8, 12)").exec().unwrap();
        assert_eq!(n("return GetNumTradeSkills()"), 1);
        e.lua.load("SetTradeSkillItemLevelFilter(0, 0)").exec().unwrap();
        assert_eq!(n("return GetNumTradeSkills()"), 2);
    }

    /// Outils : paires (nom, possede), lues par `BuildColoredListString` du vrai FrameXML ;
    /// aucune valeur sans outil.
    #[test]
    fn les_outils_requis_se_lisent_par_paires() {
        let e = LuaEngine::new().unwrap();
        e.state.write().metier = Some(MetierLua {
            nom: "Mining".into(),
            rang: 3,
            rang_max: 75,
            recettes: vec![
                recette(2657, "Copper Bar", 3, 1, vec![("Forge".into(), false)]),
                recette(2661, "Copper Chain Belt", 0, 1, vec![("Anvil".into(), true), ("Blacksmith Hammer".into(), false)]),
                recette(3275, "Linen Bandage", 1, 1, vec![]),
            ],
        });
        let (n1, a1, nb): (String, bool, u32) = e.lua.load("local n, a = GetTradeSkillTools(1) return n, a, select('#', GetTradeSkillTools(2))").eval().unwrap();
        assert_eq!((n1.as_str(), a1, nb), ("Forge", false, 4));
        let rien: u32 = e.lua.load("return select('#', GetTradeSkillTools(3))").eval().unwrap();
        assert_eq!(rien, 0);
    }
}
