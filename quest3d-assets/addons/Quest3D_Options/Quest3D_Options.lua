-- TSK-693 (DEC-039) : panneaux d'options de Quest3D dans VideoOptionsFrame.
-- Chaque CVar vient du registre des fonctionnalites (Quest3D_GetFeatureCvars) :
-- une fonctionnalite ajoutee cote moteur apparait ici sans code d'interface.
-- Controles des gabarits du client (OptionsSliderTemplate,
-- OptionsSmallCheckButtonTemplate) relies a leur CVar comme les panneaux
-- d'origine.

-- TSK-1049 : un panneau principal et des sous-panneaux thematiques (67 reglages
-- sur un seul panneau debordaient en bas de la fenetre). L'identifiant vient du
-- registre (`sous_panneau`, options_quest3d.rs) ; le titre est affiche.
local PANNEAUX = { "Quest3D", "Rendu", "Monde", "Interface", "Camera", "Accessibilite", "Direct", "Video", "Musique" }
local TITRES = {
    Quest3D = "Quest3D", Rendu = "Rendu", Monde = "Monde et meteo", Interface = "Interface",
    Camera = "Deplacement et camera", Accessibilite = "Accessibilite", Direct = "Diffusion en direct",
    Video = "Enregistrement video", Musique = "Musique",
}
local SOUS_TITRES = {
    Quest3D = "Reglages propres a ce client : distances, decors, images par seconde.",
    Rendu = "Anticrenelage, post-traitement et ombres.",
    Monde = "Heure, meteo, nuages, eau et brouillard.",
    Interface = "Echelle, plaques de nom et aides a l'ecran.",
    Camera = "Vitesse, champ de vision, camera d'action et manette.",
    Accessibilite = "Couleurs, clignotements, synthese vocale et traduction.",
    Direct = "Diffusion de la partie.",
    Video = "Enregistrement de la partie (touche dediee).",
}

local function nom_de_cadre(panneau)
    return "Quest3D" .. (panneau == "Quest3D" and "Options" or panneau) .. "Panel"
end

-- TSK-1160 C02 : une option que la carte ou le binaire refusent (`disabledReason` du registre) est
-- grisee, sa raison dans l'infobulle et a la suite du libelle. Appele apres
-- `BlizzardOptionsPanel_OnEvent`, qui reecrit libelles et infobulles et reactive les glissieres.
local function griser(controle, def, libelle)
    if not def.disabledReason then return end
    controle.tooltipText = "Indisponible : " .. def.disabledReason
    controle.disabledReason = def.disabledReason
    local glissiere = controle:GetObjectType() == "Slider"
    if libelle and glissiere then
        -- Le titre d'une glissiere tient sur une ligne centree : le nom court, la raison dans l'infobulle.
        local court = (def.text or def.name):match("^([^(:]-)%s*[(:]") or def.text or def.name
        libelle:SetText(court .. " |cff808080(indisponible)|r")
    elseif libelle then
        libelle:SetText((def.text or def.name) .. " |cff808080(" .. def.disabledReason .. ")|r")
    end
    if glissiere then
        BlizzardOptionsPanel_Slider_Disable(controle)
    else
        BlizzardOptionsPanel_CheckButton_Disable(controle)
    end
end

local function glissiere(p, def, ancre, ecart)
    local s = CreateFrame("Slider", "$parent" .. def.name, p, "OptionsSliderTemplate")
    _G[s:GetName() .. "Low"]:SetText(def.low)
    _G[s:GetName() .. "High"]:SetText(def.high)
    s:SetSize(180, 17)
    s:SetPoint("TOPLEFT", ancre, "BOTTOMLEFT", 0, ecart)
    s.type = CONTROLTYPE_SLIDER
    s.cvar = def.name
    s.SetDisplayValue = s.SetValue
    s.SetValue = function(self, value)
        self:SetDisplayValue(value)
        BlizzardOptionsPanel_SetCVarSafe(self.cvar, value)
    end
    s:SetScript("OnValueChanged", function(self, value) self.newValue = value end)
    BlizzardOptionsPanel_RegisterControl(s, p)
    return s
end

local function case(p, def, ancre, point, x, y, dispo)
    local c = CreateFrame("CheckButton", "$parent" .. def.name, p, "OptionsSmallCheckButtonTemplate")
    c:SetPoint("TOPLEFT", ancre, point, x, y)
    -- TSK-1049 : un libelle long revient a la ligne dans la place laissee a droite de la case.
    local libelle = dispo and _G[c:GetName() .. "Text"]
    if libelle then
        libelle:SetWidth(dispo - c:GetWidth())
        libelle:SetJustifyH("LEFT")
        -- Pendu au haut de la case : un libelle de plusieurs lignes descend au lieu de deborder vers le haut.
        libelle:ClearAllPoints()
        libelle:SetPoint("TOPLEFT", c, "TOPRIGHT", 0, -6)
    end
    c.type = CONTROLTYPE_CHECKBOX
    c.cvar = def.name
    c:SetScript("OnClick", function(self) BlizzardOptionsPanel_CheckButton_OnClick(self) end)
    BlizzardOptionsPanel_RegisterControl(c, p)
    return c
end

-- Batit un panneau. Le premier : glissieres a gauche, cases a droite. Les
-- sous-panneaux : une seule colonne, cases puis glissieres, apres leur
-- en-tete (`entete(p, sous)` rend l'ancre des controles). Rend le dernier
-- controle (ancre des extras).
local function batir(nom, defs, entete)
    local p = CreateFrame("Frame", nom_de_cadre(nom), VideoOptionsFramePanelContainer)
    p:Hide()
    p.name = TITRES[nom] or nom
    if nom ~= PANNEAUX[1] then p.parent = TITRES[PANNEAUX[1]] end
    p.options = {}
    for _, d in ipairs(defs) do
        p.options[d.name] = { text = d.text, minValue = d.minValue, maxValue = d.maxValue, valueStep = d.valueStep }
    end
    local titre = p:CreateFontString("$parentTitle", "ARTWORK", "GameFontNormalLarge")
    titre:SetPoint("TOPLEFT", p, "TOPLEFT", 16, -16)
    titre:SetText(TITRES[nom] or nom)
    local sous = p:CreateFontString("$parentSubText", "ARTWORK", "GameFontHighlightSmall")
    sous:SetPoint("TOPLEFT", titre, "BOTTOMLEFT", 0, -8)
    sous:SetJustifyH("LEFT")
    sous:SetText(SOUS_TITRES[nom] or "")

    -- Le lecteur de musique garde sa colonne unique (en-tete et boutons) ; tous les
    -- autres : glissieres a gauche, cases a droite.
    if entete then
        local dernier = entete and entete(p, sous) or sous
        local ecart = -16
        for _, genre in ipairs({ "checkbox", "slider" }) do
            for _, d in ipairs(defs) do
                if d.kind == genre and genre == "checkbox" then
                    dernier = case(p, d, dernier, "BOTTOMLEFT", 0, ecart)
                    ecart = -4
                elseif d.kind == genre then
                    dernier = glissiere(p, d, dernier, -28)
                end
            end
        end
        return p, dernier
    end

    local gauche, premier = sous, nil
    for _, d in ipairs(defs) do
        if d.kind == "slider" then
            gauche = glissiere(p, d, gauche, premier and -32 or -28)
            premier = premier or gauche
        end
    end
    local droite
    -- Colonne de droite : le conteneur moins la marge, la glissiere, l'ecart de 40 et une marge a droite.
    -- Au chargement le conteneur (place par ses ancres) n'a pas encore de largeur : celle de ses ancres
    -- (VideoOptionsFrame.xml : 22 + liste des categories + 16 a gauche, 22 a droite).
    local conteneur = VideoOptionsFramePanelContainer:GetWidth()
    if conteneur <= 0 then conteneur = VideoOptionsFrame:GetWidth() - 22 - VideoOptionsFrameCategoryFrame:GetWidth() - 16 - 22 end
    local dispo = premier and (conteneur - 16 - premier:GetWidth() - 40 - 16)
    for _, d in ipairs(defs) do
        if d.kind == "checkbox" then
            if droite and dispo then
                -- Sous le libelle precedent (sa hauteur suit le nombre de lignes), aligne sur la case.
                local prec = droite
                droite = case(p, d, _G[prec:GetName() .. "Text"], "BOTTOMLEFT", -prec:GetWidth(), -10, dispo)
            elseif droite then
                droite = case(p, d, droite, "BOTTOMLEFT", 0, -4)
            elseif premier then
                droite = case(p, d, premier, "TOPRIGHT", 40, 8, dispo)
            else
                droite = case(p, d, sous, "BOTTOMLEFT", 0, -16)
            end
        end
    end
    return p, (premier and gauche) or droite or sous
end

-- Lecteur de musique : piste, etat, commandes et dossier. Les boutons ne
-- reglent pas un CVar mais passent une commande au moteur.
local function entete_musique(m, sous)
    local piste = m:CreateFontString("$parentTrack", "ARTWORK", "GameFontHighlightSmall")
    piste:SetPoint("TOPLEFT", sous, "BOTTOMLEFT", 0, 0)
    piste:SetJustifyH("LEFT")
    local etat = m:CreateFontString("$parentStatus", "ARTWORK", "GameFontDisableSmall")
    etat:SetPoint("TOPLEFT", piste, "BOTTOMLEFT", 0, -4)
    etat:SetJustifyH("LEFT")
    return etat
end

local function extras_musique(m, ancre)
    local precedent
    for _, b in ipairs({ { "Prev", "Precedent", "precedent" }, { "PlayPause", "Lecture/Pause", "lecture" }, { "Stop", "Arret", "arret" }, { "Next", "Suivant", "suivant" } }) do
        local bouton = CreateFrame("Button", "$parent" .. b[1], m, "UIPanelButtonTemplate")
        bouton:SetSize(96, 22)
        if precedent then
            bouton:SetPoint("LEFT", precedent, "RIGHT", 4, 0)
        else
            bouton:SetPoint("TOPLEFT", ancre, "BOTTOMLEFT", 0, -28)
        end
        bouton:SetText(b[2])
        local commande = b[3]
        bouton:SetScript("OnClick", function() __QUEST3D_MUSIQUE__ = commande end)
        precedent = bouton
    end
    local dossier = CreateFrame("EditBox", "$parentDirectory", m, "InputBoxTemplate")
    dossier:SetSize(300, 20)
    dossier:SetAutoFocus(false)
    dossier:SetPoint("TOPLEFT", _G[m:GetName() .. "Prev"], "BOTTOMLEFT", 6, -36)
    local libelle = m:CreateFontString("$parentDirectoryLabel", "ARTWORK", "GameFontNormalSmall")
    libelle:SetPoint("BOTTOMLEFT", dossier, "TOPLEFT", -6, 4)
    libelle:SetText("Dossier de musique locale")
    local relire = CreateFrame("Button", "$parentRescan", m, "UIPanelButtonTemplate")
    relire:SetSize(96, 22)
    relire:SetPoint("LEFT", dossier, "RIGHT", 8, 0)
    relire:SetText("Relire")
    relire:SetScript("OnClick", function()
        __QUEST3D_MUSIQUE_DOSSIER__ = dossier:GetText()
        __QUEST3D_MUSIQUE__ = "relire"
    end)
end

-- Etat du lecteur, pousse par le moteur quand il change.
function Quest3D_Options_AfficherMusique(piste, etat, dossier, par_zone)
    local m = Quest3DMusiquePanel
    if not m then return end
    Quest3DMusiquePanelTrack:SetText(piste)
    Quest3DMusiquePanelStatus:SetText(etat)
    for _, suffixe in ipairs({ "Directory", "DirectoryLabel", "Rescan" }) do
        local w = _G["Quest3DMusiquePanel" .. suffixe]
        if par_zone then w:Hide() else w:Show() end
    end
    if dossier and not par_zone then Quest3DMusiquePanelDirectory:SetText(dossier) end
    __generation_affichage = (__generation_affichage or 0) + 1
end

local par_panneau = {}
for _, d in ipairs(Quest3D_GetFeatureCvars()) do
    par_panneau[d.panel] = par_panneau[d.panel] or {}
    table.insert(par_panneau[d.panel], d)
end
for _, nom in ipairs(PANNEAUX) do
    local defs = par_panneau[nom]
    if defs then
        local p, ancre = batir(nom, defs, nom == "Musique" and entete_musique or nil)
        if nom == "Musique" then extras_musique(p, ancre) end
        BlizzardOptionsPanel_OnLoad(p, VideoOptionsPanel_Okay, VideoOptionsPanel_Cancel, VideoOptionsPanel_Default, BlizzardOptionsPanel_Refresh)
        OptionsFrame_AddCategory(VideoOptionsFrame, p)
        BlizzardOptionsPanel_OnEvent(p, "PLAYER_ENTERING_WORLD")
        for _, d in ipairs(defs) do
            local controle = _G[p:GetName() .. d.name]
            if controle then griser(controle, d, _G[controle:GetName() .. "Text"]) end
        end
    end
end
