-- TSK-692 (DEC-039) : plaques de nom du client. Comme en 3.3.5, ce sont des
-- cadres enfants de WorldFrame que le moteur place au-dessus de chaque unite ;
-- leur habillage est celui du client (bordure, lueur, barre de vie, nom,
-- niveau). Le moteur appelle Quest3D_NamePlate_Update a chaque image avec la
-- position projetee ; un addon peut restyler par Quest3D_NamePlate_Decorer.

WorldFrame = WorldFrame or CreateFrame("Frame", "WorldFrame", nil)

local LARGEUR, HAUTEUR = 128, 32

local function creer(i)
    local f = CreateFrame("Frame", "NamePlate" .. i, WorldFrame)
    -- Couche du monde : sous toute l'interface (fenetres, chat, barres).
    f:SetFrameStrata("WORLD")
    f:SetSize(LARGEUR, HAUTEUR)
    f:Hide()
    local sante = CreateFrame("StatusBar", "$parentHealthBar", f)
    sante:SetStatusBarTexture("Interface\\TargetingFrame\\UI-StatusBar")
    sante:SetSize(105, 9)
    sante:SetPoint("TOPLEFT", f, "TOPLEFT", 4, -16)
    sante:SetMinMaxValues(0, 1)
    f.healthBar = sante
    local bordure = f:CreateTexture("$parentBorder", "ARTWORK")
    bordure:SetTexture("Interface\\Tooltips\\Nameplate-Border")
    bordure:SetAllPoints(f)
    local lueur = f:CreateTexture("$parentGlow", "OVERLAY")
    -- Lueur de selection : fusion additive, comme `alphaMode="ADD"` du client
    -- (sinon le fond noir de la texture masque la plaque, TSK-701).
    lueur:SetBlendMode("ADD")
    lueur:SetTexture("Interface\\Tooltips\\Nameplate-Glow")
    lueur:SetAllPoints(f)
    lueur:Hide()
    f.glow = lueur
    local nom = f:CreateFontString("$parentName", "ARTWORK", "GameFontWhite")
    nom:SetPoint("BOTTOM", sante, "TOP", 0, 3)
    f.name = nom
    local niveau = f:CreateFontString("$parentLevel", "ARTWORK", "GameFontNormalSmall")
    niveau:SetPoint("LEFT", sante, "RIGHT", 4, 0)
    f.level = niveau
    local crane = f:CreateTexture("$parentBossIcon", "OVERLAY")
    crane:SetTexture("Interface\\TargetingFrame\\UI-TargetingFrame-Skull")
    crane:SetSize(14, 14)
    crane:SetPoint("LEFT", sante, "RIGHT", 2, 0)
    crane:Hide()
    f.bossIcon = crane
    -- Barre d'incantation du client, sous la barre de vie : bordure
    -- `Nameplate-CastBar`, icone du sort, bouclier si non interruptible.
    local incantation = CreateFrame("StatusBar", "$parentCastBar", f)
    incantation:SetStatusBarTexture("Interface\\TargetingFrame\\UI-StatusBar")
    incantation:SetStatusBarColor(1, 0.7, 0)
    incantation:SetSize(105, 9)
    incantation:SetPoint("TOPLEFT", sante, "BOTTOMLEFT", 0, -6)
    incantation:SetMinMaxValues(0, 1)
    incantation:Hide()
    local bordure_incantation = incantation:CreateTexture("$parentBorder", "ARTWORK")
    bordure_incantation:SetTexture("Interface\\Tooltips\\Nameplate-CastBar")
    bordure_incantation:SetSize(145, 36)
    bordure_incantation:SetPoint("CENTER", incantation, "CENTER", -11, -1)
    local bouclier = incantation:CreateTexture("$parentShield", "ARTWORK")
    bouclier:SetTexture("Interface\\Tooltips\\Nameplate-CastBar-Shield")
    bouclier:SetSize(145, 36)
    bouclier:SetPoint("CENTER", incantation, "CENTER", -11, -1)
    bouclier:Hide()
    local icone = incantation:CreateTexture("$parentIcon", "OVERLAY")
    icone:SetSize(14, 14)
    icone:SetPoint("RIGHT", incantation, "LEFT", -3, 0)
    incantation.border = bordure_incantation
    incantation.shield = bouclier
    incantation.icon = icone
    f.castBar = incantation
    -- Marque de raid (crane, croix...), au-dessus a gauche du nom comme dans le client.
    local marque = f:CreateTexture("$parentRaidIcon", "ARTWORK")
    marque:SetTexture("Interface\\TargetingFrame\\UI-RaidTargetingIcons")
    marque:SetSize(24, 24)
    marque:SetPoint("BOTTOM", sante, "TOP", 0, 14)
    marque:Hide()
    f.raidIcon = marque
    return f
end

-- Coordonnees de la marque `index` (1 etoile .. 8 crane) dans UI-RaidTargetingIcons (4 x 4).
function Quest3D_NamePlate_CoordonneesDeMarque(index)
    local i = index - 1
    local col, ligne = i % 4, math.floor(i / 4)
    return col * 0.25, (col + 1) * 0.25, ligne * 0.25, (ligne + 1) * 0.25
end

-- info : name, level, hp, hpMax, r, g, b (couleur de reaction), target,
-- power, powerMax, role, playerLevel, raidIcon (1..8), castName, castStart,
-- castEnd (GetTime), castNotInterruptible, castIcon.
function Quest3D_NamePlate_Update(i, montre, x, y, info)
    local f = _G["NamePlate" .. i] or creer(i)
    if not montre then
        if f:IsShown() then f:Hide() end
        return
    end
    f:ClearAllPoints()
    f:SetPoint("BOTTOM", nil, "BOTTOMLEFT", x, y)
    f.name:SetText(info.name)
    f.healthBar:SetMinMaxValues(0, math.max(info.hpMax, 1))
    f.healthBar:SetValue(info.hp)
    f.healthBar:SetStatusBarColor(info.r, info.g, info.b)
    if info.level and info.level > 0 and info.level < 84 then
        f.level:SetText(info.level)
        f.level:Show()
        f.bossIcon:Hide()
    else
        f.level:Hide()
        f.bossIcon:Show()
    end
    -- Cible : lueur doree. Hostile qui vous cible (aggro) : lueur orange,
    -- comme le contour orange de la reference.
    if info.target then
        f.glow:SetVertexColor(1, 0.84, 0)
        f.glow:Show()
    elseif info.threat then
        f.glow:SetVertexColor(1, 0.55, 0)
        f.glow:Show()
    else
        f.glow:Hide()
    end
    -- Marque de raid posee par le groupe (SMSG_RAID_TARGET_UPDATE).
    if info.raidIcon and info.raidIcon >= 1 and info.raidIcon <= 8 then
        f.raidIcon:SetTexCoord(Quest3D_NamePlate_CoordonneesDeMarque(info.raidIcon))
        f.raidIcon:Show()
    else
        f.raidIcon:Hide()
    end
    -- Incantation en cours (SMSG_SPELL_START) : progression a l'instant de la mise a jour.
    local cb = f.castBar
    local p = nil
    if info.castName and info.castEnd and info.castStart and info.castEnd > info.castStart then
        p = (GetTime() - info.castStart) / (info.castEnd - info.castStart)
    end
    if p and p >= 0 and p <= 1 then
        cb:SetMinMaxValues(0, 1)
        cb:SetValue(p)
        if info.castNotInterruptible then
            cb:SetStatusBarColor(0.6, 0.6, 0.6)
            cb.shield:Show()
            cb.border:Hide()
        else
            cb:SetStatusBarColor(1, 0.7, 0)
            cb.shield:Hide()
            cb.border:Show()
        end
        if info.castIcon then cb.icon:SetTexture(info.castIcon) cb.icon:Show() else cb.icon:Hide() end
        cb:Show()
    else
        cb:Hide()
    end
    if Quest3D_NamePlate_Decorer and GetCVar("quest3dNameplateMode") == "1" then
        Quest3D_NamePlate_Decorer(f, info)
    elseif f.quest3dDecore and Quest3D_NamePlate_Nettoyer then
        Quest3D_NamePlate_Nettoyer(f)
    end
    if not f:IsShown() then f:Show() end
end
