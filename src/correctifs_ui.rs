//! TSK-1113 : retouches de l'interface du client en code Quest3D, embarque dans le binaire.
//!
//! Chaque correctif est du Lua du projet (aucune ligne du client), execute juste apres le fichier compile du
//! client qu'il corrige, quelle que soit la famille qui le charge et quel que soit le pack (celui du Mac, encore
//! retouche a la main, ou celui de `quest3d-assets`) : il ne depend donc ni de quest-manager ni de correctifs
//! `.patch`. Les crochets sont idempotents (`Quest3D_Correctifs.envelopper`).

use quest3d_lua::mlua::Lua;

const COMMUN: &str = include_str!("correctifs_ui/commun.lua");

/// Fichier compile du client (chemin relatif au profil, sans casse) -> correctif.
const CORRECTIFS: &[(&str, &str, &str)] = &[
    ("interface/framexml/characterframe.xml.lua", "CharacterFrame", include_str!("correctifs_ui/CharacterFrame.lua")),
    ("interface/framexml/questlogframe.xml.lua", "QuestLogFrame", include_str!("correctifs_ui/QuestLogFrame.lua")),
    ("interface/framexml/mainmenubar.xml.lua", "MainMenuBar", include_str!("correctifs_ui/MainMenuBar.lua")),
    ("interface/framexml/moneyinputframe.xml.lua", "MoneyInputFrame", include_str!("correctifs_ui/MoneyInputFrame.lua")),
    ("interface/addons/blizzard_raidui/blizzard_raidui.xml.lua", "Blizzard_RaidUI", include_str!("correctifs_ui/Blizzard_RaidUI.lua")),
    ("interface/framexml/uipaneltemplates.xml.lua", "UIPanelTemplates", include_str!("correctifs_ui/UIPanelTemplates.lua")),
    ("interface/framexml/uiparent.lua", "UIParent", include_str!("correctifs_ui/UIParent.lua")),
    ("interface/framexml/mirrortimer.xml.lua", "MirrorTimer", include_str!("correctifs_ui/MirrorTimer.lua")),
    ("interface/addons/blizzard_guildbankui/blizzard_guildbankui.xml.lua", "Blizzard_GuildBankUI", include_str!("correctifs_ui/Blizzard_GuildBankUI.lua")),
];

/// Execute le correctif de `rel` (fichier compile qui vient de s'executer), s'il y en a un.
pub fn apres(lua: &Lua, rel: &str) -> Result<(), String> {
    let bas = rel.replace('\\', "/").to_ascii_lowercase();
    let Some((_, nom, code)) = CORRECTIFS.iter().find(|(f, _, _)| *f == bas) else { return Ok(()) };
    lua.load(COMMUN).set_name("Quest3D/correctifs_ui/commun.lua").exec().map_err(|e| format!("correctifs commun : {e}"))?;
    lua.load(*code).set_name(format!("Quest3D/correctifs_ui/{nom}.lua")).exec().map_err(|e| format!("correctif {nom} : {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TSK-1182 : un bouton `UIPanelButtonTemplate` du pack compile (textures sans fichier) recoit l'habillage
    /// rouge 3.3.5a ; une texture deja posee par le cadre est gardee.
    #[test]
    fn tsk1182_le_bouton_rouge_a_ses_textures() {
        let lua = Lua::new();
        lua.load(r#"
            local function tex() local t = {} function t:GetTexture() return self.f end function t:SetTexture(f) self.f = f end
                function t:SetTexCoord(...) self.c = {...} end function t:SetBlendMode(m) self.m = m end return t end
            ORIGINE = function(frame)
                frame.n, frame.p, frame.d, frame.h = tex(), tex(), tex(), tex()
                if frame.propre then frame.n.f = "propre" end
            end
            __WOW_TEMPLATES__ = { UIPanelButtonTemplate = ORIGINE }
            function nouveau(propre) local b = { propre = propre }
                function b:GetNormalTexture() return self.n end function b:GetPushedTexture() return self.p end
                function b:GetDisabledTexture() return self.d end function b:GetHighlightTexture() return self.h end
                __WOW_TEMPLATES__.UIPanelButtonTemplate(b) return b end
        "#).exec().unwrap();
        apres(&lua, "Interface/FrameXML/UIPanelTemplates.xml.lua").unwrap();
        apres(&lua, "Interface/FrameXML/UIPanelTemplates.xml.lua").unwrap();
        // Une autre famille rejoue le fichier : le gabarit d'origine revient, le crochet doit le reprendre.
        lua.load("__WOW_TEMPLATES__.UIPanelButtonTemplate = ORIGINE or __WOW_TEMPLATES__.UIPanelButtonTemplate").exec().unwrap();
        apres(&lua, "Interface/FrameXML/UIPanelTemplates.xml.lua").unwrap();
        let (n, h, m, c, propre): (String, String, String, f32, String) = lua
            .load("local b, p = nouveau(false), nouveau(true) return b.n.f, b.h.f, b.h.m, b.n.c[2], p.n.f")
            .eval()
            .unwrap();
        assert_eq!((n.as_str(), h.as_str(), m.as_str(), c, propre.as_str()),
            (r"Interface\Buttons\UI-Panel-Button-Up", r"Interface\Buttons\UI-Panel-Button-Highlight", "ADD", 0.625, "propre"));
    }

    /// Doublures minimales des fonctions du client (pas leur code) : `SetNumber` tire `OnTextChanged` sur-le-champ,
    /// comme notre moteur, et le compteur `expectChanges` repasse a nil au dernier changement attendu.
    const MONNAIE: &str = r#"
        appels = 0
        local boite = {}
        function boite:GetParent() return cadre end
        function boite:SetNumber(n) MoneyInputFrame_OnTextChanged(self) end
        cadre = { onValueChangedFunc = function() appels = appels + 1 end }
        function MoneyInputFrame_OnTextChanged(self)
            local f = self:GetParent()
            if f.expectChanges then
                if f.expectChanges > 1 then f.expectChanges = f.expectChanges - 1 return end
                f.expectChanges = nil
            end
            if f.onValueChangedFunc then f.onValueChangedFunc() end
        end
        function MoneyInputFrame_SetCopper(f)
            f.expectChanges = 0
            for _ = 1, 3 do boite:SetNumber(1); f.expectChanges = f.expectChanges + 1 end
        end
    "#;

    #[test]
    fn tsk1113_saisie_de_monnaie_sans_erreur_et_un_seul_rappel() {
        let lua = Lua::new();
        lua.load(MONNAIE).exec().unwrap();
        assert!(lua.load("MoneyInputFrame_SetCopper(cadre)").exec().is_err(), "la doublure reproduit TSK-661");
        let lua = Lua::new();
        lua.load(MONNAIE).exec().unwrap();
        apres(&lua, "Interface/FrameXML/MoneyInputFrame.xml.lua").unwrap();
        lua.load("MoneyInputFrame_SetCopper(cadre)").exec().unwrap();
        let (appels, attendus): (i64, Option<i64>) = lua.load("return appels, cadre.expectChanges").eval().unwrap();
        assert_eq!((appels, attendus), (1, None));
        // Saisie au clavier : rappel direct, inchange.
        lua.load("MoneyInputFrame_OnTextChanged({ GetParent = function() return cadre end })").exec().unwrap();
        assert_eq!(lua.load("return appels").eval::<i64>().unwrap(), 2);
    }

    #[test]
    fn tsk1113_boutons_de_classe_du_raid_hors_raid() {
        let code = r#"
            RAID_SUBGROUP_LISTS = {}
            RAID_CLASS_BUTTONS = { PETS = { button = 1 }, WARRIOR = { button = 2 } }
            RaidClassButton1, RaidClassButton2 = {}, {}
            function RaidClassButton_Update()
                for index, valeur in pairs(RAID_CLASS_BUTTONS) do
                    local b = _G["RaidClassButton" .. valeur.button]
                    if index == "PETS" then
                        local n = 0
                        for _ in pairs(RAID_SUBGROUP_LISTS[index]) do n = n + 1 end
                        b.count = n
                    elseif RAID_SUBGROUP_LISTS[index] then
                        b.count = #RAID_SUBGROUP_LISTS[index]
                    end
                    if b.count > 0 then b.vu = true end
                end
            end
        "#;
        let lua = Lua::new();
        lua.load(code).exec().unwrap();
        assert!(lua.load("RaidClassButton_Update()").exec().is_err(), "la doublure reproduit TSK-837");
        let lua = Lua::new();
        lua.load(code).exec().unwrap();
        apres(&lua, "Interface\\AddOns\\Blizzard_RaidUI\\Blizzard_RaidUI.xml.lua").unwrap();
        lua.load("RaidClassButton_Update()").exec().unwrap();
        assert!(lua.load("return RAID_SUBGROUP_LISTS.PETS == nil and RaidClassButton2.count == 0").eval::<bool>().unwrap());
    }

    #[test]
    fn tsk1113_un_correctif_rejoue_n_enveloppe_qu_une_fois() {
        let lua = Lua::new();
        lua.load(MONNAIE).exec().unwrap();
        apres(&lua, "Interface/FrameXML/MoneyInputFrame.xml.lua").unwrap();
        let premiere: quest3d_lua::mlua::Function = lua.globals().get("MoneyInputFrame_SetCopper").unwrap();
        apres(&lua, "Interface/FrameXML/MoneyInputFrame.xml.lua").unwrap();
        let seconde: quest3d_lua::mlua::Function = lua.globals().get("MoneyInputFrame_SetCopper").unwrap();
        assert_eq!(premiere.to_pointer(), seconde.to_pointer());
        assert!(apres(&lua, "Interface/FrameXML/Autre.xml.lua").is_ok());
    }
}
