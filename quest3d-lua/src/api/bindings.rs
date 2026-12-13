//! API C des raccourcis clavier (TSK-694).
//!
//! Les commandes viennent de `Interface/FrameXML/Bindings.xml` du client,
//! converti en `Bindings.xml.lua` (`__QUEST3D_BINDINGS__`, dans l'ordre du
//! fichier). Les touches vivent dans `LuaGameState::touches` ; l'hote fournit
//! les touches d'usine, charge et persiste les jeux enregistres, et appelle
//! `RunBinding` quand une touche est frappee.

#[allow(unused_imports)] // TSK-1202 : parfois seulement dans les tests du fichier.
use quest3d_plateforme::CheminExt as _;
use std::collections::BTreeMap;
use std::sync::Arc;

use mlua::prelude::*;
use parking_lot::RwLock;

use crate::state::LuaGameState;

/// `ACCOUNT_BINDINGS` et `CHARACTER_BINDINGS` du FrameXML ; `DEFAULT_BINDINGS` vaut 0.
const JEU_COMPTE: u8 = 1;
const JEU_PERSONNAGE: u8 = 2;

/// Plateforme dont le client montrerait les commandes `platform="..."`.
const PLATEFORME: &str = if cfg!(target_os = "macos") { "MAC" } else { "WIN" };

/// Lignes du menu des touches : chaque en-tete (`HEADER_<nom>`) precede la
/// premiere commande qui le porte ; commandes de debogage et d'une autre
/// plateforme ecartees, comme dans le client.
pub fn lignes(lua: &Lua) -> LuaResult<Vec<String>> {
    let mut out = Vec::new();
    let Some(table) = lua.globals().get::<Option<LuaTable>>("__QUEST3D_BINDINGS__")? else {
        return Ok(out);
    };
    for entree in table.sequence_values::<LuaTable>() {
        let entree = entree?;
        if entree.get::<Option<bool>>("debug")?.unwrap_or(false) {
            continue;
        }
        if let Some(p) = entree.get::<Option<String>>("platform")? {
            if !p.eq_ignore_ascii_case(PLATEFORME) {
                continue;
            }
        }
        if let Some(h) = entree.get::<Option<String>>("header")? {
            out.push(format!("HEADER_{h}"));
        }
        out.push(entree.get::<String>("name")?);
    }
    Ok(out)
}

/// Touches liees a une commande, dans l'ordre du jeu courant.
fn touches_de(touches: &BTreeMap<String, String>, commande: &str) -> Vec<String> {
    touches.iter().filter(|(_, c)| c.as_str() == commande).map(|(t, _)| t.clone()).collect()
}

/// Appelle le corps d'une commande de `Bindings.xml` avec `keystate`.
pub fn executer(lua: &Lua, commande: &str, keystate: &str) -> LuaResult<bool> {
    let Some(table) = lua.globals().get::<Option<LuaTable>>("__QUEST3D_BINDINGS__")? else {
        return Ok(false);
    };
    for entree in table.sequence_values::<LuaTable>() {
        let entree = entree?;
        if entree.get::<String>("name")? != commande {
            continue;
        }
        let run_on_up = entree.get::<Option<bool>>("runOnUp")?.unwrap_or(false);
        if keystate == "up" && !run_on_up {
            return Ok(true);
        }
        let f: LuaFunction = entree.get("func")?;
        f.call::<()>(keystate)?;
        return Ok(true);
    }
    Ok(false)
}

pub fn register(lua: &Lua, state: Arc<RwLock<LuaGameState>>) -> LuaResult<()> {
    let g = lua.globals();

    g.set("GetNumBindings", lua.create_function(|lua, _: LuaMultiValue| Ok(lignes(lua)?.len()))?)?;

    // GetBinding(i) -> commande, touche1, touche2
    let st = state.clone();
    g.set("GetBinding", lua.create_function(move |lua, (i, _mode): (usize, LuaValue)| {
        let lignes = lignes(lua)?;
        let Some(commande) = i.checked_sub(1).and_then(|i| lignes.get(i)).cloned() else {
            return Ok((None, None, None));
        };
        let t = touches_de(&st.read().touches, &commande);
        Ok((Some(commande), t.first().cloned(), t.get(1).cloned()))
    })?)?;

    // GetBindingKey(commande) -> touche1, touche2
    let st = state.clone();
    g.set("GetBindingKey", lua.create_function(move |_, (commande, _mode): (Option<String>, LuaValue)| {
        let t = commande.map(|c| touches_de(&st.read().touches, &c)).unwrap_or_default();
        Ok((t.first().cloned(), t.get(1).cloned()))
    })?)?;

    // GetBindingAction(touche) / GetBindingFromClick(touche) -> commande ou ""
    // `GetBindingFromClick` du client (UIParent.lua) passe par `GetBindingByKey`.
    for nom in ["GetBindingAction", "GetBindingFromClick", "GetBindingByKey"] {
        let st = state.clone();
        g.set(nom, lua.create_function(move |_, (touche, _mode): (Option<String>, LuaValue)| {
            Ok(touche.and_then(|t| st.read().touches.get(&t).cloned()).unwrap_or_default())
        })?)?;
    }

    // SetBinding(touche, commande) : commande absente = touche liberee.
    let st = state.clone();
    g.set("SetBinding", lua.create_function(move |_, (touche, commande, _mode): (Option<String>, Option<String>, LuaValue)| {
        let Some(touche) = touche.filter(|t| !t.is_empty()) else { return Ok(None::<u32>) };
        let mut s = st.write();
        match commande.filter(|c| !c.is_empty()) {
            Some(c) => s.touches.insert(touche, c),
            None => s.touches.remove(&touche),
        };
        Ok(Some(1))
    })?)?;

    // SetBindingClick(touche, bouton, clic) : commande `CLICK bouton:clic`.
    let st = state.clone();
    g.set("SetBindingClick", lua.create_function(move |_, (touche, bouton, clic): (String, String, Option<String>)| {
        let clic = clic.unwrap_or_else(|| "LeftButton".into());
        st.write().touches.insert(touche, format!("CLICK {bouton}:{clic}"));
        Ok(1)
    })?)?;

    let st = state.clone();
    g.set("GetCurrentBindingSet", lua.create_function(move |_, ()| {
        Ok(if st.read().jeu_de_touches == JEU_PERSONNAGE { JEU_PERSONNAGE } else { JEU_COMPTE })
    })?)?;

    // SaveBindings(jeu) : l'hote persiste le jeu courant sous `jeu`.
    let st = state.clone();
    g.set("SaveBindings", lua.create_function(move |_, jeu: Option<u8>| {
        let jeu = if jeu == Some(JEU_PERSONNAGE) { JEU_PERSONNAGE } else { JEU_COMPTE };
        let mut s = st.write();
        s.jeu_de_touches = jeu;
        let touches = s.touches.clone();
        s.touches_enregistrees.insert(jeu, touches);
        s.touches_a_sauver = Some(jeu);
        Ok(())
    })?)?;

    // LoadBindings(jeu) : 0 = usine, sinon le jeu enregistre (usine s'il n'y en a pas).
    let st = state.clone();
    g.set("LoadBindings", lua.create_function(move |_, jeu: Option<u8>| {
        {
            let mut s = st.write();
            let jeu = jeu.unwrap_or(0);
            s.touches = s
                .touches_enregistrees
                .get(&jeu)
                .filter(|_| jeu != 0)
                .cloned()
                .unwrap_or_else(|| s.touches_par_defaut.clone());
            if jeu != 0 {
                s.jeu_de_touches = jeu;
            }
        }
        Ok(())
    })?)?;

    // Quest3D_Action(action, keystate) : passe une frappe au moteur. Corps des
    // commandes QUEST3D_* et des commandes du client dont le moteur garde
    // l'effet (deplacement, barre d'action...).
    let st = state.clone();
    g.set("Quest3D_Action", lua.create_function(move |_, (action, keystate): (String, Option<String>)| {
        st.write().actions_demandees.push((action, keystate.as_deref() != Some("up")));
        Ok(())
    })?)?;

    // TakeScreenshot() (3.3.5, corps de la commande SCREENSHOT) et son nom
    // plus recent Screenshot() : l'hote capture l'ecran et tire
    // SCREENSHOT_SUCCEEDED, que WorldFrame affiche.
    for nom in ["TakeScreenshot", "Screenshot"] {
        let st = state.clone();
        g.set(nom, lua.create_function(move |_, ()| {
            st.write().capture_demandee = true;
            Ok(())
        })?)?;
    }

    // RunBinding(commande, "down"|"up")
    g.set("RunBinding", lua.create_function(|lua, (commande, keystate): (String, Option<String>)| {
        executer(lua, &commande, keystate.as_deref().unwrap_or("down"))
    })?)?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::LuaEngine;

    fn moteur() -> LuaEngine {
        let engine = LuaEngine::new().unwrap();
        engine
            .execute(
                r#"
            __QUEST3D_BINDINGS__ = {
                { name = "MOVEFORWARD", header = "MOVEMENT", runOnUp = true,
                  func = function(keystate) avance = (avance or "") .. keystate end },
                { name = "TOGGLEBACKPACK", header = "INTERFACE",
                  func = function(keystate) sacs = (sacs or 0) + 1 end },
                { name = "TOGGLESTATS", debug = true, hidden = true, func = function() end },
            }
        "#,
            )
            .unwrap();
        engine
    }

    /// C01/C02 : lignes du menu (en-tetes, debogage ecarte), affectation,
    /// lecture dans les deux sens, execution avec `keystate`.
    #[test]
    fn les_commandes_se_lient_et_s_executent() {
        let engine = moteur();
        let r = engine
            .lua
            .load(
                r#"
            local t = { GetNumBindings() }
            for i = 1, GetNumBindings() do t[#t + 1] = (GetBinding(i)) end
            SetBinding("B", "TOGGLEBACKPACK")
            SetBinding("F9", "TOGGLEBACKPACK")
            local k1, k2 = GetBindingKey("TOGGLEBACKPACK")
            t[#t + 1] = k1 .. "/" .. k2 .. "/" .. GetBindingAction("B")
            t[#t + 1] = GetBindingByKey("F9")
            RunBinding("TOGGLEBACKPACK") RunBinding("TOGGLEBACKPACK", "up")
            RunBinding("MOVEFORWARD", "down") RunBinding("MOVEFORWARD", "up")
            t[#t + 1] = sacs .. " " .. avance
            SetBinding("F9", nil)
            t[#t + 1] = tostring((GetBindingKey("TOGGLEBACKPACK"))) .. "/" .. tostring(select(2, GetBindingKey("TOGGLEBACKPACK")))
            return table.concat(t, ",")
        "#,
            )
            .eval::<String>()
            .unwrap();
        assert_eq!(
            r,
            "4,HEADER_MOVEMENT,MOVEFORWARD,HEADER_INTERFACE,TOGGLEBACKPACK,B/F9/TOGGLEBACKPACK,TOGGLEBACKPACK,1 downup,B/nil"
        );
    }

    /// C02 : jeu enregistre, retour aux touches d'usine, demande de sauvegarde.
    #[test]
    fn sauver_et_recharger_un_jeu_de_touches() {
        let engine = moteur();
        engine.state.write().touches_par_defaut.insert("B".into(), "TOGGLEBACKPACK".into());
        let r = engine
            .lua
            .load(
                r#"
            LoadBindings(0)
            local usine = GetBindingAction("B")
            SetBinding("F9", "TOGGLEBACKPACK") SetBinding("B", nil)
            SaveBindings(2)
            LoadBindings(0)
            local apres_usine = GetBindingAction("F9") .. "|" .. GetBindingAction("B")
            LoadBindings(2)
            return usine .. "," .. apres_usine .. "," .. GetBindingAction("F9") .. "," .. GetCurrentBindingSet()
        "#,
            )
            .eval::<String>()
            .unwrap();
        assert_eq!(r, "TOGGLEBACKPACK,|TOGGLEBACKPACK,TOGGLEBACKPACK,2");
        assert_eq!(engine.state.read().touches_a_sauver, Some(2));
    }

    /// S01 : le `Bindings.xml` du client converti. Chaque en-tete a son
    /// libelle dans `GlobalStrings.lua`, la commande du sac est la.
    #[test]
    fn le_bindings_xml_du_client_se_charge() {
        let base = concat!(env!("CARGO_MANIFEST_DIR"), "/../assets/ui/compiled_lua/wotlk-stock/Interface/FrameXML/");
        if !std::path::Path::new(&format!("{base}Bindings.xml.lua")).exists() {
            eprintln!("pack FrameXML compile absent : test ignore");
            return;
        }
        let engine = LuaEngine::new().unwrap();
        for f in ["GlobalStrings.lua", "Bindings.xml.lua"] {
            let code = quest3d_plateforme::fs::read_to_string(format!("{base}{f}")).unwrap();
            engine.lua.load(&code).set_name(f).exec().unwrap();
        }
        let lignes = super::lignes(&engine.lua).unwrap();
        let entetes: Vec<&String> = lignes.iter().filter(|l| l.starts_with("HEADER_")).collect();
        // Deux en-tetes ne portent que des commandes `platform="mac"`.
        assert_eq!(entetes.len(), if cfg!(target_os = "macos") { 19 } else { 17 }, "{entetes:?}");
        // `HEADER_BLANK2`..`6` sont des lignes d'espacement : sans libelle,
        // comme dans le client (`SetText(nil)`).
        for h in entetes.iter().filter(|h| !h.starts_with("HEADER_BLANK")) {
            let libelle: Option<String> = engine.lua.globals().get(format!("BINDING_{h}")).unwrap();
            assert!(libelle.is_some(), "BINDING_{h} absent de GlobalStrings");
        }
        assert!(lignes.iter().any(|l| l == "TOGGLEBACKPACK"));
        assert!(!lignes.iter().any(|l| l == "TOGGLESTATS"), "debogage ecarte");
        assert!(lignes.len() > 240, "{} lignes", lignes.len());
    }
}
