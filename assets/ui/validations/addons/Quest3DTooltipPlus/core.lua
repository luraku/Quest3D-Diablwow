-- TSK-934 : addon d'infobulle, ecrit comme un addon Ace typique de 3.3.5a.
local TooltipPlus = LibStub("AceAddon-3.0"):NewAddon("Quest3DTooltipPlus", "AceEvent-3.0", "AceConsole-3.0", "AceHook-3.0")
_G.Quest3DTooltipPlus = TooltipPlus

local defaults = {
	profile = {
		classColor = true,
		showTarget = true,
		showItemId = true,
		anchor = "ANCHOR_CURSOR",
	},
}

function TooltipPlus:OnInitialize()
	self.db = LibStub("AceDB-3.0"):New("Quest3DTooltipPlusDB", defaults, true)
	self.db.RegisterCallback(self, "OnProfileChanged", "RefreshConfig")
	self:RegisterChatCommand("ttp", "ChatCommand")
	self.initialized = true
end

function TooltipPlus:OnEnable()
	self:HookScript(GameTooltip, "OnTooltipSetUnit", "OnTooltipSetUnit")
	self:HookScript(GameTooltip, "OnTooltipSetItem", "OnTooltipSetItem")
	self:SecureHook(GameTooltip, "SetUnit", "OnSetUnit")
	self:RegisterEvent("PLAYER_TARGET_CHANGED")
	self:RegisterEvent("UNIT_HEALTH")
	self:RegisterMessage("Quest3DTooltipPlus_Ping", "OnPing")
	self.enabled = true
end

function TooltipPlus:OnDisable()
	self.enabled = false
end

function TooltipPlus:RefreshConfig()
	self.refreshed = (self.refreshed or 0) + 1
end

function TooltipPlus:ChatCommand(input)
	local cmd, rest = self:GetArgs(input, 2)
	if cmd == "class" then
		self.db.profile.classColor = not self.db.profile.classColor
		self:Print("Couleur de classe :", self.db.profile.classColor and "oui" or "non")
	elseif cmd == "reset" then
		self.db:ResetProfile()
		self:Print("Profil remis a zero")
	elseif cmd == "profile" and rest then
		self.db:SetProfile(rest)
	else
		self:Print("Usage : /ttp class | reset | profile <nom>")
	end
	self.lastCommand = cmd
end

function TooltipPlus:OnSetUnit(tooltip, unit)
	self.lastSetUnit = unit
end

function TooltipPlus:OnTooltipSetUnit(tooltip)
	local _, unit = tooltip:GetUnit()
	if not unit then return end
	local name = UnitName(unit)
	if self.db.profile.classColor and UnitIsPlayer(unit) then
		local _, class = UnitClass(unit)
		local color = class and RAID_CLASS_COLORS[class]
		if color then
			tooltip:AddLine(string.format("|c%s%s|r (%s)", color.colorStr, name or "?", UnitLevel(unit) or "?"))
		end
	end
	if self.db.profile.showTarget and UnitExists(unit .. "target") then
		tooltip:AddDoubleLine("Cible", UnitName(unit .. "target") or "?", 1, 0.82, 0, 1, 1, 1)
	end
	if UnitIsDeadOrGhost(unit) then
		tooltip:AddLine("Mort", 0.5, 0.5, 0.5)
	end
	self.unitLines = (self.unitLines or 0) + 1
	tooltip:Show()
end

function TooltipPlus:OnTooltipSetItem(tooltip)
	local name, link = tooltip:GetItem()
	if link and self.db.profile.showItemId then
		local id = tonumber(strmatch(link, "item:(%d+)"))
		if id then
			tooltip:AddLine("ID " .. id, 0.6, 0.6, 0.6)
			self.lastItemId = id
		end
	end
end

function TooltipPlus:PLAYER_TARGET_CHANGED()
	self.targetChanges = (self.targetChanges or 0) + 1
end

function TooltipPlus:UNIT_HEALTH(event, unit)
	if unit == "player" then self.healthEvents = (self.healthEvents or 0) + 1 end
end

function TooltipPlus:OnPing(message, value)
	self.pinged = value
end
