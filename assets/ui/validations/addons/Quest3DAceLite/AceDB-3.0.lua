-- AceDB-3.0 (reduit) : New(svname, defaults, defaultProfile), profils, char, global, defaults par metatable, RegisterDefaults, ResetProfile.
local MAJOR, MINOR = "AceDB-3.0", 20
local AceDB = LibStub:NewLibrary(MAJOR, MINOR)
if not AceDB then return end
local CallbackHandler = LibStub:GetLibrary("CallbackHandler-1.0")
AceDB.db_registry = AceDB.db_registry or {}
AceDB.frame = AceDB.frame or CreateFrame("Frame", "AceDB30Frame")

local function copyDefaults(dest, src)
	for k, v in pairs(src) do
		if k == "*" or k == "**" then
			if type(v) == "table" then
				local mt = { __index = function(t, k2) if k2 == nil then return nil end t[k2] = {} copyDefaults(t[k2], v) return t[k2] end }
				setmetatable(dest, mt)
				for dk, dv in pairs(dest) do if (src[dk] == nil or k == "**") and type(dv) == "table" then copyDefaults(dv, v) end end
			else
				local mt = { __index = function(t, k2) return k2 ~= nil and v or nil end }
				setmetatable(dest, mt)
			end
		elseif type(v) == "table" then
			if not rawget(dest, k) then rawset(dest, k, {}) end
			if type(dest[k]) == "table" then
				copyDefaults(dest[k], v)
				if src["**"] then copyDefaults(dest[k], src["**"]) end
			end
		else
			if rawget(dest, k) == nil then rawset(dest, k, v) end
		end
	end
end

local function removeDefaults(db, defaults, blocker)
	setmetatable(db, nil)
	for k, v in pairs(defaults) do
		if k == "*" or k == "**" then
			if type(v) == "table" then
				for key, value in pairs(db) do
					if type(value) == "table" then
						if defaults[key] == nil and (not blocker or blocker[key] == nil) then
							removeDefaults(value, v)
							if next(value) == nil then db[key] = nil end
						elseif k == "**" then removeDefaults(value, v) end
					end
				end
			elseif k == "*" then
				for key, value in pairs(db) do if defaults[key] == nil and v == value then db[key] = nil end end
			end
		elseif type(v) == "table" and type(db[k]) == "table" then
			removeDefaults(db[k], v, defaults["**"])
			if next(db[k]) == nil then db[k] = nil end
		else
			if db[k] == defaults[k] then db[k] = nil end
		end
	end
end

local charKey = UnitName("player") .. " - " .. GetRealmName()
local realmKey = GetRealmName()
local classKey = select(2, UnitClass("player"))
local raceKey = select(2, UnitRace("player"))
local factionKey = UnitFactionGroup("player")
local factionrealmKey = factionKey .. " - " .. realmKey
local localeKey = GetLocale():lower()

local function initdb(sv, defaults, defaultProfile, olddb, parent)
	if not sv.profileKeys then sv.profileKeys = {} end
	if not sv.profiles then sv.profiles = {} end
	local profileKey
	if not parent then
		profileKey = sv.profileKeys[charKey] or defaultProfile or charKey
		sv.profileKeys[charKey] = profileKey
	else
		profileKey = parent.keys.profile or defaultProfile or charKey
	end
	local keyTbl = { char = charKey, realm = realmKey, class = classKey, race = raceKey, faction = factionKey, factionrealm = factionrealmKey, profile = profileKey, locale = localeKey, global = true, profiles = true }
	local db = olddb or {}
	for k in pairs(db) do if k ~= "keys" and k ~= "sv" and k ~= "defaults" and k ~= "parent" and k ~= "callbacks" then db[k] = nil end end
	db.keys = keyTbl
	db.sv = sv
	db.defaults = defaults
	db.parent = parent
	db.callbacks = db.callbacks or CallbackHandler:New(db)
	setmetatable(db, {
		__index = function(t, section)
			local key = keyTbl[section]
			if not key then return nil end
			if section == "profile" then
				sv.profiles[key] = sv.profiles[key] or {}
				rawset(t, section, sv.profiles[key])
				if defaults and defaults.profile then copyDefaults(t[section], defaults.profile) end
				return rawget(t, section)
			elseif section == "profiles" then
				rawset(t, section, sv.profiles) return sv.profiles
			elseif section == "global" then
				sv.global = sv.global or {}
				rawset(t, section, sv.global)
				if defaults and defaults.global then copyDefaults(sv.global, defaults.global) end
				return sv.global
			else
				sv[section] = sv[section] or {}
				sv[section][key] = sv[section][key] or {}
				rawset(t, section, sv[section][key])
				if defaults and defaults[section] then copyDefaults(t[section], defaults[section]) end
				return rawget(t, section)
			end
		end,
	})
	AceDB.db_registry[db] = true
	return db
end

local DBObjectLib = {}
function DBObjectLib:RegisterDefaults(defaults)
	if defaults and type(defaults) ~= "table" then error("Usage: AceDBObject:RegisterDefaults(defaults): 'defaults' - table or nil expected.", 2) end
	if self.defaults then for section, d in pairs(self.defaults) do if rawget(self, section) then removeDefaults(self[section], d) end end end
	self.defaults = defaults
	if defaults then for section, d in pairs(defaults) do if rawget(self, section) then copyDefaults(self[section], d) end end end
end
function DBObjectLib:SetProfile(name)
	if type(name) ~= "string" then error("Usage: AceDBObject:SetProfile(name): 'name' - string expected.", 2) end
	local oldProfile = self.profile
	local defaults = self.defaults and self.defaults.profile
	if oldProfile and defaults then removeDefaults(oldProfile, defaults) end
	self.profile = nil
	self.keys.profile = name
	if not self.parent then self.sv.profileKeys[charKey] = name end
	self.callbacks:Fire("OnProfileChanged", self, name)
end
function DBObjectLib:GetProfiles(tbl)
	tbl = tbl or {}
	local i = 0
	for profileKey in pairs(self.profiles) do i = i + 1 tbl[i] = profileKey end
	return tbl, i
end
function DBObjectLib:GetCurrentProfile() return self.keys.profile end
function DBObjectLib:DeleteProfile(name, silent)
	if self.keys.profile == name then error("Cannot delete the active profile in an AceDBObject.", 2) end
	if not rawget(self.profiles, name) and not silent then error("Cannot delete profile '" .. name .. "'. It does not exist.", 2) end
	self.profiles[name] = nil
	self.callbacks:Fire("OnProfileDeleted", self, name)
end
function DBObjectLib:ResetProfile(noChildren, noCallbacks)
	local profile = self.profile
	for k in pairs(profile) do profile[k] = nil end
	local defaults = self.defaults and self.defaults.profile
	if defaults then copyDefaults(profile, defaults) end
	if not noCallbacks then self.callbacks:Fire("OnProfileReset", self) end
end
function DBObjectLib:RegisterNamespace(name, defaults)
	if type(name) ~= "string" then error("Usage: AceDBObject:RegisterNamespace(name, defaults): 'name' - string expected.", 2) end
	if self.children and self.children[name] then error("Usage: AceDBObject:RegisterNamespace(name, defaults): 'name' - a namespace with that name already exists.", 2) end
	local sv = self.sv
	if not sv.namespaces then sv.namespaces = {} end
	if not sv.namespaces[name] then sv.namespaces[name] = {} end
	local newDB = initdb(sv.namespaces[name], defaults, self.keys.profile, nil, self)
	newDB.callbacks = self.callbacks
	if not self.children then self.children = {} end
	self.children[name] = newDB
	return newDB
end
function DBObjectLib:GetNamespace(name, silent)
	if not silent and not (self.children and self.children[name]) then error("Usage: AceDBObject:GetNamespace(name): 'name' - namespace does not exist.", 2) end
	if not self.children then self.children = {} end
	return self.children[name]
end

function AceDB:New(tbl, defaults, defaultProfile)
	if type(tbl) == "string" then
		local name = tbl
		tbl = _G[name]
		if not tbl then tbl = {} _G[name] = tbl end
	end
	if type(tbl) ~= "table" then error("Usage: AceDB:New(tbl, defaults, defaultProfile): 'tbl' - table or string expected.", 2) end
	if defaults and type(defaults) ~= "table" then error("Usage: AceDB:New(tbl, defaults, defaultProfile): 'defaults' - table expected.", 2) end
	if defaultProfile and type(defaultProfile) ~= "string" and defaultProfile ~= true then error("Usage: AceDB:New(tbl, defaults, defaultProfile): 'defaultProfile' - string or true expected.", 2) end
	if defaultProfile == true then defaultProfile = "Default" end
	local db = initdb(tbl, defaults, defaultProfile)
	for k, v in pairs(DBObjectLib) do db[k] = v end
	return db
end

-- A la deconnexion, les valeurs par defaut sont retirees des SavedVariables (comme l'original).
AceDB.frame:RegisterEvent("PLAYER_LOGOUT")
AceDB.frame:SetScript("OnEvent", function()
	for db in pairs(AceDB.db_registry) do
		db.callbacks:Fire("OnDatabaseShutdown", db)
		for section, key in pairs(db.keys) do
			if db.defaults and db.defaults[section] and rawget(db, section) then removeDefaults(db[section], db.defaults[section]) end
		end
	end
end)
