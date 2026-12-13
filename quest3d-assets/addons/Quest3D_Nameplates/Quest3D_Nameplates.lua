-- TSK-692 : mode « texture » des plaques de nom (CVar quest3dNameplateMode = 1).
-- Restyle les cadres NamePlateN du client : barre de ressource sous la vie,
-- niveau colore selon l'ecart avec le joueur, fonction du PNJ sous le nom.

local function barre_de_ressource(f)
    if f.quest3dRessource then return f.quest3dRessource end
    local b = CreateFrame("StatusBar", "$parentPowerBar", f)
    b:SetStatusBarTexture("Interface\\TargetingFrame\\UI-StatusBar")
    b:SetSize(105, 4)
    b:SetPoint("TOPLEFT", f.healthBar, "BOTTOMLEFT", 0, -2)
    b:SetStatusBarColor(0.2, 0.4, 1.0)
    f.quest3dRessource = b
    local role = f:CreateFontString("$parentRole", "ARTWORK", "GameFontNormalSmall")
    role:SetPoint("TOP", b, "BOTTOM", 0, -2)
    f.quest3dRole = role
    return b
end

function Quest3D_NamePlate_Decorer(f, info)
    f.quest3dDecore = true
    local b = barre_de_ressource(f)
    if info.powerMax and info.powerMax > 0 then
        b:SetMinMaxValues(0, info.powerMax)
        b:SetValue(info.power or 0)
        b:Show()
    else
        b:Hide()
    end
    if info.role then
        f.quest3dRole:SetText(info.role)
        f.quest3dRole:Show()
    else
        f.quest3dRole:Hide()
    end
    if info.level and info.level > 0 and info.playerLevel then
        local c = GetQuestDifficultyColor and GetQuestDifficultyColor(info.level)
        if c then f.level:SetTextColor(c.r, c.g, c.b) end
    end
end

function Quest3D_NamePlate_Nettoyer(f)
    f.quest3dDecore = nil
    if f.quest3dRessource then f.quest3dRessource:Hide() end
    if f.quest3dRole then f.quest3dRole:Hide() end
    f.level:SetTextColor(1.0, 0.82, 0.0)
end
