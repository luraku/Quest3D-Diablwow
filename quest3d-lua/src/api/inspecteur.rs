//! TSK-963 -- inspecteur de cadres en jeu. `/finspect <nom>` (ou `mouse`, `parent`, `tree <nom>`,
//! `off`) ouvre un panneau avec le type, la visibilite, la strate et le niveau, la boite, l'echelle,
//! l'alpha, le parent, les enfants, les ancrages, les gestionnaires de script avec leur source
//! (`debug.getinfo`) et les evenements inscrits ; le cadre inspecte est surligne. `/fevents <nom>`
//! journalise dans le chat les evenements qu'il recoit, avec leurs arguments (`off` pour arreter).
//! Tout est en Lua sur l'API de cadre existante ; seul `Quest3D_FrameEvents` vient de l'hote.

use std::sync::Arc;

use mlua::prelude::*;
use parking_lot::RwLock;

use crate::events::EventDispatcher;

pub const LUA: &str = r##"
    Quest3DInspector = Quest3DInspector or {}
    local I = Quest3DInspector
    I.scripts = { "OnLoad", "OnShow", "OnHide", "OnEvent", "OnUpdate", "OnClick", "OnEnter", "OnLeave",
                  "OnMouseDown", "OnMouseUp", "OnMouseWheel", "OnDragStart", "OnDragStop", "OnValueChanged",
                  "OnTextChanged", "OnEnterPressed", "OnEscapePressed", "OnSizeChanged", "OnAttributeChanged" }
    local STRATES = { BACKGROUND = 1, LOW = 2, MEDIUM = 3, HIGH = 4, DIALOG = 5, FULLSCREEN = 6, FULLSCREEN_DIALOG = 7, TOOLTIP = 8 }
    local function say(t) if DEFAULT_CHAT_FRAME then DEFAULT_CHAT_FRAME:AddMessage("|cff66ddffInspecteur|r " .. t) end end
    local function nom(f) return (f and f.GetName and f:GetName()) or (f and "<anonyme>") or "nil" end
    local function src(fn)
        if Quest3D_ScriptSource then return Quest3D_ScriptSource(fn) end
        return "?"
    end
    local function trouver(n)
        if type(n) == "table" then return n end
        local f = _G[n]
        if type(f) == "table" and f.GetObjectType then return f end
        return nil
    end
    function I.Describe(f)
        local lignes = {}
        local function l(t) lignes[#lignes + 1] = t end
        local ok, typ = pcall(function() return f:GetObjectType() end)
        l(nom(f) .. " (" .. tostring(ok and typ or "?") .. ")" .. (f.IsShown and f:IsShown() and "" or "  |cffff6060cache|r"))
        if f.GetFrameStrata then l("strate " .. tostring(f:GetFrameStrata()) .. "  niveau " .. tostring(f.GetFrameLevel and f:GetFrameLevel() or "?")) end
        if f.GetRect then
            local x, y, w, h = f:GetRect()
            l(string.format("boite x=%.0f y=%.0f l=%.0f h=%.0f", x or 0, y or 0, w or 0, h or 0))
        end
        if f.GetScale then l(string.format("echelle %.2f (effective %.2f)  alpha %.2f", f:GetScale() or 1, f.GetEffectiveScale and f:GetEffectiveScale() or 1, f.GetAlpha and f:GetAlpha() or 1)) end
        local p = f.GetParent and f:GetParent()
        local enfants = f.__children and #f.__children or 0
        l("parent " .. nom(p) .. "  enfants " .. enfants)
        if f.GetNumPoints then
            local n = f:GetNumPoints() or 0
            if n == 0 then l("ancrages : aucun") end
            for i = 1, n do
                local point, rel, relPoint, dx, dy = f:GetPoint(i)
                l(string.format("ancre %s -> %s %s (%+.0f, %+.0f)", tostring(point), nom(rel), tostring(relPoint), dx or 0, dy or 0))
            end
        end
        if f.GetScript then
            for _, s in ipairs(I.scripts) do
                local fn = f:GetScript(s)
                if fn then l("script " .. s .. "  " .. src(fn)) end
            end
        end
        if Quest3D_FrameEvents and f.GetName and f:GetName() then
            local ev = Quest3D_FrameEvents(f:GetName())
            if ev and #ev > 0 then l("evenements : " .. table.concat(ev, ", ")) end
        end
        return lignes
    end
    function I.Panel()
        if I.frame then return I.frame end
        local fr = CreateFrame("Frame", "Quest3DInspectorFrame", UIParent)
        fr:SetSize(520, 360)
        fr:SetPoint("CENTER", UIParent, "CENTER", 0, 0)
        fr:SetFrameStrata("TOOLTIP")
        fr:SetMovable(true)
        fr:EnableMouse(true)
        local bg = fr:CreateTexture(nil, "BACKGROUND")
        bg:SetAllPoints(fr)
        if bg.SetColorTexture then bg:SetColorTexture(0, 0, 0, 0.85) else bg:SetTexture(0, 0, 0, 0.85) end
        local texte = fr:CreateFontString(nil, "OVERLAY", "GameFontHighlightSmall")
        texte:SetPoint("TOPLEFT", fr, "TOPLEFT", 8, -8)
        texte:SetPoint("BOTTOMRIGHT", fr, "BOTTOMRIGHT", -8, 8)
        texte:SetJustifyH("LEFT")
        if texte.SetJustifyV then texte:SetJustifyV("TOP") end
        fr.texte = texte
        local hl = CreateFrame("Frame", "Quest3DInspectorHighlight", UIParent)
        hl:SetFrameStrata("TOOLTIP")
        local t = hl:CreateTexture(nil, "OVERLAY")
        t:SetAllPoints(hl)
        if t.SetColorTexture then t:SetColorTexture(0.2, 0.8, 1.0, 0.25) else t:SetTexture(0.2, 0.8, 1.0, 0.25) end
        hl:Hide()
        I.highlight = hl
        I.frame = fr
        return fr
    end
    function I.Show(f)
        I.cible = f
        local fr = I.Panel()
        fr.texte:SetText(table.concat(I.Describe(f), "\n"))
        fr:Show()
        local hl = I.highlight
        hl:ClearAllPoints()
        hl:SetAllPoints(f)
        hl:Show()
    end
    function I.Hide()
        if I.frame then I.frame:Hide() end
        if I.highlight then I.highlight:Hide() end
        I.cible = nil
    end
    function I.UnderMouse()
        if not GetCursorPosition or not EnumerateFrames then return nil end
        local cx, cy = GetCursorPosition()
        local meilleur, score = nil, -1
        local f = EnumerateFrames()
        while f do
            if f ~= I.frame and f ~= I.highlight and f.IsVisible and f:IsVisible() and f.GetRect then
                local x, y, w, h = f:GetRect()
                local e = (f.GetEffectiveScale and f:GetEffectiveScale()) or 1
                if x and w and w > 0 and h > 0 then
                    local mx, my = cx / e, cy / e
                    if mx >= x and mx <= x + w and my >= y and my <= y + h then
                        local s = (STRATES[f.GetFrameStrata and f:GetFrameStrata() or "MEDIUM"] or 3) * 10000 + ((f.GetFrameLevel and f:GetFrameLevel()) or 0)
                        if s >= score then meilleur, score = f, s end
                    end
                end
            end
            f = EnumerateFrames(f)
        end
        return meilleur
    end
    function I.Tree(f, profondeur, prefixe, sortie)
        sortie[#sortie + 1] = prefixe .. nom(f) .. (f.IsShown and f:IsShown() and "" or " (cache)")
        if profondeur <= 0 or not f.__children then return end
        for _, c in ipairs(f.__children) do I.Tree(c, profondeur - 1, prefixe .. "  ", sortie) end
    end
    I.journaux = I.journaux or {}
    function I.LogEvents(f, actif)
        local n = nom(f)
        if not actif then I.journaux[n] = false say("journal des evenements de " .. n .. " arrete") return end
        if I.journaux[n] == nil and f.HookScript then
            f:HookScript("OnEvent", function(self, event, ...)
                if not I.journaux[n] then return end
                local args = {}
                for i = 1, math.min(select("#", ...), 5) do args[#args + 1] = tostring((select(i, ...))) end
                say(n .. " <- " .. tostring(event) .. (#args > 0 and (" (" .. table.concat(args, ", ") .. ")") or ""))
            end)
        end
        I.journaux[n] = true
        say("journal des evenements de " .. n .. " : actif")
    end

    SLASH_QUEST3DFINSPECT1 = "/finspect"
    SLASH_QUEST3DFINSPECT2 = "/fi"
    SlashCmdList = SlashCmdList or {}
    SlashCmdList["QUEST3DFINSPECT"] = function(msg)
        msg = (msg or ""):gsub("^%s+", ""):gsub("%s+$", "")
        local a, b = msg:match("^(%S+)%s*(.-)$")
        if not a or a == "" or a == "help" then say("/finspect <nom> | mouse | parent | tree <nom> | off") return end
        if a == "off" then I.Hide() return end
        if a == "mouse" then
            local f = I.UnderMouse()
            if f then I.Show(f) else say("aucun cadre sous la souris") end
            return
        end
        if a == "parent" then
            local p = I.cible and I.cible.GetParent and I.cible:GetParent()
            if p then I.Show(p) else say("pas de parent") end
            return
        end
        if a == "tree" then
            local f = trouver(b)
            if not f then say("cadre inconnu : " .. tostring(b)) return end
            local sortie = {}
            I.Tree(f, 3, "", sortie)
            for i = 1, math.min(#sortie, 60) do say(sortie[i]) end
            if #sortie > 60 then say("... " .. (#sortie - 60) .. " de plus") end
            return
        end
        local f = trouver(a)
        if f then I.Show(f) else say("cadre inconnu : " .. a) end
    end
    SLASH_QUEST3DFEVENTS1 = "/fevents"
    SlashCmdList["QUEST3DFEVENTS"] = function(msg)
        msg = (msg or ""):gsub("^%s+", ""):gsub("%s+$", "")
        local a, b = msg:match("^(%S+)%s*(.-)$")
        local f = a and trouver(a)
        if not f then say("/fevents <nom> [off]") return end
        I.LogEvents(f, b ~= "off")
    end
"##;

pub fn register(lua: &Lua, dispatcher: Arc<RwLock<EventDispatcher>>) -> LuaResult<()> {
    let d = dispatcher;
    lua.globals().set("Quest3D_FrameEvents", lua.create_function(move |lua, nom: String| {
        let t = lua.create_table()?;
        for (i, e) in d.read().evenements_du_cadre(&nom).into_iter().enumerate() {
            t.set(i + 1, e)?;
        }
        Ok(t)
    })?)?;
    // La bibliotheque `debug` n'est pas offerte aux addons : la source d'une fonction vient d'ici.
    lua.globals().set("Quest3D_ScriptSource", lua.create_function(|_, f: LuaFunction| {
        let info = f.info();
        let source = info.short_src.unwrap_or_else(|| "?".to_string());
        Ok(format!("{source}:{}", info.line_defined.unwrap_or(0)))
    })?)?;
    lua.load(LUA).exec()
}

#[cfg(test)]
mod tests {
    #[test]
    fn inspecte_un_cadre_et_son_arbre() {
        let engine = crate::LuaEngine::new().unwrap();
        engine
            .lua
            .load(
                r#"
            local f = CreateFrame("Frame", "TestInspecte", UIParent)
            f:SetSize(100, 50)
            f:SetPoint("CENTER", UIParent, "CENTER", 10, -20)
            f:SetScript("OnShow", function() end)
            f:RegisterEvent("PLAYER_LOGIN")
            local e = CreateFrame("Button", "TestInspecteEnfant", f)
            SlashCmdList["QUEST3DFINSPECT"]("TestInspecte")
            SlashCmdList["QUEST3DFINSPECT"]("tree TestInspecte")
            SlashCmdList["QUEST3DFEVENTS"]("TestInspecte")
        "#,
            )
            .exec()
            .unwrap();
        let texte: String = engine.eval("return Quest3DInspectorFrame.texte:GetText()").unwrap();
        assert!(texte.starts_with("TestInspecte (Frame)"), "{texte}");
        assert!(texte.contains("ancre CENTER -> UIParent CENTER (+10, -20)"), "{texte}");
        assert!(texte.contains("script OnShow") && texte.contains("evenements : PLAYER_LOGIN"), "{texte}");
        assert!(texte.contains("enfants 1"), "{texte}");
        assert!(engine.eval::<bool>("return Quest3DInspectorFrame:IsShown() and Quest3DInspectorHighlight:IsShown()").unwrap());
        engine.lua.load("SlashCmdList['QUEST3DFINSPECT']('off')").exec().unwrap();
        assert!(!engine.eval::<bool>("return Quest3DInspectorFrame:IsShown()").unwrap());
    }
}
