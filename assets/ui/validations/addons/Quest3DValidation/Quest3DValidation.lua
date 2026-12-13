-- TSK-933 : addon tiers de validation. Il prouve, depuis l'interieur de la VM, que le chargeur
-- d'addons (TSK-930) fait son travail : TOC lu, XML compile, ADDON_LOADED recu, evenements du
-- monde recus, SavedVariables conservees entre deux sessions.
Quest3DValidation_Etat = Quest3DValidation_Etat or {}

function Quest3DValidation_OnLoad(self)
    self:RegisterEvent("ADDON_LOADED")
    self:RegisterEvent("PLAYER_LOGIN")
    self:RegisterEvent("PLAYER_ENTERING_WORLD")
    self:RegisterEvent("PLAYER_LEVEL_UP")
    self:RegisterEvent("UNIT_HEALTH")
    Quest3DValidation_Etat.on_load = true
end

function Quest3DValidation_OnEvent(self, event, arg1)
    if event == "ADDON_LOADED" and arg1 == "Quest3DValidation" then
        Quest3DValidation_Etat.addon_loaded = true
        Quest3DValidation_Etat.sessions = (Quest3DValidation_Etat.sessions or 0) + 1
    elseif event == "PLAYER_LOGIN" then
        Quest3DValidation_Etat.player_login = true
    elseif event == "PLAYER_ENTERING_WORLD" then
        Quest3DValidation_Etat.entering_world = true
    elseif event == "PLAYER_LEVEL_UP" then
        Quest3DValidation_Etat.niveau = arg1
    elseif event == "UNIT_HEALTH" and arg1 == "player" then
        Quest3DValidation_Etat.unit_health = (Quest3DValidation_Etat.unit_health or 0) + 1
    end
    local etat = Quest3DValidationCadreEtat
    if etat then
        etat:SetText(string.format("session %d, %s", Quest3DValidation_Etat.sessions or 0, event))
    end
end

function Quest3DValidation_Journal(texte)
    if DEFAULT_CHAT_FRAME then
        DEFAULT_CHAT_FRAME:AddMessage("|cff33ff99Quest3DValidation|r : " .. tostring(texte))
    end
end

function Quest3DValidation_Annoncer()
    Quest3DValidation_Journal(string.format("addon charge, session %d, PLAYER_LOGIN=%s",
        Quest3DValidation_Etat.sessions or 0, tostring(Quest3DValidation_Etat.player_login)))
end
