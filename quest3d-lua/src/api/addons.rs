//! TSK-930 -- API des AddOns (`GetNumAddOns`, `GetAddOnInfo`, `LoadAddOn`, `IsAddOnLoaded`,
//! `GetAddOnMetadata`, `IsAddOnLoadOnDemand`, `GetAddOnDependencies`, `EnableAddOn`,
//! `DisableAddOn`, `GetAddOnEnableState`), branchee sur le catalogue partage du moteur.
//!
//! `LoadAddOn` planifie sous verrou, execute les fichiers hors verrou (un fichier peut
//! appeler `IsAddOnLoaded`), puis diffuse `ADDON_LOADED` a chaque addon charge.

use std::sync::Arc;

use mlua::prelude::*;
use parking_lot::RwLock;

use crate::addon_loader::AddonLoader;
use crate::engine::diffuser_un_evenement;
use crate::events::EventDispatcher;

/// Index Lua (1-based) ou nom d'un addon.
fn resoudre(loader: &AddonLoader, cle: &LuaValue) -> Option<String> {
    match cle {
        LuaValue::Integer(i) => loader.load_order.get((*i - 1).max(0) as usize).cloned(),
        LuaValue::Number(n) => loader.load_order.get((*n as i64 - 1).max(0) as usize).cloned(),
        LuaValue::String(s) => {
            let nom = s.to_str().ok()?.to_string();
            loader.addons.keys().find(|k| k.eq_ignore_ascii_case(&nom)).cloned()
        }
        _ => None,
    }
}

/// Charge `nom` et ses dependances dans `lua`, diffuse `ADDON_LOADED` pour chacun ; rend
/// `(true, nil)` ou `(false, raison)` comme le client.
pub fn charger_un_addon(
    lua: &Lua,
    loader: &Arc<RwLock<AddonLoader>>,
    dispatcher: &Arc<RwLock<EventDispatcher>>,
    nom: &str,
) -> (bool, Option<String>) {
    // TSK-1419 : fichiers de l'addon et `ADDON_LOADED` dans le budget d'un chargement.
    let _entree = crate::budget::Entree::ouvrir(lua, crate::budget::GenreEntree::Chargement);
    let plan = match loader.write().plan_de_chargement(nom) {
        Ok(p) => p,
        Err(raison) => return (false, Some(raison)),
    };
    if plan.is_empty() {
        return (true, None);
    }
    for etape in plan {
        let info = match loader.read().addons.get(&etape).cloned() {
            Some(i) => i,
            None => return (false, Some("MISSING".to_string())),
        };
        match crate::addon_loader::executer_les_fichiers(lua, &info) {
            Ok(avertissements) => {
                let mut l = loader.write();
                for a in avertissements {
                    log::warn!("[addons] {etape} : {a}");
                    l.avertissements.push(format!("{etape} : {a}"));
                }
                l.marquer_charge(&etape, true);
                drop(l);
                let arg = match lua.create_string(&etape) {
                    Ok(s) => LuaValue::String(s),
                    Err(_) => LuaValue::Nil,
                };
                if let Err(e) = diffuser_un_evenement(lua, dispatcher, "ADDON_LOADED", LuaMultiValue::from_vec(vec![arg])) {
                    // Comme le client : l'erreur d'un `OnEvent` va au gestionnaire d'erreur
                    // (`seterrorhandler`), l'addon reste charge.
                    let texte = crate::engine::texte_d_erreur(&e);
                    log::warn!("[addons] ADDON_LOADED {etape} : {texte}");
                    crate::api::system::remettre_au_gestionnaire_d_erreur(lua, &format!("ADDON_LOADED {etape} : {texte}"));
                }
            }
            Err(e) => {
                log::error!("[addons] {etape} : {e}");
                loader.write().marquer_charge(&etape, false);
                return (false, Some(e.to_string()));
            }
        }
    }
    (true, None)
}

/// TSK-964 : recharge `nom` seul (sans toucher aux autres addons) : SavedVariables ecrites dans
/// `sauvegardes` s'il est donne, cadres globaux dont le nom commence par celui de l'addon caches et
/// desabonnes de tout evenement, fichiers reexecutes (`ADDON_LOADED` diffuse comme au premier
/// chargement), puis `PLAYER_LOGIN` et `PLAYER_ENTERING_WORLD` rejoues a ses seuls cadres. Rend le
/// nom exact et le nombre de cadres remis a zero.
pub fn recharger_un_addon(
    lua: &Lua,
    loader: &Arc<RwLock<AddonLoader>>,
    dispatcher: &Arc<RwLock<EventDispatcher>>,
    nom: &str,
    sauvegardes: Option<&std::path::Path>,
) -> Result<(String, usize), String> {
    let (nom, charge) = {
        let l = loader.read();
        let exact = l.addons.keys().find(|k| k.eq_ignore_ascii_case(nom)).cloned().ok_or_else(|| format!("addon inconnu : {nom}"))?;
        let charge = l.addons.get(&exact).is_some_and(|i| i.is_loaded);
        (exact, charge)
    };
    if !charge {
        let (ok, raison) = charger_un_addon(lua, loader, dispatcher, &nom);
        return if ok { Ok((nom, 0)) } else { Err(raison.unwrap_or_default()) };
    }
    if let Some(dir) = sauvegardes {
        if let Err(e) = loader.read().save_saved_variables(lua, &nom, dir) {
            log::warn!("[addons] {nom} : SavedVariables non ecrites avant rechargement : {e}");
        }
    }
    // Les cadres de l'addon : globales dont le nom commence par le sien (convention du client).
    let prefixe = nom.to_lowercase();
    let mut remis = 0usize;
    let globals = lua.globals();
    let mut noms = Vec::new();
    for paire in globals.pairs::<LuaValue, LuaValue>() {
        let Ok((LuaValue::String(k), LuaValue::Table(t))) = paire else { continue };
        let Ok(k) = k.to_str() else { continue };
        if k.to_lowercase().starts_with(&prefixe) && t.contains_key("__scripts").unwrap_or(false) {
            noms.push((k.to_string(), t));
        }
    }
    for (k, t) in noms {
        if let Ok(hide) = t.get::<LuaFunction>("Hide") {
            let _ = hide.call::<()>(t.clone());
        }
        if let Ok(f) = t.get::<LuaFunction>("UnregisterAllEvents") {
            let _ = f.call::<()>(t.clone());
        }
        dispatcher.write().unregister_all_events(&k);
        remis += 1;
    }
    loader.write().marquer_charge(&nom, false);
    let (ok, raison) = charger_un_addon(lua, loader, dispatcher, &nom);
    if !ok {
        return Err(raison.unwrap_or_default());
    }
    // Les evenements de session, a ses cadres seulement.
    for evenement in ["PLAYER_LOGIN", "PLAYER_ENTERING_WORLD"] {
        let cadres: Vec<String> = dispatcher.read().get_subscribers(evenement).into_iter().filter(|c| c.to_lowercase().starts_with(&prefixe)).collect();
        for c in cadres {
            let Some(cadre) = crate::api::frame::cadre_par_nom(lua, &c) else { continue };
            let Ok(scripts) = cadre.get::<LuaTable>("__scripts") else { continue };
            let Ok(on_event) = scripts.get::<LuaFunction>("OnEvent") else { continue };
            let args = LuaMultiValue::from_vec(vec![]);
            crate::engine::poser_les_globales_de_gestionnaire(lua, &cadre, Some(evenement), &args);
            if let Err(e) = on_event.call::<()>((cadre.clone(), evenement)) {
                let texte = crate::engine::texte_d_erreur(&e);
                log::warn!("[addons] {evenement} sur {c} apres rechargement : {texte}");
                crate::api::system::remettre_au_gestionnaire_d_erreur(lua, &format!("{evenement} ({c}) : {texte}"));
            }
        }
    }
    Ok((nom, remis))
}

pub fn register(lua: &Lua, loader: Arc<RwLock<AddonLoader>>, dispatcher: Arc<RwLock<EventDispatcher>>) -> LuaResult<()> {
    let globals = lua.globals();

    // TSK-964 : `ReloadAddOn(nom)` -> ok, message ; `/reloadaddon <nom>` (`/rla`) et, une fois le
    // FrameXML charge, `/reload <nom>` (l'hote enveloppe `SlashCmdList.RELOAD`). Le dossier des
    // SavedVariables vient de la globale `__QUEST3D_SAVED_VARIABLES_DIR__` posee par l'hote.
    let (l, d) = (loader.clone(), dispatcher.clone());
    globals.set("ReloadAddOn", lua.create_function(move |lua, nom: String| {
        let dir: Option<String> = lua.globals().get("__QUEST3D_SAVED_VARIABLES_DIR__").ok();
        match recharger_un_addon(lua, &l, &d, &nom, dir.as_deref().map(std::path::Path::new)) {
            Ok((exact, remis)) => Ok((true, format!("{exact} recharge ({remis} cadre(s) remis a zero)"))),
            Err(e) => Ok((false, e)),
        }
    })?)?;
    lua.load(r#"
        SLASH_QUEST3DRELOADADDON1 = "/reloadaddon"
        SLASH_QUEST3DRELOADADDON2 = "/rla"
        SlashCmdList = SlashCmdList or {}
        SlashCmdList["QUEST3DRELOADADDON"] = function(msg)
            msg = (msg or ""):gsub("^%s+", ""):gsub("%s+$", "")
            local say = function(t) if DEFAULT_CHAT_FRAME then DEFAULT_CHAT_FRAME:AddMessage("|cff33ccffAddons|r " .. t) end end
            if msg == "" then say("/reloadaddon <nom> (ou /reload <nom>) recharge un seul addon") return end
            local ok, texte = ReloadAddOn(msg)
            say(texte)
        end
        -- Enveloppe /reload : avec un argument, un seul addon ; sans, le comportement d'origine.
        function Quest3D_EnvelopperReload()
            local ancien = SlashCmdList["RELOAD"]
            if ancien == nil or SlashCmdList.__QUEST3D_RELOAD_ENVELOPPE then return end
            SlashCmdList.__QUEST3D_RELOAD_ENVELOPPE = true
            SlashCmdList["RELOAD"] = function(msg)
                msg = (msg or ""):gsub("^%s+", ""):gsub("%s+$", "")
                if msg ~= "" then SlashCmdList["QUEST3DRELOADADDON"](msg) else ancien(msg) end
            end
        end
    "#).exec()?;

    let l = loader.clone();
    globals.set("GetNumAddOns", lua.create_function(move |_, ()| Ok(l.read().load_order.len()))?)?;

    let l = loader.clone();
    globals.set(
        "GetAddOnInfo",
        lua.create_function(move |lua, cle: LuaValue| {
            let loader = l.read();
            // Un addon inconnu rend des nil, comme le client pour un nom absent du dossier.
            let Some(nom) = resoudre(&loader, &cle) else {
                return Ok((None, None, None, false, false, None, None));
            };
            let info = &loader.addons[&nom];
            let chargeable = info.is_enabled && info.dependencies.iter().all(|d| loader.addons.contains_key(d));
            let raison = if !info.is_enabled {
                Some("DISABLED")
            } else if !chargeable {
                Some("MISSING_DEPENDENCY")
            } else {
                None
            };
            Ok((
                Some(lua.create_string(&info.name)?),
                Some(lua.create_string(&info.title)?),
                Some(lua.create_string(&info.notes)?),
                info.is_enabled,
                chargeable,
                raison.map(|r| lua.create_string(r)).transpose()?,
                Some(lua.create_string("INSECURE")?),
            ))
        })?,
    )?;

    let l = loader.clone();
    globals.set(
        "GetAddOnMetadata",
        lua.create_function(move |_, (cle, champ): (LuaValue, String)| {
            let loader = l.read();
            let Some(nom) = resoudre(&loader, &cle) else { return Ok(None) };
            let info = &loader.addons[&nom];
            let champ = champ.to_lowercase();
            Ok(match champ.as_str() {
                "title" => Some(info.title.clone()),
                "notes" => Some(info.notes.clone()),
                "version" => Some(info.version.clone()),
                "author" => Some(info.author.clone()),
                _ => info.metadata.get(&champ).cloned(),
            })
        })?,
    )?;

    let l = loader.clone();
    globals.set(
        "IsAddOnLoaded",
        lua.create_function(move |lua, cle: LuaValue| {
            let loader = l.read();
            let mut charge = resoudre(&loader, &cle).map(|n| loader.addons[&n].is_loaded).unwrap_or(false);
            // Les modules `Blizzard_*` montes d'avance par l'hote (TSK-645) ne sont pas dans le catalogue.
            if !charge {
                if let (LuaValue::String(s), Ok(montes)) = (&cle, lua.globals().get::<LuaTable>("Quest3D_MODULES_MONTES")) {
                    charge = montes.get::<Option<bool>>(s.to_str()?.to_string()).ok().flatten().unwrap_or(false);
                }
            }
            Ok((charge, charge))
        })?,
    )?;

    let l = loader.clone();
    globals.set(
        "IsAddOnLoadOnDemand",
        lua.create_function(move |_, cle: LuaValue| {
            let loader = l.read();
            Ok(resoudre(&loader, &cle).map(|n| loader.addons[&n].load_on_demand).unwrap_or(false))
        })?,
    )?;

    let l = loader.clone();
    globals.set(
        "GetAddOnDependencies",
        lua.create_function(move |lua, cle: LuaValue| {
            let loader = l.read();
            let deps = resoudre(&loader, &cle).map(|n| loader.addons[&n].dependencies.clone()).unwrap_or_default();
            let mut sortie = Vec::with_capacity(deps.len());
            for d in deps {
                sortie.push(LuaValue::String(lua.create_string(&d)?));
            }
            Ok(LuaMultiValue::from_vec(sortie))
        })?,
    )?;

    let l = loader.clone();
    let d = dispatcher.clone();
    globals.set(
        "LoadAddOn",
        lua.create_function(move |lua, cle: LuaValue| {
            let nom = resoudre(&l.read(), &cle);
            let Some(nom) = nom else { return Ok((false, Some("MISSING".to_string()))) };
            Ok(charger_un_addon(lua, &l, &d, &nom))
        })?,
    )?;

    for (fonction, actif) in [("EnableAddOn", true), ("DisableAddOn", false)] {
        let l = loader.clone();
        globals.set(
            fonction,
            lua.create_function(move |_, (cle, _personnage): (LuaValue, Option<LuaValue>)| {
                let mut loader = l.write();
                if let Some(nom) = resoudre(&loader, &cle) {
                    if let Some(info) = loader.addons.get_mut(&nom) {
                        info.is_enabled = actif;
                    }
                }
                Ok(())
            })?,
        )?;
    }
    let l = loader.clone();
    globals.set(
        "GetAddOnEnableState",
        lua.create_function(move |_, (_personnage, cle): (Option<LuaValue>, LuaValue)| {
            let loader = l.read();
            Ok(resoudre(&loader, &cle).map(|n| if loader.addons[&n].is_enabled { 2 } else { 0 }).unwrap_or(0))
        })?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests_tsk964 {
    /// TSK-964 : un addon recharge voit son fichier modifie pris en compte, son cadre reabonne,
    /// `ADDON_LOADED` et `PLAYER_LOGIN` rejoues, les autres addons intacts.
    #[test]
    fn rechargement_d_un_seul_addon() {
        let dossier = quest3d_plateforme::env::temp_dir().join(format!("quest3d_rla_{}", std::process::id()));
        let _ = quest3d_plateforme::fs::remove_dir_all(&dossier);
        for (nom, corps) in [("Alpha", "ALPHA_VERSION = 1"), ("Beta", "BETA_CHARGE = (BETA_CHARGE or 0) + 1")] {
            quest3d_plateforme::fs::create_dir_all(dossier.join(nom)).unwrap();
            quest3d_plateforme::fs::write(dossier.join(nom).join(format!("{nom}.toc")), format!("## Title: {nom}\n## SavedVariables: {}_SV\n{nom}.lua\n", nom.to_uppercase())).unwrap();
            let script = format!(r#"
                {corps}
                {nom}Frame = {nom}Frame or CreateFrame("Frame", "{nom}Frame")
                {nom}Frame.journal = {{}}
                {nom}Frame:RegisterEvent("ADDON_LOADED")
                {nom}Frame:RegisterEvent("PLAYER_LOGIN")
                {nom}Frame:SetScript("OnEvent", function(self, event, arg1) table.insert(self.journal, event .. ":" .. tostring(arg1)) end)
            "#);
            quest3d_plateforme::fs::write(dossier.join(nom).join(format!("{nom}.lua")), script).unwrap();
        }
        let sauvegardes = dossier.join("SavedVariables");
        let engine = crate::LuaEngine::new().unwrap();
        let charges = engine.charger_les_addons_tiers(&dossier, &sauvegardes);
        assert_eq!(charges.len(), 2, "{charges:?}");
        engine.execute("ALPHA_SV = { x = 7 }").unwrap();
        engine.lua.globals().set("__QUEST3D_SAVED_VARIABLES_DIR__", sauvegardes.to_string_lossy().to_string()).unwrap();
        // Le fichier change, puis rechargement.
        quest3d_plateforme::fs::write(dossier.join("Alpha/Alpha.lua"), quest3d_plateforme::fs::read_to_string(dossier.join("Alpha/Alpha.lua")).unwrap().replace("ALPHA_VERSION = 1", "ALPHA_VERSION = 2")).unwrap();
        let (ok, texte): (bool, String) = engine.eval(r#"(function() return ReloadAddOn("alpha") end)()"#).unwrap();
        assert!(ok, "{texte}");
        assert!(texte.starts_with("Alpha recharge (1 cadre"), "{texte}");
        assert_eq!(engine.eval::<i64>("ALPHA_VERSION").unwrap(), 2);
        let journal: Vec<String> = engine.eval("AlphaFrame.journal").unwrap();
        assert_eq!(journal, vec!["ADDON_LOADED:Alpha".to_string(), "PLAYER_LOGIN:nil".to_string()], "{journal:?}");
        // Beta n'a pas ete reexecute ; ses cadres n'ont pas recu PLAYER_LOGIN.
        assert_eq!(engine.eval::<i64>("BETA_CHARGE").unwrap(), 1);
        let beta: Vec<String> = engine.eval("BetaFrame.journal").unwrap();
        assert_eq!(beta, vec!["ADDON_LOADED:Beta".to_string(), "ADDON_LOADED:Alpha".to_string()], "{beta:?}");
        // SavedVariables ecrites avant le rechargement.
        let sv = quest3d_plateforme::fs::read_to_string(sauvegardes.join("Alpha.json")).unwrap();
        assert!(sv.contains("\"x\""), "{sv}");
        let (ok, texte): (bool, String) = engine.eval(r#"(function() return ReloadAddOn("Inconnu") end)()"#).unwrap();
        assert!(!ok && texte.contains("inconnu"));
        let _ = quest3d_plateforme::fs::remove_dir_all(&dossier);
    }
}
