//! TSK-980 -- scenarios de test ecrits en Lua. `Quest3D_Scenario(nom, fn)` enregistre une fonction
//! jouee dans une coroutine ; chaque geste (`Quest3D_Click`, `Quest3D_Key`, `Quest3D_Wait`...)
//! cede a l'hote une ligne au format du harnais `Etapes` (`clic:Nom`, `attendre:1`), l'hote la joue
//! puis reprend la coroutine. `Quest3D_Assert` leve une erreur, qui termine le scenario en echec.
//! `/scenario <nom>` lance, `/scenario list` enumere ; l'hote ecrit un rapport JSON.

use mlua::prelude::*;

pub fn register(lua: &Lua) -> LuaResult<()> {
    lua.load(r#"
        __QUEST3D_SCENARIOS__ = {}
        __QUEST3D_SCENARIOS_ORDRE__ = {}
        __QUEST3D_SCENARIO_COURANT__ = nil

        function Quest3D_Scenario(nom, fn)
            if type(nom) ~= "string" or type(fn) ~= "function" then error("Quest3D_Scenario(nom, fonction)", 2) end
            if not __QUEST3D_SCENARIOS__[nom] then table.insert(__QUEST3D_SCENARIOS_ORDRE__, nom) end
            __QUEST3D_SCENARIOS__[nom] = fn
        end

        local function geste(ligne)
            local co, principal = coroutine.running()
            if co == nil or principal then error("geste de scenario hors d'un scenario : " .. ligne, 3) end
            return coroutine.yield(ligne)
        end
        function Quest3D_Wait(secondes) geste("attendre:" .. tostring(secondes or 0.5)) end
        function Quest3D_Click(cadre, bouton)
            geste((bouton == "RightButton" and "clic-droit:" or "clic:") .. tostring(cadre))
        end
        function Quest3D_Key(touche) geste("touche:" .. tostring(touche)) end
        function Quest3D_Hold(touche, secondes) geste("maintenir:" .. tostring(touche) .. ":" .. tostring(secondes or 1)) end
        function Quest3D_Capture(nom) geste("capture:" .. tostring(nom)) end
        function Quest3D_Wheel(cadre, cran) geste("molette:" .. tostring(cadre) .. ":" .. tostring(cran or 1)) end
        function Quest3D_Drag(source, cible) geste("glisser-vers:" .. tostring(source) .. ":" .. tostring(cible)) end
        function Quest3D_Target(nom) geste("cible:" .. tostring(nom)) end
        function Quest3D_Probe(cadre) geste("sonde:" .. tostring(cadre)) end
        function Quest3D_Assert(condition, message)
            if not condition then error("assertion : " .. tostring(message or "condition fausse"), 2) end
        end
        function Quest3D_Done() geste("fin") end

        -- Pilotage par l'hote.
        function Quest3D_Scenario_List()
            local t = {}
            for i, n in ipairs(__QUEST3D_SCENARIOS_ORDRE__) do t[i] = n end
            return t
        end
        function Quest3D_Scenario_Start(nom)
            local fn = __QUEST3D_SCENARIOS__[nom]
            if not fn then return false, "scenario inconnu : " .. tostring(nom) end
            if __QUEST3D_SCENARIO_COURANT__ then return false, "un scenario est deja en cours" end
            __QUEST3D_SCENARIO_COURANT__ = { nom = nom, co = coroutine.create(fn), gestes = 0 }
            return true, nom
        end
        -- Rend "geste", ligne | "fini", nombre de gestes | "erreur", message | "repos".
        function Quest3D_Scenario_Step()
            local s = __QUEST3D_SCENARIO_COURANT__
            if not s then return "repos" end
            local ok, valeur = coroutine.resume(s.co)
            if not ok then
                __QUEST3D_SCENARIO_COURANT__ = nil
                return "erreur", tostring(valeur)
            end
            if coroutine.status(s.co) == "dead" or valeur == "fin" then
                __QUEST3D_SCENARIO_COURANT__ = nil
                return "fini", s.gestes
            end
            s.gestes = s.gestes + 1
            return "geste", tostring(valeur)
        end
        function Quest3D_Scenario_Abort()
            __QUEST3D_SCENARIO_COURANT__ = nil
        end

        SLASH_QUEST3DSCENARIO1 = "/scenario"
        SlashCmdList = SlashCmdList or {}
        SlashCmdList["QUEST3DSCENARIO"] = function(msg)
            msg = (msg or ""):gsub("^%s+", ""):gsub("%s+$", "")
            local say = function(t) if DEFAULT_CHAT_FRAME then DEFAULT_CHAT_FRAME:AddMessage("|cff33ccffScenario|r " .. t) end end
            if msg == "" or msg == "help" then say("/scenario <nom> | list | stop") return end
            if msg == "list" then
                local noms = Quest3D_Scenario_List()
                say(#noms == 0 and "aucun scenario enregistre" or table.concat(noms, ", "))
                return
            end
            if Quest3D_Command then Quest3D_Command("scenario", msg) end
        end
    "#).exec()
}

#[cfg(test)]
mod tests {
    /// TSK-980 : un scenario cede ses gestes un a un ; l'assertion fausse le termine en erreur.
    #[test]
    fn gestes_cedes_puis_fin_ou_erreur() {
        let engine = crate::LuaEngine::new().unwrap();
        engine.execute(r#"
            Quest3D_Scenario("sacs", function()
                Quest3D_Key("KeyB")
                Quest3D_Wait(0.5)
                Quest3D_Click("ContainerFrame1CloseButton", "RightButton")
                Quest3D_Assert(1 + 1 == 2, "arithmetique")
                Quest3D_Done()
            end)
            Quest3D_Scenario("casse", function()
                Quest3D_Wait(1)
                Quest3D_Assert(false, "la case n'a pas change")
            end)
        "#).unwrap();
        let noms: Vec<String> = engine.eval("Quest3D_Scenario_List()").unwrap();
        assert_eq!(noms, vec!["sacs".to_string(), "casse".to_string()]);
        let (ok, _): (bool, String) = engine.eval(r#"(function() return Quest3D_Scenario_Start("sacs") end)()"#).unwrap();
        assert!(ok);
        let pas = |e: &crate::LuaEngine| -> (String, Option<String>) { e.eval("(function() local a, b = Quest3D_Scenario_Step() return a, b and tostring(b) or nil end)()").unwrap() };
        assert_eq!(pas(&engine), ("geste".into(), Some("touche:KeyB".into())));
        assert_eq!(pas(&engine), ("geste".into(), Some("attendre:0.5".into())));
        assert_eq!(pas(&engine), ("geste".into(), Some("clic-droit:ContainerFrame1CloseButton".into())));
        assert_eq!(pas(&engine), ("fini".into(), Some("3".into())));
        assert_eq!(pas(&engine), ("repos".into(), None));
        let (ok, raison): (bool, String) = engine.eval(r#"(function() return Quest3D_Scenario_Start("inconnu") end)()"#).unwrap();
        assert!(!ok && raison.contains("inconnu"));
        engine.execute(r#"Quest3D_Scenario_Start("casse")"#).unwrap();
        assert_eq!(pas(&engine).0, "geste");
        let (etat, message) = pas(&engine);
        assert_eq!(etat, "erreur");
        assert!(message.unwrap().contains("la case n'a pas change"));
        // Un geste hors scenario est une erreur claire.
        assert!(engine.execute("Quest3D_Wait(1)").is_err());
    }
}
