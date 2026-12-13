//! TSK-657 -- API des hauts faits (`Blizzard_AchievementUI`) : categories, hauts faits, criteres, suivi, statistiques.
//!
//! Deux sources qui ne se melangent pas : le catalogue (noms, points, chaines, criteres) vient du client
//! (`Achievement*.dbc`), ce que le joueur a acquis et sa progression viennent du serveur. Un identifiant
//! absent du catalogue ne renvoie rien, jamais un haut fait invente.

use std::sync::Arc;

use mlua::prelude::*;
use parking_lot::RwLock;

use crate::state::{HautFaitCatalogue, HautsFaitsLua, LuaGameState};

/// Racine des statistiques dans `Achievement_Category.dbc`.
const CATEGORIE_STATISTIQUES: u32 = 1;
/// `ACHIEVEMENT_FLAG_COUNTER` : le « haut fait » est une statistique.
const DRAPEAU_STATISTIQUE: u32 = 0x1;
/// `ACHIEVEMENT_FLAG_HIDDEN` : jamais affiche.
const DRAPEAU_CACHE: u32 = 0x20;
const MAX_SUIVIS: usize = 10;

fn est_acquis(h: &HautsFaitsLua, id: u32) -> bool {
    h.acquis.iter().any(|(i, ..)| *i == id)
}

/// TSK-1344 : racine des hauts faits de guilde (4.x, `GUILD_CATEGORY_ID` de `Blizzard_AchievementUI` Cata).
const CATEGORIE_GUILDE: u32 = 15076;

/// La categorie est-elle sous les statistiques ?
fn sous_les_statistiques(h: &HautsFaitsLua, id: u32) -> bool {
    sous(h, id, CATEGORIE_STATISTIQUES)
}

/// La categorie est-elle `racine` ou l'une de ses descendantes ?
fn sous(h: &HautsFaitsLua, mut id: u32, racine: u32) -> bool {
    for _ in 0..8 {
        if id == racine {
            return true;
        }
        match h.categories.iter().find(|c| c.id == id) {
            Some(c) if c.parent >= 0 => id = c.parent as u32,
            _ => return false,
        }
    }
    false
}

fn suivant(h: &HautsFaitsLua, id: u32) -> Option<&HautFaitCatalogue> {
    h.catalogue.iter().find(|c| c.precedent == id && id != 0)
}

/// Hauts faits visibles d'une categorie, un par chaine : le prochain a faire, ou le dernier si la chaine est finie.
fn visibles(h: &HautsFaitsLua, categorie: u32, race: u8) -> Vec<&HautFaitCatalogue> {
    let alliance = matches!(race, 1 | 3 | 4 | 7 | 11);
    let mut v: Vec<&HautFaitCatalogue> = h
        .catalogue
        .iter()
        .filter(|c| c.categorie == categorie && c.drapeaux & DRAPEAU_CACHE == 0)
        .filter(|c| c.faction < 0 || (c.faction == 1) == alliance)
        .filter(|c| {
            if est_acquis(h, c.id) {
                suivant(h, c.id).is_none()
            } else {
                c.precedent == 0 || est_acquis(h, c.precedent)
            }
        })
        .collect();
    v.sort_by_key(|c| (c.ordre, c.id));
    v
}

fn fiche(lua: &Lua, h: &HautsFaitsLua, c: &HautFaitCatalogue) -> LuaResult<LuaMultiValue> {
    let acquis = h.acquis.iter().find(|(i, ..)| *i == c.id);
    let (mois, jour, annee) = acquis.map_or((0, 0, 0), |&(_, a, m, j)| (m, j, a.saturating_sub(2000)));
    let icone = if c.icone.is_empty() { "Interface\\Icons\\INV_Misc_QuestionMark".to_string() } else { c.icone.clone() };
    (
        c.id, c.nom.clone(), c.points, acquis.is_some(), mois, jour, annee, c.description.clone(), c.drapeaux, icone,
        c.recompense.clone(),
    )
        .into_lua_multi(lua)
}

fn compteur(h: &HautsFaitsLua, critere: u32) -> u64 {
    h.criteres.iter().find(|(c, _)| *c == critere).map_or(0, |(_, v)| *v)
}

fn criteres_de(h: &HautsFaitsLua, haut_fait: u32) -> Vec<&crate::state::CritereHautFait> {
    let mut v: Vec<_> = h.criteres_catalogue.iter().filter(|c| c.haut_fait == haut_fait).collect();
    v.sort_by_key(|c| (c.ordre, c.id));
    v
}

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let g = lua.globals();

    // Le serveur 3.3.5a ne coupe jamais la fenetre des hauts faits.
    g.set("CanShowAchievementUI", lua.create_function(|_, ()| Ok(true))?)?;

    // --- Ce que le joueur a ---
    let st = state.clone();
    g.set("HasCompletedAnyAchievement", lua.create_function(move |_, ()| Ok(!st.read().hauts_faits.acquis.is_empty()))?)?;
    // total des hauts faits du joueur (hors statistiques et cachés, a sa faction), puis ceux qu'il a acquis.
    let st = state.clone();
    g.set("GetNumCompletedAchievements", lua.create_function(move |_, ()| {
        let s = st.read();
        let h = &s.hauts_faits;
        let alliance = matches!(s.player.race_id, 1 | 3 | 4 | 7 | 11);
        let ordinaires = |c: &&HautFaitCatalogue| c.drapeaux & (DRAPEAU_STATISTIQUE | DRAPEAU_CACHE) == 0 && (c.faction < 0 || (c.faction == 1) == alliance);
        let total = h.catalogue.iter().filter(ordinaires).count() as u32;
        let acquis = h.acquis.iter().filter(|(id, ..)| h.catalogue.iter().filter(ordinaires).any(|c| c.id == *id)).count() as u32;
        Ok((total, acquis))
    })?)?;
    let st = state.clone();
    g.set("GetTotalAchievementPoints", lua.create_function(move |_, ()| {
        let h = &st.read().hauts_faits;
        Ok(h.acquis.iter().filter_map(|(id, ..)| h.catalogue.iter().find(|c| c.id == *id)).map(|c| c.points).sum::<u32>())
    })?)?;
    // Les cinq derniers acquis, du plus recent au plus ancien.
    let st = state.clone();
    g.set("GetLatestCompletedAchievements", lua.create_function(move |lua, ()| {
        let h = &st.read().hauts_faits;
        let mut v: Vec<_> = h.acquis.iter().filter(|(id, ..)| h.catalogue.iter().any(|c| c.id == *id && c.drapeaux & DRAPEAU_STATISTIQUE == 0)).collect();
        v.sort_by_key(|a| std::cmp::Reverse((a.1, a.2, a.3)));
        LuaMultiValue::from_vec(v.into_iter().take(5).map(|(id, ..)| LuaValue::Integer((*id) as mlua::Integer)).collect()).into_lua_multi(lua)
    })?)?;

    // --- Categories ---
    // TSK-1344 : trois listes disjointes comme le client 4.x : joueur, statistiques, guilde (onglet a part ; sans
    // cela ses sous-categories « General », « Quetes »... apparaissaient en double a la racine de l'onglet joueur).
    for (nom, liste) in [("GetCategoryList", 0u8), ("GetStatisticsCategoryList", 1), ("GetGuildCategoryList", 2)] {
        let st = state.clone();
        g.set(nom, lua.create_function(move |lua, ()| {
            let h = &st.read().hauts_faits;
            let mut cats: Vec<_> = h
                .categories
                .iter()
                .filter(|c| c.id != CATEGORIE_STATISTIQUES && c.id != CATEGORIE_GUILDE)
                .filter(|c| match (sous_les_statistiques(h, c.id), sous(h, c.id, CATEGORIE_GUILDE)) {
                    (true, _) => liste == 1,
                    (_, true) => liste == 2,
                    _ => liste == 0,
                })
                .collect();
            cats.sort_by_key(|c| (c.ordre, c.id));
            let t = lua.create_table()?;
            for (i, c) in cats.iter().enumerate() {
                t.set(i + 1, c.id)?;
            }
            Ok(t)
        })?)?;
    }
    // titre, parent (-1 : racine), drapeaux
    let st = state.clone();
    g.set("GetCategoryInfo", lua.create_function(move |lua, id: u32| {
        let h = &st.read().hauts_faits;
        let Some(c) = h.categories.iter().find(|c| c.id == id) else { return Ok(LuaMultiValue::new()) };
        (c.nom.clone(), c.parent, c.drapeaux).into_lua_multi(lua)
    })?)?;
    // total visible, acquis, a faire
    let st = state.clone();
    g.set("GetCategoryNumAchievements", lua.create_function(move |_, (id, _tous): (u32, Option<bool>)| {
        let s = st.read();
        let h = &s.hauts_faits;
        let v = visibles(h, id, s.player.race_id);
        let acquis = v.iter().filter(|c| est_acquis(h, c.id)).count() as u32;
        Ok((v.len() as u32, acquis, v.len() as u32 - acquis))
    })?)?;
    let st = state.clone();
    g.set("GetAchievementCategory", lua.create_function(move |_, id: u32| {
        Ok(st.read().hauts_faits.catalogue.iter().find(|c| c.id == id).map(|c| c.categorie))
    })?)?;

    // --- Fiche d'un haut fait : par identifiant, ou par (categorie, rang) ---
    let st = state.clone();
    g.set("GetAchievementInfo", lua.create_function(move |lua, (a, b): (u32, Option<usize>)| {
        let s = st.read();
        let h = &s.hauts_faits;
        let trouve = match b {
            None => h.catalogue.iter().find(|c| c.id == a),
            Some(rang) => visibles(h, a, s.player.race_id).get(rang.saturating_sub(1)).copied(),
        };
        match trouve {
            Some(c) => fiche(lua, h, c),
            None => Ok(LuaMultiValue::new()),
        }
    })?)?;
    // Chaine : l'identifiant precedent, et le suivant avec son etat d'acquisition.
    let st = state.clone();
    g.set("GetPreviousAchievement", lua.create_function(move |lua, id: u32| {
        let h = &st.read().hauts_faits;
        let Some(c) = h.catalogue.iter().find(|c| c.id == id).filter(|c| c.precedent != 0) else { return Ok(LuaMultiValue::new()) };
        (c.precedent, est_acquis(h, c.precedent)).into_lua_multi(lua)
    })?)?;
    let st = state.clone();
    g.set("GetNextAchievement", lua.create_function(move |lua, id: u32| {
        let h = &st.read().hauts_faits;
        let Some(n) = suivant(h, id) else { return Ok(LuaMultiValue::new()) };
        (n.id, est_acquis(h, n.id)).into_lua_multi(lua)
    })?)?;
    let st = state.clone();
    g.set("GetAchievementInfoFromCriteria", lua.create_function(move |lua, critere: u32| {
        let h = &st.read().hauts_faits;
        let Some(c) = h.criteres_catalogue.iter().find(|c| c.id == critere).and_then(|k| h.catalogue.iter().find(|c| c.id == k.haut_fait)) else {
            return Ok(LuaMultiValue::new());
        };
        fiche(lua, h, c)
    })?)?;

    // --- Criteres ---
    let st = state.clone();
    g.set("GetAchievementNumCriteria", lua.create_function(move |_, id: u32| Ok(criteres_de(&st.read().hauts_faits, id).len() as u32))?)?;
    // texte, genre, fait, compteur, compteur requis, joueur, drapeaux, asset, compteur en texte, identifiant du critere
    let st = state.clone();
    g.set("GetAchievementCriteriaInfo", lua.create_function(move |lua, (id, i): (u32, usize)| {
        let h = &st.read().hauts_faits;
        let Some(k) = criteres_de(h, id).get(i.saturating_sub(1)).copied().cloned() else { return Ok(LuaMultiValue::new()) };
        let n = compteur(h, k.id);
        let fait = est_acquis(h, id) || (k.requis > 0 && n >= u64::from(k.requis));
        let mut v = (k.nom.clone(), k.genre, fait, n as u32, k.requis, String::new()).into_lua_multi(lua)?.into_vec();
        v.extend((k.drapeaux, k.asset, n.to_string(), k.id).into_lua_multi(lua)?.into_vec());
        Ok(LuaMultiValue::from_vec(v))
    })?)?;
    // Statistique : la valeur du premier critere, « -- » tant que le serveur n'a rien donne.
    let st = state.clone();
    g.set("GetStatistic", lua.create_function(move |_, (id, _i): (u32, Option<usize>)| {
        let h = &st.read().hauts_faits;
        Ok(criteres_de(h, id).first().and_then(|k| h.criteres.iter().find(|(c, _)| *c == k.id)).map_or("--".to_string(), |(_, v)| v.to_string()))
    })?)?;
    let st = state.clone();
    g.set("GetAchievementLink", lua.create_function(move |_, id: u32| {
        let s = st.read();
        let h = &s.hauts_faits;
        let Some(c) = h.catalogue.iter().find(|c| c.id == id) else { return Ok(None) };
        let (fait, m, j, a) = h.acquis.iter().find(|(i, ..)| *i == id).map_or((0, 0, 0, 0), |&(_, a, m, j)| (1, m, j, a.saturating_sub(2000)));
        Ok(Some(format!("|cffffff00|Hachievement:{id}:{:016X}:{fait}:{m}:{j}:{a}:0:0:0:0|h[{}]|h|r", s.player.guid, c.nom)))
    })?)?;

    // --- Suivi a l'ecran : choix local du joueur, dix au plus ---
    let st = state.clone();
    g.set("GetTrackedAchievements", lua.create_function(move |lua, ()| {
        LuaMultiValue::from_vec(st.read().hauts_faits.suivis.iter().map(|id| LuaValue::Integer((*id) as mlua::Integer)).collect()).into_lua_multi(lua)
    })?)?;
    let st = state.clone();
    g.set("GetNumTrackedAchievements", lua.create_function(move |_, ()| Ok(st.read().hauts_faits.suivis.len() as u32))?)?;
    let st = state.clone();
    g.set("IsTrackedAchievement", lua.create_function(move |_, id: u32| Ok(st.read().hauts_faits.suivis.contains(&id)))?)?;
    let st = state.clone();
    g.set("AddTrackedAchievement", lua.create_function(move |_, id: u32| {
        let mut s = st.write();
        let h = &mut s.hauts_faits;
        if h.suivis.len() < MAX_SUIVIS && !h.suivis.contains(&id) && h.catalogue.iter().any(|c| c.id == id) {
            h.suivis.push(id);
        }
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("RemoveTrackedAchievement", lua.create_function(move |_, id: u32| {
        st.write().hauts_faits.suivis.retain(|i| *i != id);
        Ok(())
    })?)?;

    // --- Comparaison avec un autre joueur : aucune donnee d'inspection de hauts faits n'est lue (TSK-663) ---
    // TSK-953 : comparaison avec un autre joueur (`CMSG_QUERY_INSPECT_ACHIEVEMENTS`, reponse dans
    // `comparaison`, evenement `INSPECT_ACHIEVEMENT_READY`).
    let st = state.clone();
    g.set("SetAchievementComparisonUnit", lua.create_function(move |_, unite: String| {
        let mut s = st.write();
        let Some(guid) = crate::api::unit::resolve_unit(&s, &unite).map(|u| u.guid) else { return Ok(false) };
        s.hauts_faits.inspection_demandee = Some(guid);
        Ok(true)
    })?)?;
    let st = state.clone();
    g.set("ClearAchievementComparisonUnit", lua.create_function(move |_, ()| {
        st.write().hauts_faits.comparaison = None;
        Ok(())
    })?)?;
    let st = state.clone();
    g.set("GetComparisonAchievementPoints", lua.create_function(move |_, ()| {
        let h = &st.read().hauts_faits;
        let Some((_, acquis, _)) = h.comparaison.as_ref() else { return Ok(0u32) };
        Ok(acquis.iter().filter_map(|(id, ..)| h.catalogue.iter().find(|c| c.id == *id)).map(|c| c.points).sum::<u32>())
    })?)?;
    let st = state.clone();
    g.set("GetNumComparisonCompletedAchievements", lua.create_function(move |_, ()| {
        Ok(st.read().hauts_faits.comparaison.as_ref().map_or(0, |(_, a, _)| a.len() as u32))
    })?)?;
    let st = state.clone();
    g.set("GetComparisonCategoryNumAchievements", lua.create_function(move |_, id: u32| {
        let s = st.read();
        let h = &s.hauts_faits;
        let v = visibles(h, id, s.player.race_id);
        let acquis = h.comparaison.as_ref().map_or(0, |(_, a, _)| v.iter().filter(|c| a.iter().any(|(i, ..)| *i == c.id)).count() as u32);
        Ok((v.len() as u32, acquis, v.len() as u32 - acquis))
    })?)?;
    let st = state.clone();
    g.set("GetAchievementComparisonInfo", lua.create_function(move |_, id: u32| {
        let h = &st.read().hauts_faits;
        let acquis = h.comparaison.as_ref().and_then(|(_, a, _)| a.iter().find(|(i, ..)| *i == id));
        Ok(match acquis {
            Some(&(_, annee, mois, jour)) => (true, mois, jour, annee.saturating_sub(2000)),
            None => (false, 0, 0, 0),
        })
    })?)?;
    let st = state.clone();
    g.set("GetComparisonStatistic", lua.create_function(move |_, id: u32| {
        let h = &st.read().hauts_faits;
        let Some((_, _, criteres)) = h.comparaison.as_ref() else { return Ok("--".to_string()) };
        Ok(criteres_de(h, id).first().and_then(|k| criteres.iter().find(|(c, _)| *c == k.id)).map_or("--".to_string(), |(_, v)| v.to_string()))
    })?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{CategorieHautFait, CritereHautFait};
    use crate::LuaEngine;

    fn haut_fait(id: u32, nom: &str, categorie: u32, precedent: u32, ordre: u32, points: u32) -> HautFaitCatalogue {
        HautFaitCatalogue { id, nom: nom.into(), categorie, precedent, ordre, points, faction: -1, ..Default::default() }
    }

    fn moteur() -> LuaEngine {
        let e = LuaEngine::new().unwrap();
        {
            let mut s = e.state.write();
            s.player.guid = 5;
            s.player.race_id = 1;
            s.hauts_faits = HautsFaitsLua {
                categories: vec![
                    CategorieHautFait { id: 92, parent: -1, nom: "General".into(), ordre: 1, ..Default::default() },
                    CategorieHautFait { id: 96, parent: 92, nom: "Quetes".into(), ordre: 2, ..Default::default() },
                    CategorieHautFait { id: 1, parent: -1, nom: "Statistiques".into(), ordre: 3, ..Default::default() },
                    CategorieHautFait { id: 130, parent: 1, nom: "Personnage".into(), ordre: 4, ..Default::default() },
                    CategorieHautFait { id: 15076, parent: -1, nom: "Guilde".into(), ordre: 5, ..Default::default() },
                    CategorieHautFait { id: 15088, parent: 15076, nom: "General".into(), ordre: 6, ..Default::default() },
                ],
                catalogue: vec![
                    haut_fait(6, "Niveau 10", 92, 0, 1, 10),
                    haut_fait(7, "Niveau 20", 92, 6, 2, 10),
                    haut_fait(8, "Niveau 30", 92, 7, 3, 10),
                    HautFaitCatalogue { id: 20, nom: "Horde seulement".into(), categorie: 92, faction: 0, ordre: 9, ..Default::default() },
                    HautFaitCatalogue { id: 30, nom: "Cache".into(), categorie: 92, drapeaux: DRAPEAU_CACHE, faction: -1, ..Default::default() },
                    HautFaitCatalogue { id: 40, nom: "Morts".into(), categorie: 130, drapeaux: DRAPEAU_STATISTIQUE, faction: -1, ..Default::default() },
                ],
                criteres_catalogue: vec![
                    CritereHautFait { id: 100, haut_fait: 6, genre: 5, requis: 10, nom: "Atteindre le niveau 10".into(), ordre: 1, ..Default::default() },
                    CritereHautFait { id: 400, haut_fait: 40, genre: 1, requis: 0, nom: "Morts".into(), ordre: 1, ..Default::default() },
                ],
                acquis: vec![(6, 2026, 3, 2), (7, 2026, 4, 5)],
                criteres: vec![(400, 12)],
                recu: true,
                ..Default::default()
            };
        }
        e
    }

    #[test]
    fn les_categories_se_separent_des_statistiques() {
        let e = moteur();
        let ids = |f: &str| -> Vec<u32> { e.lua.load(format!("local t = {f}() local r = {{}} for i, v in ipairs(t) do r[i] = v end return unpack(r)")).eval::<LuaMultiValue>().unwrap().into_iter().map(|v| v.as_u32().unwrap()).collect() };
        assert_eq!(ids("GetCategoryList"), vec![92, 96]);
        assert_eq!(ids("GetStatisticsCategoryList"), vec![130], "la racine des statistiques n'est pas listee");
        assert_eq!(ids("GetGuildCategoryList"), vec![15088], "TSK-1344 : la guilde a sa liste, sans sa racine");
        let (nom, parent): (String, i32) = e.lua.load("local a, b = GetCategoryInfo(96) return a, b").eval().unwrap();
        assert_eq!((nom.as_str(), parent), ("Quetes", 92));
        assert!(e.lua.load("return GetCategoryInfo(9999)").eval::<LuaMultiValue>().unwrap().is_empty());
    }

    #[test]
    fn une_chaine_n_affiche_qu_un_haut_fait_le_dernier_acquis_ou_le_premier_a_faire() {
        let e = moteur();
        // 6 et 7 acquis, 8 a faire : seul le 8 est montre ; le haut fait de Horde et le cache sont exclus.
        let (total, acquis, restant): (u32, u32, u32) = e.lua.load("return GetCategoryNumAchievements(92)").eval().unwrap();
        assert_eq!((total, acquis, restant), (1, 0, 1));
        let (id, nom): (u32, String) = e.lua.load("local a, b = GetAchievementInfo(92, 1) return a, b").eval().unwrap();
        assert_eq!((id, nom.as_str()), (8, "Niveau 30"));
        // Chaine finie : le dernier acquis reste affiche.
        e.state.write().hauts_faits.acquis.push((8, 2026, 5, 6));
        assert_eq!(e.lua.load("return GetCategoryNumAchievements(92)").eval::<(u32, u32, u32)>().unwrap(), (1, 1, 0));
        assert_eq!(e.lua.load("return (GetAchievementInfo(92, 1))").eval::<u32>().unwrap(), 8);
        e.state.write().hauts_faits.acquis.retain(|(i, ..)| *i != 6 && *i != 7 && *i != 8);
        assert_eq!(e.lua.load("return (GetAchievementInfo(92, 1))").eval::<u32>().unwrap(), 6, "rien d'acquis : le premier de la chaine");
        // La faction compte : un Orc voit le haut fait de Horde.
        e.state.write().player.race_id = 2;
        assert_eq!(e.lua.load("return GetCategoryNumAchievements(92)").eval::<u32>().unwrap(), 2);
    }

    #[test]
    fn la_fiche_par_identifiant_dit_si_le_haut_fait_est_acquis_et_quand() {
        let e = moteur();
        let (id, nom, pts, fait, mois, jour, annee): (u32, String, u32, bool, u32, u32, u32) =
            e.lua.load("local a,b,c,d,f,g,h = GetAchievementInfo(6) return a,b,c,d,f,g,h").eval().unwrap();
        assert_eq!((id, nom.as_str(), pts, fait, mois, jour, annee), (6, "Niveau 10", 10, true, 3, 2, 26));
        let (fait8, mois8): (bool, u32) = e.lua.load("local _,_,_,d,m = GetAchievementInfo(8) return d, m").eval().unwrap();
        assert!(!fait8 && mois8 == 0);
        assert!(e.lua.load("return GetAchievementInfo(9999)").eval::<LuaMultiValue>().unwrap().is_empty());
        // Total : 6, 7, 8 (le 20 est de Horde, le 30 cache, le 40 une statistique) ; acquis : 6 et 7.
        assert_eq!(e.lua.load("return GetNumCompletedAchievements()").eval::<(u32, u32)>().unwrap(), (3, 2));
        assert_eq!(e.lua.load("return GetTotalAchievementPoints()").eval::<u32>().unwrap(), 20);
        assert_eq!(e.lua.load("return (GetAchievementCategory(7))").eval::<u32>().unwrap(), 92);
    }

    #[test]
    fn precedent_et_suivant_suivent_la_chaine() {
        let e = moteur();
        assert_eq!(e.lua.load("return GetPreviousAchievement(7)").eval::<(u32, bool)>().unwrap(), (6, true));
        assert_eq!(e.lua.load("return GetNextAchievement(7)").eval::<(u32, bool)>().unwrap(), (8, false));
        assert!(e.lua.load("return GetPreviousAchievement(6)").eval::<LuaMultiValue>().unwrap().is_empty());
        assert!(e.lua.load("return GetNextAchievement(8)").eval::<LuaMultiValue>().unwrap().is_empty());
        assert_eq!(e.lua.load("local a = GetLatestCompletedAchievements() return a").eval::<u32>().unwrap(), 7, "le plus recent d'abord");
    }

    #[test]
    fn criteres_statistiques_et_lien() {
        let e = moteur();
        assert_eq!(e.lua.load("return GetAchievementNumCriteria(6), GetAchievementNumCriteria(8)").eval::<(u32, u32)>().unwrap(), (1, 0));
        let (texte, fait, requis, id): (String, bool, u32, u32) =
            e.lua.load("local a,_,c,_,e,_,_,_,_,j = GetAchievementCriteriaInfo(6, 1) return a, c, e, j").eval().unwrap();
        assert_eq!((texte.as_str(), fait, requis, id), ("Atteindre le niveau 10", true, 10, 100), "haut fait acquis : critere rempli");
        assert!(e.lua.load("return GetAchievementCriteriaInfo(6, 2)").eval::<LuaMultiValue>().unwrap().is_empty());
        assert_eq!(e.lua.load("return GetStatistic(40)").eval::<String>().unwrap(), "12");
        assert_eq!(e.lua.load("return GetStatistic(8)").eval::<String>().unwrap(), "--", "sans critere : pas de valeur inventee");
        let lien: String = e.lua.load("return GetAchievementLink(6)").eval().unwrap();
        assert_eq!(lien, "|cffffff00|Hachievement:6:0000000000000005:1:3:2:26:0:0:0:0|h[Niveau 10]|h|r");
        assert_eq!(e.lua.load("return GetAchievementLink(9999)").eval::<Option<String>>().unwrap(), None);
        let (id, nom): (u32, String) = e.lua.load("local a, b = GetAchievementInfoFromCriteria(100) return a, b").eval().unwrap();
        assert_eq!((id, nom.as_str()), (6, "Niveau 10"));
    }

    #[test]
    fn le_suivi_est_local_borne_et_sans_inconnu() {
        let e = moteur();
        e.lua.load("AddTrackedAchievement(6); AddTrackedAchievement(6); AddTrackedAchievement(9999); AddTrackedAchievement(7)").exec().unwrap();
        assert_eq!(e.lua.load("return GetNumTrackedAchievements(), IsTrackedAchievement(7), IsTrackedAchievement(8)").eval::<(u32, bool, bool)>().unwrap(), (2, true, false));
        assert_eq!(e.lua.load("return select('#', GetTrackedAchievements())").eval::<u32>().unwrap(), 2);
        e.lua.load("RemoveTrackedAchievement(6)").exec().unwrap();
        assert_eq!(e.state.read().hauts_faits.suivis, vec![7]);
        // La comparaison avec un autre joueur est honnetement absente.
        assert!(!e.lua.load("return SetAchievementComparisonUnit('target')").eval::<bool>().unwrap());
        assert_eq!(e.lua.load("return GetComparisonStatistic(40)").eval::<String>().unwrap(), "--");
    }
}
