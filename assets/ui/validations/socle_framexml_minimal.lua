-- TSK-934 : ce que le FrameXML de Blizzard definit et que les addons supposent present. Charge par
-- les tests quand le pack compile manque (assets/ui/compiled_lua), jamais par le client, qui a le
-- vrai FrameXML. Reste au strict minimum : tables de dispatch, gabarits, polices, cadres de base.
SlashCmdList = SlashCmdList or {}
hash_SlashCmdList = hash_SlashCmdList or {}
StaticPopupDialogs = StaticPopupDialogs or {}
YES, NO, OKAY, CANCEL = "Oui", "Non", "Ok", "Annuler"

-- Dispatch d'une ligne de commande comme ChatFrame.lua : "/cmd args".
function ChatFrame_ExecuteSlashCommand(line)
	local command, rest = strmatch(line, "^(/[^ ]+) ?(.*)$")
	if not command then return false end
	command = strupper(command)
	for name, func in pairs(SlashCmdList) do
		local i = 1
		while _G["SLASH_" .. name .. i] do
			if strupper(_G["SLASH_" .. name .. i]) == command then func(rest, DEFAULT_CHAT_FRAME and DEFAULT_CHAT_FRAME.editBox) return true end
			i = i + 1
		end
	end
	return false
end

function StaticPopup_Show(which, text_arg1, text_arg2, data)
	local info = StaticPopupDialogs[which]
	if not info then return nil end
	StaticPopup_LastShown = { which = which, info = info, data = data }
	return StaticPopup1 or "StaticPopup1"
end
function StaticPopup_Accept(which)
	local s = StaticPopup_LastShown
	if s and s.which == which and s.info.OnAccept then s.info.OnAccept(nil, s.data) end
end
function StaticPopup_Hide(which) StaticPopup_LastShown = nil end

-- Menus deroulants (UIDropDownMenu.lua) : la table d'initialisation et le bouton ajoute.
UIDROPDOWNMENU_MENU_LEVEL = 1
function UIDropDownMenu_Initialize(frame, initFunction, displayMode) frame.initialize = initFunction frame.displayMode = displayMode end
function UIDropDownMenu_CreateInfo() return {} end
UIDropDownMenu_Buttons = {}
function UIDropDownMenu_AddButton(info, level) table.insert(UIDropDownMenu_Buttons, info) end
function ToggleDropDownMenu(level, value, dropDownFrame, anchorName, xOffset, yOffset)
	wipe(UIDropDownMenu_Buttons)
	if dropDownFrame and dropDownFrame.initialize then dropDownFrame.initialize(dropDownFrame, level or 1) end
	UIDropDownMenu_Open = dropDownFrame
end
function CloseDropDownMenus() UIDropDownMenu_Open = nil end
function EasyMenu(menuList, menuFrame, anchor, x, y, displayMode) UIDropDownMenu_Initialize(menuFrame, function() for _, info in ipairs(menuList) do UIDropDownMenu_AddButton(info, 1) end end, displayMode) ToggleDropDownMenu(1, nil, menuFrame, anchor, x, y) end

-- Filtres de messages (ChatFrame.lua).
local filtres = {}
function ChatFrame_AddMessageEventFilter(event, filter) filtres[event] = filtres[event] or {} table.insert(filtres[event], filter) end
function ChatFrame_RemoveMessageEventFilter(event, filter)
	if not filtres[event] then return end
	for i, f in ipairs(filtres[event]) do if f == filter then table.remove(filtres[event], i) return end end
end
function ChatFrame_GetMessageEventFilters(event) return filtres[event] end
function ChatFrame_MessageEventHandler(self, event, ...)
	local args = { ... }
	if filtres[event] then
		for _, filter in ipairs(filtres[event]) do
			local r = { filter(self, event, unpack(args)) }
			if r[1] then return end
			if #r > 1 then args = { select(2, unpack(r)) } end
		end
	end
	self:AddMessage(args[1] or "")
end

-- Options de l'interface (InterfaceOptionsFrame.lua).
INTERFACEOPTIONS_ADDONCATEGORIES = INTERFACEOPTIONS_ADDONCATEGORIES or {}
function InterfaceOptions_AddCategory(frame) table.insert(INTERFACEOPTIONS_ADDONCATEGORIES, frame) frame:Hide() end
function InterfaceOptionsFrame_OpenToCategory(panel) InterfaceOptions_Ouvert = panel end

-- Fondu (UIParent.lua).
function UIFrameFadeIn(frame, timeToFade, startAlpha, endAlpha) frame:SetAlpha(endAlpha) frame:Show() end
function UIFrameFadeOut(frame, timeToFade, startAlpha, endAlpha) frame:SetAlpha(endAlpha) end

-- Polices et cadres de base declares par le FrameXML.
for _, nom in ipairs({ "GameFontNormal", "GameFontNormalSmall", "GameFontNormalLarge", "GameFontHighlight", "GameFontHighlightSmall", "GameFontDisable", "ChatFontNormal", "NumberFontNormal", "GameTooltipText", "GameTooltipHeaderText" }) do
	if not _G[nom] then local p = CreateFont(nom) p:SetFont("Fonts\\FRIZQT__.TTF", 12) _G[nom] = p end
end
if not GameTooltip then
	GameTooltip = CreateFrame("GameTooltip", "GameTooltip", UIParent)
end
if not ItemRefTooltip then ItemRefTooltip = CreateFrame("GameTooltip", "ItemRefTooltip", UIParent) end
if not ChatFrame1 then ChatFrame1 = CreateFrame("ScrollingMessageFrame", "ChatFrame1", UIParent) end
-- Comme ChatFrame.lua : la fenetre par defaut est ChatFrame1, un vrai cadre (scripts, HookScript).
DEFAULT_CHAT_FRAME = ChatFrame1
for _, nom in ipairs({ "PlayerFrame", "TargetFrame", "Minimap", "MinimapCluster", "MainMenuBar", "WorldFrame", "StaticPopup1" }) do
	if not _G[nom] then CreateFrame("Frame", nom, UIParent) end
end
function ToggleCharacter(tab) ToggleCharacter_Dernier = tab end
function FCF_GetCurrentChatFrame() return DEFAULT_CHAT_FRAME end
function ChatEdit_GetActiveWindow() return nil end
function ChatEdit_InsertLink(link) ChatEdit_DernierLien = link return true end
function SetItemRef(link, text, button) SetItemRef_Dernier = { link = link, text = text, button = button } end

-- Gabarits que les addons demandent a CreateFrame.
_G.__WOW_TEMPLATES__ = _G.__WOW_TEMPLATES__ or {}
__WOW_TEMPLATES__["ActionButtonTemplate"] = function(frame, parentName, frameName)
	frame:SetSize(36, 36)
	local icon = frame:CreateTexture("$parentIcon", "BACKGROUND")
	icon:SetAllPoints(frame)
	frame:SetNormalTexture("Interface\\Buttons\\UI-Quickslot2")
	frame:SetHighlightTexture("Interface\\Buttons\\ButtonHilight-Square")
	local hotkey = frame:CreateFontString("$parentHotKey", "ARTWORK", "NumberFontNormal")
	hotkey:SetPoint("TOPRIGHT", frame, "TOPRIGHT", -2, -2)
	local count = frame:CreateFontString("$parentCount", "ARTWORK", "NumberFontNormal")
	count:SetPoint("BOTTOMRIGHT", frame, "BOTTOMRIGHT", -2, 2)
end
__WOW_TEMPLATES__["SecureActionButtonTemplate"] = function(frame) frame.secure = true end
__WOW_TEMPLATES__["SecureHandlerClickTemplate"] = function(frame) frame.secure = true end
__WOW_TEMPLATES__["UIDropDownMenuTemplate"] = function(frame) frame:SetSize(40, 32) end
__WOW_TEMPLATES__["InterfaceOptionsCheckButtonTemplate"] = function(frame, parentName, frameName)
	frame:SetSize(26, 26)
	local texte = frame:CreateFontString("$parentText", "ARTWORK", "GameFontHighlight")
	texte:SetPoint("LEFT", frame, "RIGHT", 2, 0)
	frame:SetFontString(texte)
end
__WOW_TEMPLATES__["UIPanelButtonTemplate"] = function(frame) frame:SetSize(80, 22) end
__WOW_TEMPLATES__["OptionsSliderTemplate"] = function(frame) frame:SetSize(144, 17) end
function ActionButton_UpdateHotkeys(button) end

-- TSK-935 : couleurs et cadres de base supplementaires (FrameXML) que les addons lisent.
NORMAL_FONT_COLOR = NORMAL_FONT_COLOR or { r = 1.0, g = 0.82, b = 0 }
HIGHLIGHT_FONT_COLOR = HIGHLIGHT_FONT_COLOR or { r = 1.0, g = 1.0, b = 1.0 }
GRAY_FONT_COLOR = GRAY_FONT_COLOR or { r = 0.5, g = 0.5, b = 0.5 }
RED_FONT_COLOR = RED_FONT_COLOR or { r = 1.0, g = 0.1, b = 0.1 }
GREEN_FONT_COLOR = GREEN_FONT_COLOR or { r = 0.1, g = 1.0, b = 0.1 }
NORMAL_FONT_COLOR_CODE, HIGHLIGHT_FONT_COLOR_CODE, FONT_COLOR_CODE_CLOSE = "|cffffd200", "|cffffffff", "|r"
TOOLTIP_DEFAULT_COLOR = TOOLTIP_DEFAULT_COLOR or { r = 1, g = 1, b = 1 }
TOOLTIP_DEFAULT_BACKGROUND_COLOR = TOOLTIP_DEFAULT_BACKGROUND_COLOR or { r = 0.09, g = 0.09, b = 0.19 }
ChatTypeInfo = ChatTypeInfo or setmetatable({}, { __index = function(t, k) t[k] = { r = 1, g = 1, b = 1, id = 1 } return t[k] end })
for _, nom in ipairs({ "WorldMapFrame", "ColorPickerFrame", "DropDownList1", "DropDownList2", "MiniMapBattlefieldFrame", "QuestWatchFrame", "QuestLogFrame", "QuestFrameRewardPanel", "GameMenuFrame", "InterfaceOptionsFrame" }) do
	if not _G[nom] then CreateFrame("Frame", nom, UIParent) end
end
function UIDropDownMenu_SetWidth(frame, width) frame.largeur = width end
function UIDropDownMenu_SetText(frame, text) frame.texte = text end
function UIDropDownMenu_SetSelectedValue(frame, value) frame.valeur = value end
function HideDropDownMenu(level) end
function CloseWindows() end
function FauxScrollFrame_GetOffset(frame) return frame.offset or 0 end
function FauxScrollFrame_Update() end
function FauxScrollFrame_OnVerticalScroll() end
function GameTooltip_SetDefaultAnchor(tooltip, parent) tooltip:SetOwner(parent, "ANCHOR_NONE") end
function ChatFrame_OnEvent(self, event, ...) ChatFrame_MessageEventHandler(self, event, ...) end
function FCFDropDown_LoadChannels() end
function ChatEdit_CustomTabPressed() end
function QuestLog_Update() end
function QuestLog_SetSelection(index) QuestLog_Selection = index end
function QuestLogTitleButton_OnClick() end
function DevTools_Dump(value) DevTools_Dernier = value end

-- GlobalStrings courantes (GlobalStrings.lua du client, en anglais).
FACTION_ALLIANCE, FACTION_HORDE = FACTION_ALLIANCE or "Alliance", FACTION_HORDE or "Horde"
PLAYER_OF_REALM = PLAYER_OF_REALM or "%s of %s"
UNKNOWN = UNKNOWN or "Unknown"
NONE = NONE or "None"
DEFAULT = DEFAULT or "Default"
ENABLE, DISABLE = ENABLE or "Enable", DISABLE or "Disable"
CLOSE, RESET, SAVE, DELETE, ACCEPT, DECLINE = CLOSE or "Close", RESET or "Reset", SAVE or "Save", DELETE or "Delete", ACCEPT or "Accept", DECLINE or "Decline"
CHAT_MSG_RAID_WARNING = CHAT_MSG_RAID_WARNING or "Raid Warning"
ERR_NOT_IN_RAID = ERR_NOT_IN_RAID or "You are not in a raid group"
-- Cadres et fonctions d'alerte de raid (RaidWarning.lua, RaidBossEmote).
for _, nom in ipairs({ "RaidWarningFrame", "RaidBossEmoteFrame", "QuestFrame", "ChatFrameEditBox", "ReadyCheckFrame", "ZoneTextFrame", "SubZoneTextFrame", "WatchFrame", "RaidFrame", "FriendsFrame", "GuildFrame", "MacroFrame", "ChatConfigFrame", "PVPFrame", "BattlefieldMinimap", "CastingBarFrame", "BuffFrame", "ComboFrame", "RuneFrame", "TotemFrame", "UIErrorsFrame" }) do
	if not _G[nom] then
		local f = CreateFrame(nom == "ChatFrameEditBox" and "EditBox" or (nom == "UIErrorsFrame" and "MessageFrame" or "Frame"), nom, UIParent)
		if nom == "RaidWarningFrame" or nom == "RaidBossEmoteFrame" then f.slot1 = f:CreateFontString(nom .. "Slot1", "ARTWORK", "GameFontNormalLarge") f.slot2 = f:CreateFontString(nom .. "Slot2", "ARTWORK", "GameFontNormalLarge") end
	end
end
RaidNotice_Messages = {}
function RaidNotice_AddMessage(frame, text, info) table.insert(RaidNotice_Messages, { frame = frame, text = text, info = info }) end
function ChatFrame_OnHyperlinkShow(self, link, text, button) SetItemRef(link, text, button, self) end
-- Champs de bataille et score (WorldStateFrame.lua) : fonctions que DBM-PvP accroche.
function WorldStateScoreFrame_Update() end
function WorldStateScoreFrame_Resize() end
if not WorldStateScoreFrame then CreateFrame("Frame", "WorldStateScoreFrame", UIParent) end
if not AlwaysUpFrame1 then CreateFrame("Frame", "AlwaysUpFrame1", UIParent) end
-- Les replis sans DBC (`GetSpellInfo`, `GetAchievementLink`) sont dans `replis_sans_dbc.lua`.
