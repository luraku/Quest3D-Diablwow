-- TSK-934 : addon de barres « a l'ancienne » (sans Ace), comme beaucoup d'addons 3.3.5a.
local ADDON, ns = ...
Quest3DBarsLite = {}
local BarsLite = Quest3DBarsLite
BarsLite.addonName = ADDON
BarsLite.buttons = {}

local NB_BOUTONS = 6
local f = CreateFrame("Frame", "Quest3DBarsLiteFrame", UIParent)
f:SetSize(NB_BOUTONS * 38, 38)
f:SetPoint("BOTTOM", UIParent, "BOTTOM", 0, 120)
f:SetMovable(true)
f:EnableMouse(true)
f:RegisterForDrag("LeftButton")
f:SetScript("OnDragStart", f.StartMoving)
f:SetScript("OnDragStop", f.StopMovingOrSizing)
f:Hide()
BarsLite.frame = f

for i = 1, NB_BOUTONS do
	local b = CreateFrame("CheckButton", "Quest3DBarsLiteButton" .. i, f, "ActionButtonTemplate, SecureActionButtonTemplate")
	b:SetSize(36, 36)
	b:SetPoint("LEFT", f, "LEFT", (i - 1) * 38, 0)
	b:SetAttribute("type", "spell")
	b:SetAttribute("spell", "Attack")
	b:RegisterForClicks("AnyUp")
	b:SetScript("OnClick", function(self, button) BarsLite.lastClick = { self:GetID(), button } end)
	b:SetScript("OnEnter", function(self)
		GameTooltip:SetOwner(self, "ANCHOR_RIGHT")
		GameTooltip:SetText("Bouton " .. i)
		GameTooltip:Show()
	end)
	b:SetScript("OnLeave", function() GameTooltip:Hide() end)
	b:SetID(i)
	local icon = _G[b:GetName() .. "Icon"] or b:CreateTexture(b:GetName() .. "Icon", "BACKGROUND")
	icon:SetTexture("Interface\\Icons\\INV_Misc_QuestionMark")
	b.icon = icon
	BarsLite.buttons[i] = b
end

-- Cadence de mise a jour comme un addon de recharge : au plus 10 fois par seconde.
local elapsedTotal = 0
f:SetScript("OnUpdate", function(self, elapsed)
	elapsedTotal = elapsedTotal + elapsed
	if elapsedTotal < 0.1 then return end
	elapsedTotal = 0
	BarsLite.updates = (BarsLite.updates or 0) + 1
	for i, b in ipairs(BarsLite.buttons) do
		local start, duration = GetSpellCooldown(b:GetAttribute("spell"))
		if start and duration and duration > 0 then
			b.enRecharge = true
		else
			b.enRecharge = false
		end
	end
end)

-- Evenements.
local events = CreateFrame("Frame")
events:RegisterEvent("ADDON_LOADED")
events:RegisterEvent("PLAYER_LOGIN")
events:RegisterEvent("PLAYER_ENTERING_WORLD")
events:RegisterEvent("PLAYER_REGEN_DISABLED")
events:RegisterEvent("PLAYER_REGEN_ENABLED")
events:RegisterEvent("ACTIONBAR_SLOT_CHANGED")
events:SetScript("OnEvent", function(self, event, ...)
	if event == "ADDON_LOADED" and ... == ADDON then
		Quest3DBarsLiteChar = Quest3DBarsLiteChar or { shown = false, scale = 1.0, launches = 0 }
		Quest3DBarsLiteChar.launches = Quest3DBarsLiteChar.launches + 1
		BarsLite.db = Quest3DBarsLiteChar
		f:SetScale(BarsLite.db.scale)
		if BarsLite.db.shown then f:Show() end
		BarsLite.loaded = true
	elseif event == "PLAYER_LOGIN" then
		BarsLite.loggedIn = true
		BarsLite.playerName = UnitName("player")
		BarsLite.realm = GetRealmName()
		BarsLite.build = select(4, GetBuildInfo())
	elseif event == "PLAYER_ENTERING_WORLD" then
		BarsLite.inWorld = true
	elseif event == "PLAYER_REGEN_DISABLED" then
		BarsLite.inCombat = true
	elseif event == "PLAYER_REGEN_ENABLED" then
		BarsLite.inCombat = false
	elseif event == "ACTIONBAR_SLOT_CHANGED" then
		BarsLite.slotChanged = ...
	end
end)

-- Commande slash.
SLASH_QUEST3DBARSLITE1 = "/q3bars"
SLASH_QUEST3DBARSLITE2 = "/q3b"
SlashCmdList["QUEST3DBARSLITE"] = function(msg)
	local cmd, arg = strsplit(" ", strtrim(msg or ""), 2)
	cmd = strlower(cmd or "")
	if cmd == "show" then
		f:Show() BarsLite.db.shown = true
	elseif cmd == "hide" then
		f:Hide() BarsLite.db.shown = false
	elseif cmd == "scale" and tonumber(arg) then
		BarsLite.db.scale = tonumber(arg)
		f:SetScale(BarsLite.db.scale)
	elseif cmd == "reset" then
		StaticPopup_Show("QUEST3DBARSLITE_RESET")
	elseif cmd == "menu" then
		ToggleDropDownMenu(1, nil, BarsLite.dropdown, "cursor", 0, 0)
	else
		DEFAULT_CHAT_FRAME:AddMessage("|cff33ff99Quest3DBarsLite|r : /q3bars show | hide | scale <n> | reset | menu", 1, 1, 0)
	end
	BarsLite.lastCommand = cmd
end

-- Boite de confirmation.
StaticPopupDialogs["QUEST3DBARSLITE_RESET"] = {
	text = "Remettre Quest3DBarsLite a zero ?",
	button1 = YES or "Oui",
	button2 = NO or "Non",
	OnAccept = function()
		Quest3DBarsLiteChar = { shown = false, scale = 1.0, launches = Quest3DBarsLiteChar.launches }
		BarsLite.db = Quest3DBarsLiteChar
		f:SetScale(1.0)
		BarsLite.resetDone = true
	end,
	timeout = 0,
	whileDead = true,
	hideOnEscape = true,
}

-- Menu deroulant.
BarsLite.dropdown = CreateFrame("Frame", "Quest3DBarsLiteDropDown", UIParent, "UIDropDownMenuTemplate")
UIDropDownMenu_Initialize(BarsLite.dropdown, function(self, level)
	local info = UIDropDownMenu_CreateInfo()
	info.text = "Afficher"
	info.func = function() SlashCmdList["QUEST3DBARSLITE"]("show") end
	UIDropDownMenu_AddButton(info, level)
	info = UIDropDownMenu_CreateInfo()
	info.text = "Cacher"
	info.func = function() SlashCmdList["QUEST3DBARSLITE"]("hide") end
	UIDropDownMenu_AddButton(info, level)
	BarsLite.menuBuilt = true
end, "MENU")

-- Filtre du chat : masque les messages systeme vides, signe les autres.
ChatFrame_AddMessageEventFilter("CHAT_MSG_SYSTEM", function(self, event, msg, ...)
	if msg == "" then return true end
	BarsLite.filtered = (BarsLite.filtered or 0) + 1
	return false, msg, ...
end)

-- Panneau d'options de l'interface.
local panel = CreateFrame("Frame", "Quest3DBarsLiteOptions", UIParent)
panel.name = "Quest3D BarsLite"
local titre = panel:CreateFontString(nil, "ARTWORK", "GameFontNormalLarge")
titre:SetPoint("TOPLEFT", 16, -16)
titre:SetText("Quest3D BarsLite")
local case = CreateFrame("CheckButton", "Quest3DBarsLiteOptionsShow", panel, "InterfaceOptionsCheckButtonTemplate")
case:SetPoint("TOPLEFT", titre, "BOTTOMLEFT", 0, -8)
_G[case:GetName() .. "Text"]:SetText("Afficher la barre")
case:SetScript("OnClick", function(self)
	if self:GetChecked() then f:Show() else f:Hide() end
end)
panel.okay = function() BarsLite.optionsOk = true end
panel.refresh = function() case:SetChecked(f:IsShown()) end
InterfaceOptions_AddCategory(panel)
BarsLite.panel = panel

-- Crochet securise sur une fonction du FrameXML, comme le font les addons de barres.
if ActionButton_UpdateHotkeys then
	hooksecurefunc("ActionButton_UpdateHotkeys", function(button) BarsLite.hotkeysHooked = (BarsLite.hotkeysHooked or 0) + 1 end)
end

function BarsLite:GetBuild()
	local version, build, date, toc = GetBuildInfo()
	return version, tonumber(build), toc
end
