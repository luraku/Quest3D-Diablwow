-- AceAddon-3.0 (reduit) : NewAddon, GetAddon, mixins, OnInitialize / OnEnable / OnDisable, modules.
local MAJOR, MINOR = "AceAddon-3.0", 12
local AceAddon = LibStub:NewLibrary(MAJOR, MINOR)
if not AceAddon then return end

AceAddon.frame = AceAddon.frame or CreateFrame("Frame", "AceAddon30Frame")
AceAddon.addons = AceAddon.addons or {}
AceAddon.statuses = AceAddon.statuses or {}
AceAddon.initializequeue = AceAddon.initializequeue or {}
AceAddon.enablequeue = AceAddon.enablequeue or {}
AceAddon.embeds = AceAddon.embeds or setmetatable({}, { __index = function(tbl, key) tbl[key] = {} return tbl[key] end })

local function safecall(func, ...)
	if type(func) == "function" then
		local ok, err = pcall(func, ...)
		if not ok then geterrorhandler()(err) end
		return ok
	end
end

local Embed
local function NewModule(self, name, prototype, ...)
	local module = AceAddon:NewAddon(string.format("%s_%s", self.name, name), prototype, ...)
	module.IsModule = function() return true end
	module:SetEnabledState(self.defaultModuleState)
	module.moduleName = name
	self.modules[name] = module
	table.insert(self.orderedModules, module)
	return module
end

local mixins = {
	NewModule = NewModule,
	GetModule = function(self, name, silent)
		if not self.modules[name] and not silent then error(("Usage: GetModule(name, silent): 'name' - Cannot find module '%s'."):format(tostring(name)), 2) end
		return self.modules[name]
	end,
	Enable = function(self) self:SetEnabledState(true) return AceAddon:EnableAddon(self) end,
	Disable = function(self) self:SetEnabledState(false) return AceAddon:DisableAddon(self) end,
	EnableModule = function(self, name) return self:GetModule(name):Enable() end,
	DisableModule = function(self, name) return self:GetModule(name):Disable() end,
	SetDefaultModuleLibraries = function(self, ...) self.defaultModuleLibraries = { ... } end,
	SetDefaultModuleState = function(self, state) self.defaultModuleState = state end,
	SetEnabledState = function(self, state) self.enabledState = state end,
	IterateModules = function(self) return pairs(self.modules) end,
	IterateEmbeds = function(self) return pairs(AceAddon.embeds[self]) end,
	GetName = function(self) return self.name end,
	IsEnabled = function(self) return self.enabledState end,
}

function Embed(target, skipPixel)
	for k, v in pairs(mixins) do target[k] = v end
	if not skipPixel then target.Default = nil end
end

function AceAddon:NewAddon(objectorname, ...)
	local object, name, i = nil, nil, 1
	if type(objectorname) == "table" then object, name, i = objectorname, ..., 2 else name = objectorname end
	if type(name) ~= "string" then error(("Usage: NewAddon([object,] name, [lib, lib, lib, ...]): 'name' - string expected got '%s'."):format(type(name)), 2) end
	if self.addons[name] then error(("Usage: NewAddon([object,] name, [lib, lib, lib, ...]): 'name' - Addon '%s' already exists."):format(name), 2) end
	object = object or {}
	object.name = name
	local addonmeta = {}
	local oldmeta = getmetatable(object)
	if oldmeta then for k, v in pairs(oldmeta) do addonmeta[k] = v end end
	addonmeta.__tostring = function() return name end
	setmetatable(object, addonmeta)
	self.addons[name] = object
	object.modules = {}
	object.orderedModules = {}
	object.defaultModuleLibraries = {}
	Embed(object)
	object:SetEnabledState(true)
	for j = i, select("#", ...) do
		local lib = select(j, ...)
		if type(lib) == "string" then lib = LibStub(lib) end
		if type(lib.Embed) == "function" then lib:Embed(object) AceAddon.embeds[object][#AceAddon.embeds[object] + 1] = lib end
	end
	table.insert(self.initializequeue, object)
	return object
end

function AceAddon:GetAddon(name, silent)
	if not silent and not self.addons[name] then error(("Usage: GetAddon(name): 'name' - Cannot find an AceAddon '%s'."):format(tostring(name)), 2) end
	return self.addons[name]
end

function AceAddon:InitializeAddon(addon)
	safecall(addon.OnInitialize, addon)
	for _, lib in ipairs(AceAddon.embeds[addon]) do if type(lib.OnEmbedInitialize) == "function" then lib:OnEmbedInitialize(addon) end end
end

function AceAddon:EnableAddon(addon)
	if type(addon) == "string" then addon = AceAddon:GetAddon(addon) end
	if self.statuses[addon.name] or not addon.enabledState then return false end
	self.statuses[addon.name] = true
	for _, lib in ipairs(AceAddon.embeds[addon]) do if type(lib.OnEmbedEnable) == "function" then lib:OnEmbedEnable(addon) end end
	safecall(addon.OnEnable, addon)
	for _, module in ipairs(addon.orderedModules) do AceAddon:EnableAddon(module) end
	return true
end

function AceAddon:DisableAddon(addon)
	if type(addon) == "string" then addon = AceAddon:GetAddon(addon) end
	if not self.statuses[addon.name] then return false end
	self.statuses[addon.name] = false
	safecall(addon.OnDisable, addon)
	for _, lib in ipairs(AceAddon.embeds[addon]) do if type(lib.OnEmbedDisable) == "function" then lib:OnEmbedDisable(addon) end end
	for _, module in ipairs(addon.orderedModules) do AceAddon:DisableAddon(module) end
	return true
end

function AceAddon:IterateAddons() return pairs(self.addons) end

local function onEvent(this, event, arg1)
	if (event == "ADDON_LOADED" and AceAddon.initializequeue[1]) or event == "PLAYER_LOGIN" then
		while #AceAddon.initializequeue > 0 do
			local addon = table.remove(AceAddon.initializequeue, 1)
			if event == "ADDON_LOADED" then addon.baseName = arg1 end
			AceAddon:InitializeAddon(addon)
			table.insert(AceAddon.enablequeue, addon)
		end
		if IsLoggedIn() then
			while #AceAddon.enablequeue > 0 do
				AceAddon:EnableAddon(table.remove(AceAddon.enablequeue, 1))
			end
		end
	end
end

AceAddon.frame:RegisterEvent("ADDON_LOADED")
AceAddon.frame:RegisterEvent("PLAYER_LOGIN")
AceAddon.frame:SetScript("OnEvent", onEvent)
